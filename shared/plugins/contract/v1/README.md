# Plugin contract v1: declarative plugins

A declarative plugin describes language support, build and run integration, version control,
debugging, project generation and host-rendered UI as data. The host reads
`plugin.json`, validates it, checks the applicable signature or community approval, and launches the
declared external processes itself. Only an explicitly admitted [native library view](#native-library-views)
can run in the host process. Other contributions do not depend on the host ABI.

This directory is the cross-platform source of truth:

| Path | Purpose |
| --- | --- |
| `plugin-manifest.schema.json` | JSON shape of `plugin.json` |
| `plugin-ui.schema.json` | JSON shape of what a [plugin view](#plugin-views) function returns: whole views and patches the host draws |
| `plugin-index.schema.json` | JSON shape of a marketplace source index |
| `plugin-recommendations.schema.json` | JSON shape of a marketplace companion recommendations file (`lithe-plugin-recommendations.json`) |
| `plugin-l10n.schema.json` | JSON shape of a plugin's translation file `l10n/<language>.json` |
| `fixtures/` | Valid example manifests and golden cases, one folder per contract area (below). Manifests are named after the capability they exercise rather than a published plugin. Case files name their base manifest by file name, so file names are unique across the folders |
| `toolchains/README.md` | Implemented Core foundation: plugin definitions/provider declarations, registry (a short tool ID defined by several enabled plugins belongs to none of them), reply validation, directory pins, snapshot resolution, version matching and discovery plans; hosts that declare `toolDefinitions` use it for read-only settings pages and for Build and run tools |

| Fixture folder | Contents |
| --- | --- |
| `fixtures/manifest/` | `hello-lithe.plugin.json`, the smallest UI plugin, and `invalid-manifests.json`: edits to a valid manifest and the rejection code every host must report. `plugin-manifest.schema.json` rejects every case too, except those marked `coreOnly`, whose rule JSON Schema leaves to Core (the file's description lists the kinds); Core's `plugin-manifest` tests check both directions and that every fixture manifest passes the schema |
| `fixtures/languages/` | Language support: packaged, system-command, and host-integration language servers, `node-runtime` for a runtime launch, and `language-grammar` with `grammars/`; `command-plans.json` holds golden run/test command expansions and language-server launch plans; `language-server-backend-launch.plugin.json` is a language server whose backend resolves the launch and a session policy, and `language-server-launch-resolution.json` holds its golden first-step plans and decoded answers |
| `fixtures/backend/` | Plugin backends (`backend`, `backend-workspace`, `command-backend`, `terminal-backend`); cross-plugin calls (`plugin-functions-exporter`, `plugin-functions-caller`); `function-protocol.json` holds golden plugin-function negotiation, registration, invocation, outcome, progress, and refusal cases, `plugin-logging.json` the golden `litheLogging` negotiation and notifications |
| `fixtures/editor/` | Editor actions served by a backend: `editor-actions.plugin.json`, icons, alternatives and click results in `editor-actions.json`; editor providers in `editor-providers.plugin.json` with registration and result cases in `editor-providers.json` |
| `fixtures/ui/` | `view-panel.plugin.json`: a [plugin view](#plugin-views) in a tool window and in a settings region, with golden `plugins.ui.applyResult` cases in `view-results.json`; `web-panel.plugin.json`: a web panel; `native-panel.plugin.json` and `native-settings.plugin.json`: [native library views](#native-library-views) without a backend; `process-view.plugin.json`: [process views](#process-views) in a tool window and in an [application window](#application-windows), and the command that opens the latter; `commit-actions.plugin.json`: [commit actions](#staged-changes-and-commit-actions), with result cases in `commit-action-results.json`; `custom-editor.plugin.json`: a [custom editor](#custom-editors) for files; `file-menu.plugin.json`: [context menu entries](#file-menus) for files |
| `fixtures/settings/` | Plugin settings; `l10n/zh-Hans.json` translates `settings.plugin.json`, and `localization-cases.json` holds golden translation choices and rejections |
| `fixtures/build-systems/` | Build systems (`build-*`: static file, command output, instance options, model producer and consumer, tool path, toolchains); `build-plans.json` holds golden build-system plans and decoded outputs |
| `fixtures/run-configuration-types/` | `run-configuration-types.plugin.json`: Go Build and Go Test kinds of run configuration with choice, text, file, directory, arguments and checkbox fields, and `l10n/zh-Hans.json` translating them |
| `fixtures/build-providers/` | Build providers (`build-provider*`) and the golden cases of their configuration, run options, run and debug preparation, execution, and test protocols |
| `fixtures/debug-adapters/` | Debug adapters (standalone, served by a language server, remote attach, and `debug-adapter-features` with declared features and defaults), `debug-adapter-rejections.json`, and `debug-start.json`: what `debug.decodeBackendConfiguration` returns for each `debug/start` case |
| `fixtures/run/` | Run sessions and console links: `tool-reference-launch` names its runtimes by tool-definition ID and declares output link matchers; `run-start.json` holds what `run.decodeStart` returns for each case, including the rejections, and `output-link-matchers.json` the golden matches and resolutions |
| `fixtures/vcs/` | A version control provider |
| `fixtures/keymap-import/` | Two independent shortcut import providers sharing one packaged backend |
| `fixtures/agents/` | `converted-sessions.plugin.json` and `record-convert.json`: a raw source and its conversion requests and results; `agents.plugin.json`: an agent with native, terminal and update forms and a session source, served by its backend; `terminal-agent.plugin.json`: a terminal-only agent without a backend. Their rejections are in `fixtures/manifest/invalid-manifests.json`; `native-session.json` holds golden native-session notifications with the calls each session's handler receives, the reports of failed starts and prompts, and the `agents` host method requests; `record-read.json` holds session-source `read` requests and answers without and with the opt-in message IDs, tool-call details and commands; `provider-models.json` gives separate catalog and Lithe-kept edit sequences; `model-catalog.json` holds the models a providers `read` answer lists, the picker view Core makes of them with the user's hidden models, and the changes `agentProviders.apply` refuses against them, with their codes; `cli-versions.json` holds how `agents.cliVersions` compares an installed version with the newest one, and the `latestVersion` answers it takes and refuses; `provider-probes.json` holds a providers `read` answer with presets and request headers and the view Core makes of it, `agentProviders.fetchModels` and `agentProviders.testConnection` requests with the fields the `probe` function receives, its answers and the host's answers, the requests Core refuses with their codes, and probe answers Core refuses |
| `fixtures/project-generators/` | Project generators: template files (`templates/`), a scaffolding command, and an archive download; `project-generator-tool-field.plugin.json` with `templates/tool-field/` picks tool installations with `tool` fields; `project-plans.json` holds golden `project.*` form evaluations, generation plans, and name checks, and a case's optional `manifest` names the fixture it runs against (`project-generator.plugin.json` by default) |
| `fixtures/toolchains/` | Production-shape fixtures for tool definitions and a packaged toolchain provider; they require `toolDefinitions` and `toolchainProviders`, which a host advertises only when it implements them |
| `fixtures/package-trust/` | `publisher-bundled.plugin.json` and `signature-vectors.json`: public cross-platform vectors for the package publisher signature: the RFC 8032 test key, a fixed package with non-ASCII file names, its canonical payload, RFC 8032 deterministic signature, and content digest. Both platforms must build the same canonical payload and digest and accept the recorded signature; signers that add randomness, such as CryptoKit, check the signature by verification instead of byte comparison |
| `fixtures/marketplace/` | Marketplace index, availability, source URL, workspace recommendation, and install review golden cases |

Validation and template expansion are implemented once in Rust Core
(`rust/crates/plugin-manifest/` and the `rust/crates/plugin-*` crates beside
it, with build systems in `rust/crates/build/src/`) and exposed through the
`plugins.declarative.*` commands in [`rust/contracts/rust-core-api.md`](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/rust/contracts/rust-core-api.md). Hosts must not
reimplement them.

This directory is the only copy of the contract. It lives in `shared/plugins/`
of the Rust Core repository together with the
[developer guide](../../README.md) and the official SDKs, and changes in the
same pull request as the Core code that enforces it. Plugin authors read it
here and never need the Lithe application repository. Each schema's `$id` is
its published URL,
`https://raw.githubusercontent.com/Lithe-IDEA/Lithe-core-rust/main/shared/plugins/contract/v1/<file>`;
`node shared/plugins/scripts/verify-docs.mjs` checks the IDs and the relative
links. `plugin.json` may not carry a `$schema` key, because unknown fields are
rejected; editors associate the schema by file name instead.

## Plugin-owned toolchains (Core foundation)

All tool definitions belong to enabled plugins; the host supplies only generic
query, validation, resolution, persistence, and presentation mechanisms. It
does not add a built-in tool-definition table or interpret version-manager
configuration formats.

The [implemented Core contract](toolchains/README.md) accepts `toolDefinitions: 0`
and `toolchainProviders: 0` or `1` declarations and provides the `toolchains.*` commands
listed there. Tool-definition candidates follow
[Executable resolution](#executable-resolution) and do not admit new sources into
existing Build candidate sets. Definitions are entirely
plugin-owned. Any plugin may define a short ID such as `compiler` or a qualified
`<pluginID>:<id>`; the host supplies no provenance evidence. A short ID defined
by more than one enabled plugin belongs to none of them: the registry omits
those definitions and reports the contest as a conflict.

A host that advertises these capabilities uses them for its read-only toolchain settings pages.
The native adapter scans declarations, probes checked executables, queries plugin
backends and watches their inputs; Core consumes captured facts and owns validation
and resolution. A separate fresh resolution serves Build tools and run plans
whose `toolchain` executable names a plugin-defined tool rather than a host
toolchain; settings detections never grant launch authority. Saving pins,
`toolchainConsumers`, generic runtime launches and live backend activation remain
unsupported, and language-server consumers keep their previous adapters. Version-manager
implementations such as mise belong to their own plugin packages. See
[the implemented slice](toolchains/README.md).

## Shortcut import providers (Core foundation)

`keymapImportProviders` contains one to eight `{id, displayName, recognition, inputs}` entries.
IDs are unique within the plugin, start with a lowercase letter, contain only
lowercase ASCII letters, digits and hyphens, and are at most 64 bytes. The
plugin requires `keymapImportProviders: 0`, `backend: 0`,
`backend.launch`, `keymaps.provide` and `keymaps.readSelectedSources`. Its backend starts from a packaged
executable or packaged runtime without discovered runtime dependencies. The
host starts it for an explicit import; it is not a startup or workspace-open
activation event. The permission permits offering mappings; it grants no file
access on its own. `keymaps.readSelectedSources` authorizes only the provider's
declared inputs under the source directory the user explicitly selected for this
import, and only for the lifetime of that import.

`recognition` lists one to sixteen distinct metadata-only probes. A
`{kind: "file" | "directory", path}` probe matches an entry of that kind
beneath the selected root, using the input path restrictions and refusing
symlinks. A `{kind: "root", base: "userConfig", components}` probe matches
the selected directory's exact path beneath the platform's user configuration
directory (macOS Application Support, Windows roaming AppData). Components
contain one to eight safe literal names and may end in one `*`, matching
exactly one directory component; the first component must be literal. The
source matches any probe. Recognition never authorizes reading file contents
or discloses the absolute path to the provider. A host may use probes without
launching backends, and must recheck them on import.

`inputs` lists one to sixteen unique selectors. `{kind: "file", path}` selects
one relative file; `{kind: "directory", path, extension}` selects immediate
children of that directory with the exact lowercase alphanumeric extension,
never recursive descendants. Paths have at most 256 characters, contain no
empty, `.` or `..` segments, backslashes, colons, wildcards, control characters,
or segments ending in a dot or space. Directory selectors have at most 64
matches after scanning at most 4096 directory entries. The native reader must reject symlinks and paths escaping the
selected root, bound each file to 1 MiB and the snapshot to 8 MiB, and expose
only scoped opaque handles in chunks of at most 128 KiB. A manifest cannot
authorize arbitrary paths or access an unselected source.

Core offers `experimental.litheKeymapImport: {versions: [0], providers}` only
to a plugin-owned session with declared providers. The backend selects a
nonempty duplicate-free subset as `{version: 0, providers}`. A request to an
unselected provider is refused. `lithe/keymap/import` carries only
`{providerID, snapshotID}`. The snapshot is an opaque host-owned reference;
the provider never interprets it as a path. Core bounds the operation and
validates normalized results against the host's action catalog. Providers own
source formats and must not silently promote conditional or multi-stroke rules
to global shortcuts. The exact Core commands, limits and fixtures are in the
[Rust Core API](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/rust/contracts/rust-core-api.md#normalized-shortcut-import-validation).

When granted individually, methods `lithe/host/keymapImport/listInputs`
and `lithe/host/keymapImport/readChunk` take `snapshotID` and `providerID`.
Listing returns `{files: [{id, path, byteCount}]}`; a read additionally takes
`fileID`, a nonnegative `offset` and `maximumBytes` from 1 through 131072 and
returns `{data}` containing base64 bytes. Paths are relative to the selected
root and file IDs are opaque. The host binds snapshots to their plugin, session
and provider, revokes them when the import or session ends, and rejects files
replaced or changed after capture. A new snapshot for that provider revokes the
previous one. Errors never disclose absolute paths.

A host that advertises `keymapImportProviders` 0 implements the scoped reader.
A host advertises the capability only with the complete import workflow. The official Node,
Java, Rust and Go SDKs implement `litheKeymapImport` 0.

## Package layout

```text
<plugin-id>/
├── plugin.json                    # this contract
├── lithe-plugin-signature.json    # publisher signature over every other file
├── l10n/<language>.json           # optional translations (see Translations)
└── …                              # resources referenced by plugin.json
```

Every path in `plugin.json` is relative to the package root, uses `/`, and may
not contain `..`, a leading `/`, a backslash, or NUL. Packages may not contain
symbolic links. A host treats an installed package as read-only.

## Manifest

The optional [theme contributions](#theme-contributions) field is also valid on a package without code.

| Field | Meaning |
| --- | --- |
| `schemaVersion` | Always `0`. Any other value is refused with `plugin.schema.unsupported`. |
| `id` | Stable plugin ID: lowercase letters, digits, `.` and `-`. |
| `displayName` | Name shown in plugin management. |
| `version` | Plugin version, `major.minor.patch`. Independent of the Lithe version. |
| `pluginAPIVersion` | Always `0`. Any other value is refused with `plugin.api.unsupported` and `field: "pluginAPIVersion"`. Lithe's own version is never used for compatibility. See [Versioning](#versioning). |
| `requires` | Required: every capability the manifest uses, each with version `0`; see [Capabilities](#capabilities). |
| `requiresTools` | Every tool-definition ID the manifest's launches and runtime dependencies name, and those its backend [resolves](#resolving-a-tool); see [Tool references](#tool-references). |
| `vendor` | `id`, `displayName`, and `signatureRequirement` (see Trust). |
| `repository` | Optional `https://github.com/<owner>/<name>` source repository, at most one trailing `/`; owner and name use ASCII letters, digits, `.`, `_` and `-` and are neither `.` nor `..`. Any other value is refused with `field: "repository"`. Run configuration documents under `.lithe/run/plugin/` record it with the ID, and a plugin installed from another repository does not satisfy them. |
| `permissions` | Capabilities the plugin may ask the host to perform. |
| `activationEvents` | When the host may start each provider. |
| `languages` | Languages the plugin recognizes. |
| `languageServers` | At most one language server per declared language. |
| `executionProviders` | At most one run/test provider per declared language. |
| `settings` | User-adjustable plugin options. |
| `ui` | Host-rendered tool windows, commands and [native terminal providers](#native-terminal-providers). |
| `contributes` | Optional [themes and colors](#theme-contributions) and [snippets](#snippet-contributions) with UI 0. |
| `buildSystems` | Project-level build tools. |
| `commandInstallers` | How the host installs a bare command a launch, agent CLI, required tool definition or packaged build provider needs. Requires `commandInstallers: 0` or `1` and `commands.install`; see [Command installers](#command-installers). |
| `managedRuntimes` | Pinned dependencies qualified by a packaged backend and installed in host-owned storage independent of plugin version; requires `managedRuntimes: 0` and `runtimes.install`; see [Managed runtimes](#managed-runtimes). |
| `toolDefinitions` | Plugin-owned tool policy ([Core foundation](toolchains/README.md)); requires `toolDefinitions: 0`, or `1` when a definition sets the settings-list `category` or `audience`; a host may offer read-only discovery and resolve Build and run tools. |
| `toolchainProviders` | Backend fact-provider declarations ([Core foundation](toolchains/README.md)); requires `toolchainProviders: 0` or `1`, `backend: 0` and `toolchains.provide`. Version 1 uses distinct permission and authority error numbers. |
| `keymapImportProviders` | Independent shortcut import providers; requires `keymapImportProviders: 0`, `backend: 0` and `keymaps.provide`. A host provides access to explicitly selected sources. |
| `pluginExtensions` | [Extension points the plugin offers, and points of other plugins it extends](#extension-points) and therefore depends on; requires `pluginExtensions: 0` and grants no permission. |
| `pluginFunctions` | [Functions the plugin exports to, and calls from, other plugins](#cross-plugin-calls); requires `pluginFunctions: 0` and `backend: 0`, and grants no permission. A host that advertises this capability relays the calls. |

Unknown fields are refused (`plugin.manifest.invalid`) so a host rejects a
package instead of ignoring part of it. A new optional field in an existing
section needs no new version. A semantic change does not automatically justify
a new capability version; it must satisfy [Versioning](#versioning). Existing
versions and strict unknown-field rejection remain in force.

### Languages

`id` is lowercase (`[a-z0-9+_-]`). `fileExtensions`, `fileNames`, and
`projectFileNames` are matched case-insensitively; at least one must be
present. A leading dot is optional only in `fileExtensions` (`.php` equals
`php`). In complete file names, project markers, and management file names it
is part of the name, so `.toolrc` and `.env.example` stay hidden-file names. Optional `dependencies` lists `managementFileNames`,
`projectDependencyPaths`, and `projectBinaryPaths` relative to the project.

#### Grammars and editor configuration

A language has two optional fields, `grammar` and `configuration`. Both are data: the host
reads them from the package and the editor applies them without starting any
process, so a language with a grammar needs no language server, backend, or
activation event, and a plugin may consist of grammars alone.

```json
{
  "id": "http",
  "displayName": "HTTP Request",
  "fileExtensions": ["http", "rest"],
  "grammar": { "kind": "textmate", "path": "grammars/http.tmLanguage.json" },
  "configuration": {
    "lineComment": "#",
    "blockComment": ["/*", "*/"],
    "brackets": [["{", "}"], ["[", "]"]],
    "autoClosingPairs": [["{", "}"], ["\"", "\""]]
  }
}
```

- `grammar.kind` names the highlighting engine. The contract defines only
  `textmate`; another engine is added as a new kind, so a plugin can move
  between engines without changing anything else.
- This is a static package contribution: `languages[]` belongs to the manifest
  and `grammar.path` references a package JSON file. No public host method accepts
  inline grammar JSON to dynamically register, replace, or dispose a highlighting
  provider. Live installation/update/withdrawal of eligible static packages does
  not imply such an API or automatic reload after arbitrary file changes;
  installed packages remain read-only.
- Adding another language or grammar using the supported structure needs only
  plugin data; changing its rules needs no contract change. A new
  engine or capability kind still needs an implemented host adapter and an
  explicit contract; an arbitrary new `kind` string cannot supply one.
- This contribution does not register completion, hover, definition, symbol,
  formatting, rename, or Code Action providers backed by ordinary plugin
  functions. A backend binds the provider types a host routes with
  [`editor/registerProviders`](#editor-language-feature-providers);
  existing LSP support and `editor/registerActions` are separate capabilities.
- `grammar.path` is a package-relative file that stays inside the package.
  Hosts read it read-only from the installed package, pass its text to
  `plugins.declarative.decodeGrammar`, and register the returned `source`, the
  text Core validated byte for byte, under the returned `scopeName`. A grammar
  Core refuses is `plugin.grammar.invalid` with the failing field (such as
  `grammar.repository.string.patterns[2].begin`); the language then opens as
  plain text and the rest of the plugin keeps working.
- A TextMate grammar is the JSON form VS Code reads, a `.tmLanguage.json`
  file; plist and YAML grammars are converted to JSON first. The fixture
  [`fixtures/languages/grammars/http.tmLanguage.json`](fixtures/languages/grammars/http.tmLanguage.json)
  is a complete example. A grammar is an object with `scopeName`, 1 to 128
  bytes of ASCII letters, digits, `.`, `-`, `_`, and `+`, and a `patterns`
  array, and optionally `repository`, `injections`, and `name`. Every rule is
  an object. The editor reads `include`, `match`, `begin`, `end`, `while`, `name`,
  `contentName`, `captures`, `beginCaptures`, `endCaptures`, `whileCaptures`,
  `patterns`, `repository`, and `applyEndPatternLast` (`true`, `false`, `0`,
  or `1`), and Core refuses a grammar where one of them has another type.
  Captures are an object keyed by group number or an array by position;
  object keys that are not group numbers are ignored. Every other key, such as
  `comment`, `fileTypes`, or `uuid`, is ignored. Root-level `firstLineMatch`
  is optional [file association metadata](#first-line-matching).
- Core accepts at most 2 MiB, 16384 rules counting every pattern, repository
  entry, and capture, rules nested 32 deep, regexes of 32 KiB, capture group
  4096, `name` and `contentName` of 1024 bytes, `include` targets and
  repository keys of 256 bytes, and 64 injections with selectors of 1024
  bytes. VS Code's own grammars, the largest of which is C++ at 662 KiB and
  3165 rules, are well within these bounds.
- Highlighting rules use the Oniguruma syntax TextMate grammars are written
  in. The editor compiles them. An unsupported rule never matches, and the
  rest of the grammar still applies.
- `include` is `$self`, `$base`, `#name` for a repository entry, or `scope` or
  `scope#name` for another grammar. Another grammar resolves against those the
  editor has, its own and those of enabled plugins, which is how a grammar
  embeds a language such as CSS inside HTML; an include that resolves to
  nothing matches nothing, as in VS Code.
- `injections` is an object of rules keyed by scope selector, run as VS Code
  runs them: where the scopes at a position match a selector, the rule's
  patterns are tried alongside the current rule's. The match that starts
  earlier wins; at the same start the current rule wins, unless the selector
  has the `L:` prefix. Only the grammar a document is tokenized with applies
  its injections; those of a grammar it includes do not, which is how
  `text.html.php` marks `<?php` inside the tags, scripts, and styles of the
  HTML it includes. Each injection is a rule checked and counted like any
  other. `injectionSelector` is not supported, since no grammar is injected
  into another, so it is ignored and not checked.
- A plugin grammar replaces the editor's own grammar of the same `scopeName`
  while the plugin is enabled. Two plugin languages cannot register the same
  scope: the first keeps it, and the other is reported and opens as plain
  text.
- `configuration` sets `lineComment`, `blockComment` (open and close),
  `brackets`, and `autoClosingPairs`. Each delimiter is 1 to 16 bytes without
  control characters; each list has at most 32 pairs.
- Plugin grammars never run on the editor UI thread. The host bounds the
  backtracking of each regex search and the time one line may take, so a
  grammar cannot stall editing; a line not yet tokenized, or that the grammar
  could not tokenize within that budget, is drawn as plain text.

#### First-line matching

A packaged TextMate grammar can add an optional root-level `firstLineMatch`
pattern for extensionless scripts or formats with a signature on the first
line. The package uses its existing `languages: 0` declaration and points
`grammar.path` at the grammar file. Earlier hosts ignore the hint and can
still install the package and apply its existing file associations and
highlighting. See the [fixture manifest](fixtures/languages/first-line.plugin.json)
and [grammar](fixtures/languages/grammars/sample.tmLanguage.json).

To keep the editor's existing highlighting for a contributed language, omit
`languages[].grammar` and package the hint in
[`grammars/<language-id>.first-line.json`](fixtures/languages/grammars/sample.first-line.json).
The standalone file is a JSON object of at most 4096 UTF-8 bytes with the same
`firstLineMatch` field. Earlier hosts ignore this resource. An explicit grammar
declaration takes precedence over the standalone file.

Core interprets this hint as a Rust regular expression of 1–512 UTF-8 bytes.
For example, `"firstLineMatch": "^#! */opt/tools/sample(?: |$)"` matches the
interpreter followed by a space or the end of the line. The pattern cannot
match empty input. The regex compiler and its DFA cache each have a 256 KiB
size limit. Unsupported or invalid hints are treated as absent. The original
grammar source continues to supply highlighting rules.

The editor tries this hint for text whose basename contains no dot, after
existing user and path associations. It checks only the complete decoded
first line without the terminator. Empty lines, lines longer than 1024 UTF-8
bytes and lines containing CR, LF or NUL are ineligible. A match must consume
text at the start of the line. The first match in the enabled language
registry supplies the language ID for editing and for language services.
The matcher reads text without starting a process.

### Language servers

| Field | Meaning |
| --- | --- |
| `languageID` | A declared language. |
| `languageIdentifier` | LSP `languageId` for documents; defaults to `languageID`. |
| `launch` | `{"kind": "packaged", "path": …}` runs an executable inside the package. `{"kind": "systemCommand", "commands": [...]}` lists bare command names the host resolves with its tool discovery (PATH, project toolchains, user overrides). `{"kind": "runtime", …}` starts a package file with a packaged or discovered runtime; see [Runtime launch](#runtime-launch). `{"kind": "backend", …}` has the plugin backend answer the command line at each start; see [Backend-resolved launch](#backend-resolved-launch). The launch fields are described in [Process start](#process-start). |
| `arguments` | Arguments passed to the server, written as [launch templates](#launch-templates). |
| `validationArguments` | Probe that must exit with status 0 before a candidate is used; empty means the host trusts the candidate and lets the LSP handshake decide. |
| `runtimeDependencies` | Tools the host must discover and pass to the server, each a tool-definition ID that `requiresTools` lists (see [Tool references](#tool-references)). The host exports each path as `LITHE_<TOOL>_PATH` (`LITHE_NODE_PATH`, `LITHE_GO_PATH`; a user-set value takes precedence) and prepends its directory to the server's `PATH`, because servers such as gopls run the tool themselves and an app opened from the Dock does not inherit the shell `PATH`. A project-local copy is never chosen, since servers start automatically when a file opens. |
| `initializationOptions` | A JSON object sent as the LSP `initializationOptions`. Every string value inside it is a launch template. |
| `indexingExclusions` | The array in the server's workspace configuration that the host fills with the workspace's excluded directories; see [Indexing exclusions](#indexing-exclusions). |
| `hostIntegration` | Reserved. Core implements no host integration, so any ID is refused; see [Language server host integrations](#language-server-host-integrations). |
| `executesProjectCode` | `languageServers` 1. Whether the server runs code or configuration the workspace controls, such as build scripts it imports or project-local plugins it loads. Absent means `true`: the server starts only in a trusted workspace. Declare `false` only for a server that reads the project's files as text and runs nothing from them; see [Workspace trust](#workspace-trust). |
| `requestMethods`, `commands`, `serializedCommands`, `forwardNotifications`, `state`, `remote` | What the plugin backend may ask of the running server and how the host keeps its state; see [Plugin-owned sessions](#plugin-owned-sessions). |

One language server runs for a language, and the user chooses it. Several enabled
plugins can serve the same language, for example a lightweight navigation server
and a complete one; they stay enabled together, and the user can also run a
server no plugin declares. Without a choice the first plugin by ID serves the
language. Enabling a plugin, or confirming the installation of an enabled one,
makes its server the choice for the languages another enabled plugin serves too,
unless the user chose a server of their own; the host tells the user and the
choice can be changed back. The user's configuration can also replace the
server's command, arguments, environment, `initializationOptions` and workspace
configuration, so a plugin must not assume the running server is its own: a
feature that needs the plugin's own server is refused while another one is
selected.

The host owns the language-server process lifecycle, the LSP session, and
stopping the process when the provider is disabled. A build provider with its own
process is the same kind of process: it declares `launch`, `arguments`,
`validationArguments`, `runtimeDependencies`, and `initializationOptions` with
the same meaning and validation; see [Build providers](#build-providers).

The host keeps a language server's hover answers for the life of its LSP
session, so resting on the same symbol again does not wait for the server. A
kept answer is shown for the document version and position it was asked for,
and for any other position inside the answer's `range` when that range lies on
the requested line and contains the requested position. A session keeps at most
32 answers and drops the least recently used one first. The host never keeps an
empty answer, an error, an answer with more than 64 KiB of text, or an answer
that arrives after the kept answers were forgotten; each of these is delivered
and asked for again next time. Every kept answer is forgotten when a document
opens, changes, is saved or closes; a workspace file changes on disk; settings or
indexing exclusions change; a command runs; a plugin backend sends
`languageServer/request` or `languageServer/notify` to the server, or the host
sends a notification to a plugin backend; the server sends the client any
request or ends a `$/progress` report; and when the session stops. A server
whose hover changes for any other reason announces it with a request, such as a
refresh, or by ending a progress report.


#### Language server host integrations

`hostIntegration` is reserved. Core implements no host integration and never
matches on a language ID, a server ID or a tool name: everything a language
needs beyond its launch comes from the plugin's own backend, providers and
declarations. Any `hostIntegration` ID is refused with
`plugin.integration.unsupported`, at `languageServers[<n>].hostIntegration.id`,
so a manifest naming one fails validation instead of loading without it. A build
system's `hostIntegration` is a separate declaration with the same rule; see
[Host integrations](#host-integrations) under [Build systems](#build-systems).

A plugin that declares a language owns its process-backed features: the host
stops running its built-in tools for that language, so a missing or disabled
plugin never falls back to them. A feature that none of the plugin's
`executionProviders` supplies is unavailable for the language.


#### Workspace configuration

A language server may declare `workspaceConfiguration`, an object whose
string leaves may be `${setting:<id>}` templates.
Core expands it with the merged settings
(`plugins.declarative.workspaceConfiguration`, and the launch plan's
`workspaceConfiguration`), answers the server's `workspace/configuration`
requests by section path from it, and sends
`workspace/didChangeConfiguration` after `initialized`. Hosts send a new
value with `lsp.updateWorkspaceConfiguration` when an `immediate` setting
changes; the running server receives it without a restart. The value
replaces the whole configuration. For a server whose
[backend-resolved launch](#backend-resolved-launch) answer carried its own
`workspaceConfiguration`, the new value comes from the launch function
again, not from the declaration.

#### Indexing exclusions

The user can exclude workspace directories from indexing, and directories Git
ignores can be excluded too. Many servers index every directory unless one of
their own settings lists the ones to skip. A server whose setting does so
declares `indexingExclusions`, and the host keeps that setting filled; Core
never guesses the setting from the language, the server or the tool.

| Field | Meaning |
| --- | --- |
| `section` | Dotted path of the array in the workspace configuration, such as `gopls.directoryFilters`; at most 8 non-empty keys without whitespace. |
| `entry` | One excluded directory. `${path}` appears exactly once and is the directory's workspace-relative path separated by `/`; no other template is allowed. |
| `rootEntry` | The entry for the workspace root itself. Without it the root is `entry` with the path `.`. |
| `default` | What the server uses when the configuration has no such array, at most 32 entries. |
| `pathSyntax` | `literal` (default) or `glob`: how the server reads the path. |

- The host answers `workspace/configuration` and sends
  `workspace/didChangeConfiguration` with the excluded directories appended,
  in order, to the array at `section`. It never changes the stored
  configuration, so removing an exclusion restores the user's array exactly.
- An array the configuration already has is kept and the entries are added
  after it; an entry already present moves to the end, because filters such as
  gopls's are read in order and the last match wins. Without an array the
  host starts from `default`, so the server's own default still applies.
- A configuration written with dotted keys (`"gopls.directoryFilters"`,
  `"gopls": {"directoryFilters": …}`) is normalized to nested objects along
  `section` before the entries are added; unrelated settings are kept.
- With `glob`, a directory whose name contains `*`, `?`, `[`, `]`, `{` or `}`
  is left out, since writing it would exclude every directory the pattern
  matches.
- When the excluded directories change, a running server receives
  `workspace/didChangeConfiguration` again. A server without
  `indexingExclusions` sees its configuration unchanged; the host still stops
  sending it the documents, diagnostics and file changes of excluded
  directories.
- A text field is at most 256 bytes without control characters, and
  `rootEntry` and `default` entries are literal. A violation is
  `plugin.manifest.invalid` at `languageServers[<n>].indexingExclusions.<field>`.

```json
"indexingExclusions": {
  "section": "gopls.directoryFilters",
  "entry": "-${path}",
  "rootEntry": "-",
  "default": ["-**/node_modules"],
  "pathSyntax": "glob"
}
```

#### Plugin-owned sessions

A plugin backend drives its own server only through what the server
declares. A server may declare:

| Field | Meaning |
| --- | --- |
| `requestMethods` | LSP methods the backend may send with `languageServer/request` or `languageServer/notify`; at most 64. |
| `commands` | The `workspace/executeCommand` commands the backend may run; at most 128. Declared exactly when `requestMethods` lists `workspace/executeCommand`. |
| `serializedCommands` | A subset of `commands` that runs one at a time: a request for a command already running joins it and receives the same answer. |
| `forwardNotifications` | Server notifications the host forwards to the backend; at most 32. |
| `state` | `{scope: "workspace", retention: {maxEntries, maxAgeDays}}`. The host prunes the server's per-workspace state directories (see below). `maxEntries` is 1 to 64, `maxAgeDays` 1 to 365. |
| `remote` | `supported` (default) or `unsupported`. |

- A name is non-empty text of at most 256 bytes without whitespace or control
  characters, unique within its list. Names the host sends itself
  (`initialize`, `initialized`, `shutdown`, `exit`, `textDocument/didOpen`,
  `didChange`, `didClose`, `didSave`, `willSave`, `willSaveWaitUntil`,
  `workspace/didChangeWorkspaceFolders`, and every `$/` method) cannot appear
  in `requestMethods` or `forwardNotifications`.
- A server that lists `requestMethods` or `forwardNotifications` requires the
  `languageServer.request` permission; declaring the permission without such a
  server is `plugin.manifest.invalid`.
- The launch plan's `sessionPolicy` is these fields as sorted lists plus
  `serverID` (the `languageID`), `gates` and, when declared, the server's
  `indexingExclusions`. The host sends it unchanged as
  `lsp.startServer.sessionPolicy`; Core's LSP engine enforces it, so a host
  cannot widen it and a backend cannot step outside it.
- A server with `remote: "unsupported"` is not started for a remote
  workspace: `lsp.startServer` answers `not_supported`.

What the engine enforces on `lsp.pluginServerRequest` and
`lsp.pluginServerNotify`, the two commands behind the host methods:

- A request must be in `requestMethods`, and a `workspace/executeCommand`
  must carry a `params.command` in `commands`; anything else is
  `plugin.host.methodNotDeclared`. A notification may be
  `workspace/didChangeConfiguration` (the backend always knows the server's
  settings; the value also becomes the settings the server reads through
  `workspace/configuration`) or a `requestMethods` entry other than
  `workspace/executeCommand`. The host's own methods stay refused.
- The session must belong to the calling plugin
  (`plugin.host.foreignContribution` otherwise) and be running
  (`plugin.host.languageServerUnavailable` otherwise, including every request
  still pending when the process stops, crashes, restarts, or the plugin is
  disabled).
- A request waits at most `timeoutMilliseconds` (default 60000, at most
  300000) and ends with `plugin.host.timeout`; cancelling it sends the server
  `$/cancelRequest` and ends it with `plugin.host.cancelled`. A server's JSON-RPC
  error is `plugin.host.languageServerError` with `details: {code, message}`;
  the server's `data` is not forwarded. A result over the host's result bound
  is `plugin.host.limitExceeded`.
- A **gate** is `{id, until: "notification", method, match}`, declared by the
  launch answer. It opens when the server sends a notification with that
  `method` whose params contain every member of `match` (nested objects match
  the same way). Until every gate has opened, `request` calls wait in order,
  at most 128; the 129th is `plugin.host.busy`. A waiting request still obeys
  its timeout and cancellation. Notifications are never held.
- The first request for a `serializedCommands` command runs; a later request
  for the same command, while the first is running or waiting, joins it and is
  answered with the first one's outcome. Cancelling the first request ends the
  joined requests with it.
- `forwardNotifications` reach the backend as
  `lithe/host/languageServer/didReceiveNotification`.
  `workspace/didChangeConfiguration` is the only notification Core consumes
  itself.

**State and retention.** The host keeps one state directory per workspace for
each server, under the plugin's storage (never under the package or application
bundle), and gives the server its own as `workspaceStateDirectory`. The
directories survive disabling and updating the plugin. The plugin chooses the
sub-directory names inside its `workspaceStateDirectory`; the host chooses the
names of the per-workspace directories themselves and never looks inside them.

The host refreshes a workspace directory's modification time on every start of
the server and sweeps in the background after a start. It asks
`plugins.languageServers.stateRetention` with `{retention, nowUnixSeconds,
entries: [{name, lastModifiedUnixSeconds}], activeNames}`, where `entries` are
the per-workspace directories it found and `activeNames` are those of open
workspaces, and deletes the `expiredNames` it returns: a directory older than
`maxAgeDays` and, of the rest, all but the newest `maxEntries` that open
workspaces leave free. A workspace that is open is never pruned. Names that are
not a single path component are ignored, and the host deletes only names it
listed. A plugin that declares no `state.retention` keeps everything.

The host can also discard the state of one workspace; the server rebuilds it
the next time it starts. That is an engine path only, with no user-facing
action.

**Preparation status.** `languageServer/setStatus` reports how ready the
server is. It exists because `lithe/function/progress` belongs to a call that
is running, while preparation (importing a build, indexing) outlives any call.

Example package: `fixtures/languages/language-server-backend-launch.plugin.json`.
### Structured plugin diagnostics

Every plugin-owned process may negotiate `capabilities.experimental.litheLogging`:
the host offers `{ "versions": [0] }` in `initialize`, and the SDK answers
`{ "version": 0 }`. The official SDKs require that offer. The protocol has no
version of its own: its version is `pluginAPIVersion`, and it is negotiated
independently of the other runtime protocols.

After successful initialization, the backend sends a JSON-RPC notification
`lithe/log`. Its params contain only these fields; unknown fields are rejected:

| Field | Meaning |
| --- | --- |
| `kind` | `operationFinished`, `operationFailed`, `degraded`, or `recovered`. These select INFO, ERROR, WARN, and WARN catalog events respectively. |
| `operation` | A registered function ID (up to 64 bytes), `function-call` for a longer registered ID, a supported `lithe/build/*` or `lithe/vcs/*` request method, `lithe/keymap/import`, or the SDK-owned stages `initialize`, `shutdown`, `notification`, `result-encoding`. Arbitrary display labels and user input are refused. |
| `durationMs` | Required for finished/failed, absent for degraded/recovered. Monotonic elapsed integer milliseconds, 0 through 9007199254740991. |
| `code` | Required except for finished. Stable category, 1–64 ASCII bytes from letters, digits, `._:/-$`; never an exception message, command line, query, or response body. |
| `count` | Optional affected item count, a nonnegative JSON safe integer. |
| `operationId` | Optional originating wire operation ID, 1–128 ASCII token bytes. The SDK obtains it from the call context. Core resolves a still-active wire request to its host operation; unknown or retired IDs provide no correlation. |

The notification must precede the corresponding RPC response so its wire ID
still belongs to the active host operation. Cancellation is an expected result
and does not produce an operation failure. The SDK owns automatic function and
domain request terminal facts; plugin handlers must not duplicate them. A
handler records a warning only when it actually recovers or returns a degraded
result. Frequently repeated read/preview/poll functions suppress successful
terminal facts; their failures remain observable.

Core supplies the installed plugin ID and routes these facts to
`plugins/<id>/host`. Plugins cannot provide an event ID, channel, severity,
message, arbitrary fields, error body, or writer path. The fixed catalog events
are `plugins.operation.finished`, `plugins.operation.failed`,
`plugins.operation.fallback_selected`, and `plugins.operation.recovery_finished`.
Malformed or unnegotiated input produces one category-only
`plugins.diagnostics.rejected` warning per process session, without retaining
the rejected payload. Ingress admits at most 600 facts per minute per session,
then uses the existing bounded Core handoff to the host's single writer;
overload increments its dropped counter. No polling timer or extra writer is
created. Fixture: `fixtures/backend/plugin-logging.json`.

Declarative contributions have no plugin process to send `lithe/log`, so whoever
executes the declared work records the same `plugins.operation.finished` and
`plugins.operation.failed` events on the same `plugins/<id>/host` channel. A
declarative plugin writes no logging code. Each start of a `languageServers[]` or
`debugAdapters[]` entry is one `languageServer/start` or `debugAdapter/start`
operation, from launch resolution until `initialize` succeeds. Each run of a
`buildSystems[]` command source for a model, dependencies, or test discovery
is one `lithe/build/model`, `lithe/build/dependencies`, or
`lithe/build/discoverTests` operation, using the SDK request names. Each
installation of a [command installer](#command-installers) the user confirmed is
one `commandInstaller/install` operation, from planning the chosen target until
every provided command is in its directory. A consented native library load is
one `nativeView/open` (for terminals, `terminalProvider/open`) operation: file and digest validation (`resolve`), library
loading (`launch`) and ABI binding/open (`initialize`). A failure carries one `code`:

| Code | Meaning |
| --- | --- |
| `host.planFailed` | The declared command could not be planned |
| `host.executableUnavailable` | The declared executable or launch input could not be resolved |
| `host.launchFailed` | The resolved process could not be started or a native library could not be loaded |
| `host.initializeFailed` | A server or adapter failed its `initialize` handshake, or native view initialization failed |
| `host.timedOut` | The attempt exceeded its deadline |
| `host.exitedEarly` | A server or adapter exited before `initialize` succeeded |
| `host.commandFailed` | A build command or an installation exited unsuccessfully |
| `host.outputInvalid` | A build command's output is not a valid document, or an installation that exited successfully did not provide its commands |

User cancellation and superseded attempts record nothing. Plugin output, paths,
and error text never appear in these facts. The executing owner and the
host-facing command are specified as `diagnostics.recordPluginOperation` in
[`rust-core-api.md`](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/rust/contracts/rust-core-api.md).

Severity follows the actual result. An operation that failed for the user is
ERROR, a recovery or fallback is WARN, and a useful successful user operation
is INFO. The source stream is not a severity: unclassified stderr is DEBUG
evidence, while standard `window/logMessage`/`window/showMessage` types retain
their explicit error/warning/info/detail semantics through separate catalog
events. Raw stdout is reserved for protocol frames. Source code, credentials,
SQL, HTTP headers/bodies, terminal history, protocol payloads, and command
output must never be included in diagnostic fields.

Native upstream files may use `${logDir}` only when the host supplies the
current local writable session directory. They remain separate files, not
structured catalog events. Keep metadata and caches in `${stateDir}` or
`${workspaceStateDir}`, and never infer a writable log path from `${pluginDir}`.
These runtime files do not modify installed resources or participate in build
resource reuse. Hosts without a local `logDirectory` reject launches requiring
`${logDir}`.

### Plugin settings

A plugin may declare options the user can change, one set per plugin and
shared by every workspace. The host shows them on the plugin's page, stores
the values, and passes the stored values as `settings` (setting ID to JSON
value) with each launch plan request. A change restarts the plugin's processes
unless the setting's [`effect`](#placement-scope-effect-and-page-buttons) says otherwise.

```json
"settings": [
  { "id": "heapMB", "type": "integer", "title": "Maximum memory",
    "default": 2048, "minimum": 512, "maximum": 8192, "unit": "MB" },
  { "id": "logLevel", "type": "enum", "title": "Log level", "default": "info",
    "options": [{ "value": "info", "title": "Information" }, { "value": "debug", "title": "Debug" }] },
  { "id": "telemetry", "type": "boolean", "title": "Send usage data", "default": false }
]
```

| Field | Meaning |
| --- | --- |
| `id` | Starts with a lowercase letter, then letters and digits. Unique within the plugin. |
| `type` | `integer` (requires `minimum` and `maximum`, optional `unit`), `enum` (requires one to sixteen `options`, each `{value, title}`; values contain only letters, digits, `.`, `_`, `-`), `boolean`, `multiSelect` (one to 32 `options`; the value is an array of distinct option values), `text` (requires `pattern`, matched against the whole value; optional `maxLength`, default 256 and at most 1024 Unicode scalars; optional `placeholder`), or `file` and `directory` (an absolute path of at most 1024 Unicode scalars, or empty for "not set"; optional `placeholder`). Text and paths never start with `-` and contain no control characters. |
| `title`, `description` | Text the host shows. Write it in English; the package may [translate](#translations) it for other interface languages. |
| `default` | Value used until the user changes it. Its JSON type follows `type`, and it must be accepted by the declaration. |

Because every value is a number, a boolean, or one of the declared option
values, a setting can never inject extra arguments or change which package
file runs. A stored value the declaration no longer accepts (for example after
an update narrowed a range) is replaced by the default; a launch never fails
for it. Values for undeclared IDs are ignored. A template that is exactly one
`${setting:<id>}` keeps the setting's JSON type, so an `initializationOptions`
value can be a number or boolean; inside longer text the value is substituted
as text. Declaring settings, or referring to an undeclared one, is refused
with `plugin.manifest.invalid` or `plugin.template.invalid`. The settings
declaration is not part of an install review's program list, because no value
can change what runs beyond what the templates already show.

#### Placement, scope, effect, and page buttons

A setting may also say where it is shown and when a change takes effect, so
a plugin can place its options anywhere in the host's settings without the host
knowing the plugin. Hosts keep only generic registration points: a page per
language and per build system, sections, one control per setting type, a
project/global layer switch, and buttons. What appears there comes from the
manifest. Fixture: `fixtures/settings/settings.plugin.json`.

```json
"settings": [
  { "id": "dialyzer", "type": "boolean", "title": "Dialyzer", "default": true,
    "scope": "project", "effect": "immediate", "page": { "languageID": "elixir" } },
  { "id": "mixEnv", "type": "text", "title": "MIX_ENV", "default": "dev", "pattern": "[a-z]+",
    "scope": "project", "page": { "languageID": "elixir" }, "section": "Server" }
],
"settingActions": [
  { "id": "rebuildPlt", "title": "Rebuild PLT", "function": "dialyzer.rebuild",
    "page": { "languageID": "elixir" }, "confirm": true }
]
```

| Field | Meaning |
| --- | --- |
| `scope` | `global` (default): one value for every project. `project`: the open project may override it. |
| `effect` | When a change takes effect. `restart` (default): the next start of the plugin's processes. `immediate`: pushed to the running language server through `workspaceConfiguration`. `reload`: the next build-model reload; hosts reload the plugin's build models. `nextRun`: the next run or build command. |
| `page` | `{ "languageID": … }` or `{ "buildSystemID": … }`: the settings page that shows the setting besides the plugin's own page. Any plugin may add to a page; the host shows the page while an enabled plugin contributes to it. |
| `section` | Heading the setting is grouped under on its page. |

`settingActions` (at most 16, sorted by unique `id`) are buttons the host
draws on the plugin's page and on their `page`. Each invokes the plugin
function `function` of the same plugin with empty params, served by the
plugin's own provider process for the open project (see
[plugin functions](#plugin-functions)). `confirm: true` makes the host ask
first. The host owns the button and knows nothing about what the function
does. Declaring actions counts as using `settings`.

Placement and use rules, checked by Core at validation:

- An `immediate` setting may appear only in a language server's
  `workspaceConfiguration`; it never reaches a command line or
  `initializationOptions`, so a change never needs a new process.
- A `text`, `file`, or `directory` setting is a whole template value or the
  value of one `name=` argument, never part of a longer argument.

**Layers.** Hosts store a global value per plugin and setting, and a project
value in the project's `.lithe/plugin-settings.json`
(`{pluginID: {settingID: value}}`, meant to be shared through version
control). They send both as `settings` and `projectSettings`; Core merges
them as project (for `scope: "project"` only), then global, then default,
skipping a stored value the declaration no longer accepts.
`plugins.declarative.resolveSettings` returns each effective value with
its `source` (`project`, `global`, or `default`).

#### Settings regions

`settingRegions` (at most 16, unique `id`s, at most one per page) gives a
plugin a part of a settings page that the host cannot describe with declared
rows: search keywords, a view (backend or native), or both. A region sits
on its `page` (as for settings, plus `{ "compilerID": … }` for a compiler
page), or on the plugin's own Settings tab when it names no page. Fixture:
`fixtures/settings/settings.plugin.json`.

```json
"settingRegions": [
  { "id": "plt", "page": { "languageID": "elixir" },
    "keywords": ["PLT", "dialyzer cache"], "view": { "function": "settings.plt" } }
]
```

| Field | Meaning |
| --- | --- |
| `id` | Starts with a lowercase letter, then letters and digits. View events name it as `settingRegionID`. |
| `page` | The page the region appears on; the plugin's own Settings tab when absent |
| `keywords` | 1–32 distinct words (ignoring case) of 1–64 characters without line breaks or surrounding spaces. Settings search finds the page by them in addition to the page title and the declared rows, and opens the page at this plugin's part. |
| `view` | `{function}`: the plugin view drawn between the page header and the plugin's declared rows on that page |
| `nativeView` | [Native library view](#native-library-views) instead of `view`; a backend is optional |

A region declares `keywords`, one of `view` and `nativeView`, or both keywords
and one body. Keywords alone need no backend; `view` needs what [plugin views](#plugin-views) need. Translations
may add keywords for other languages, and the page projection lists the
declared keywords followed by the translated ones that differ, so the page is
found in both languages. Declaring regions counts as using `settings`. A
region never stores values: its bound controls edit the same draft as the
declared rows.

#### Source-backed settings editors

An action may declare `sourceEditor: {"editFunction":"compiler.prepareSettings"}` and require `sourceSettings: 0` (or `1`, below)
alongside `settings: 0`. The host invokes the read function only after an
explicit user action; opening its page must not run project wrappers or tools.
The function must **only read** and return the
non-sensitive `litheSettingsSources` snapshot described below. It never returns
source documents. Source-editor actions may use `page: {"compilerID":"<id>"}`
to appear under Build, Execution, Deployment; other placements
retain their existing behavior. The editor, tables, pickers, theme, cancellation
and explicit Save/Cancel actions belong to the host. The plugin owns formats,
upstream discovery, module identity, supported choices and effective values.

A source editor requires the plugin's own backend. Its optional `languageID`
names a declared language server: the host makes it ready before querying.
Its optional `buildSystemID` names a declared build system: each detected instance
contributes `{root,options,tool,model}` from the same resolved native executable,
stored options and upstream model used for Build. Reads receive
`{context:{language,builds:[...]}}`; each `model` contains only the upstream
`projects` projection, without task/run lists or document contents. `language`
is the host interface language. No build selection is inferred from a tool's name.
The read function receives `operation:"readAfterSave"` after publication and
must refresh the upstream tool's native configuration before projecting it.

Snapshot fields (unknown fields are rejected):

| Field | Contract |
| --- | --- |
| `format`, `version`, `title` | `litheSettingsSources`, `0`, and a localized nonblank title of at most 256 UTF-8 bytes. The complete snapshot is at most 2 MiB. |
| `groups` | 1–32 ordered `{id,title,layout,rowTitle?}` sections. `layout` is `form`, `table`, or (version 1) `sidebar`; table rows use source titles in the first column and their fields as value columns. A `sidebar` group lists its sources for navigation, like a module list, and shows the fields of the one the user selects. |
| `sources` | At most 1024 `{id,group,title,path,revision,writable,fields,parent?}` bindings. `parent` (version 1, `sidebar` groups only) is the ID of an earlier source of the same group under which the host nests this one, at most 8 levels deep. `path` is normalized, workspace-relative, slash-separated, at most 4096 bytes and contains no empty/dot/parent components, drive letters or backslashes. Duplicate IDs or paths are rejected. Native adapters must additionally reject native file aliases and any installation resource. |
| `revision` | `missing`, or `sha256:` followed by 64 lowercase hexadecimal digits covering the exact source bytes. Reading a missing source does not create it. |
| `fields` | 1–32 `{id,title,description?,section?,kind,value,effectiveValue,inheritedValue?,effectiveSource,options?,entryKinds?,attributes?}` records per source. `section` (version 1) is a localized label of at most 64 bytes: in a `sidebar` group each distinct section becomes a tab, in order of first appearance, and fields without one come before the tabs; in a `form` group it is a subheading. Table fields have no section. IDs are opaque identifiers using only lowercase ASCII letters, digits and hyphens, at most 128 bytes; labels are nonblank and at most 256 bytes, descriptions at most 2048 bytes. Only explicitly non-sensitive fields may be projected. |
| Field values | `value:null` means absent/inherited. `effectiveValue` comes from the upstream tool and may also be null if there is no value. `inheritedValue` is the upstream value after removing a local override; omit it or use null when unknown. `effectiveSource` is a localized origin label of at most 1024 bytes. |
| Field kinds | `enum` with 1–64 distinct `{value,title}` options; `boolean`; `text` up to 8192 bytes; `stringList` or `fileList` with at most 256 nonblank strings, each at most 4096 bytes; (version 1) `entryList`, described below. Non-enumeration fields omit options. `fileList` adds the host's file picker; list editing uses one item per line, preserving spaces and platform path spelling. Only `entryList` fields have `entryKinds` and `attributes`, and tables cannot hold them. |

**Entry lists (version 1).** An `entryList` is an ordered list of typed
entries, such as a module's dependencies or source folders. The host shows it
as a list with an add menu, remove, move up and move down, and one column per
attribute; a read-only source shows it without those controls.

| Member | Contract |
| --- | --- |
| `entryKinds` | 1–16 `{id,title,input,extensions?,choices?}` in add-menu order. `id` is an opaque identifier, `title` a localized menu item. `input` is `file` or `directory`, which open the host's native picker, or `choice`, which offers `choices`. A `file` kind may list up to 16 `extensions` (ASCII letters and digits, no dot) to filter the picker. A `choice` kind has 0–1024 distinct `{value,title,detail?}` choices: `value` up to 4096 bytes, `title` up to 256, `detail` up to 1024; with none, nothing of that kind can be added now. |
| `attributes` | 0–4 per-entry columns `{id,title,kind,options?}`. `kind` is `boolean` or `enum`, which has 1–64 distinct `{value,title}` options. |
| Value | Up to 256 entries `{kind,value,title?,detail?,attributes?}`. `kind` names a declared entry kind; `value` is nonblank, at most 4096 bytes, and no two entries share both `kind` and `value`. `title` (at most 256 bytes) and `detail` (at most 1024) are display text; without a title the host shows `value`. `attributes` maps declared attribute IDs to a boolean or one of the attribute's option values; an absent key means the plugin's default, which the host shows as off or as the first option. |
| Edits | `value` is the native list in its order. Display text never makes two lists differ and never reaches the edit function, which receives `[{kind,value,attributes?}]`. A `file` or `directory` entry the user adds carries the picker's absolute native path; the plugin decides how to store it, for example relative to the source. An added `choice` entry must be one of the kind's current choices or an entry the field already holds, so the host cannot introduce a value the plugin did not offer. An empty list is an explicit value, not inheritance. |

Version 1 adds `sidebar`, `parent`, `section` and `entryList` without changing
the snapshot `version` (still `0`) or anything a version-0 snapshot means. A
plugin whose snapshots use them requires `sourceSettings: 1`; a host that
supports only version 0 rejects such a snapshot and does not install the plugin.

No secret/password field, arbitrary script, CSS or host action is accepted.
All plugin-provided labels and choices use the current interface language.
Raw source content, credentials and unrelated configuration stay private to
the plugin and native adapter; they must not appear in RPC, normal controls,
model inputs or logs. The host presents inherited values without creating an
override, maintains drafts and displays each confirmed target path. Core
`plugins.settings.sourceState` supplies `inputs`, `inheritedInputs`, ordered
`layout`, native I/O `limits`, and `effectiveDisplays`. The latter describes
inherited non-enum values and actual values differing from explicit raw values as `unknown`, `text`,
`boolean`, or list `count`, with an `inherited` flag; the host localizes these presentation hints. An
`entryList` draft is `entries`, its entries in order, and its effective display
is a `count`.

On explicit Save the host uses `plugins.settings.sourceEdit` to derive only
changed raw fields. It captures each target with a bounded native reader,
verifies the snapshot revision and current workspace/package ownership, and
creates a private **already existing empty** staging file. It invokes the
distinct `sourceEditor.editFunction` with
`{operation:"editSource",sourceID,revision,values,outputFile}`. `values` maps
opaque field IDs to raw JSON values; null removes just that override.
The function rechecks the source revision, uses its upstream/mature reader
and writer, preserves unrelated fields/comments/secrets, and writes only to
the supplied existing staging file without CREATE or following symlinks.
It does not write the original source. Cancellation cannot recreate staging.

The reply is exactly
`{format:"litheSettingsSourceEdit",version:0,sourceID,revision,changed}`.
`plugins.settings.sourceReceipt` binds it to the confirmed source. The native
adapter checks the staged bytes' SHA-256 and uses conditional atomic
publication preserving permissions and native metadata. A no-op never creates
a source. Multiple source changes are all prepared and verified before the
first publication; failures retain drafts and report any partial publication.
Publication must still own the workspace, enabled package version and editor
read baseline. After saving, invalidate affected tool facts and invoke the
read function again; report success only after each published digest appears
in the new snapshot. Missing sources and cancel are normal outcomes; all
other failures use the existing action/SDK logging path. Staging is private,
bounded, never reusable across worktrees, and removed on every terminal path.

Invalid forms, edits or receipts return `plugin.settings.invalidSourceEditor`;
unknown or revoked actions retain their existing errors. These editors are
local-workspace operations; remote workspaces are not supported in version 0.
Fixtures: [`settings-sources.json`](../../../../rust/fixtures/plugins/settings-sources.json)
(version 0) and [`settings-sources-modules.json`](../../../../rust/fixtures/plugins/settings-sources-modules.json)
(version 1: a `sidebar` of nested modules with sections, entry lists, attributes and a read-only module).

#### Translations

A package may translate its setting text with `l10n/<language>.json` files
([schema](plugin-l10n.schema.json)), where `<language>` is a language tag such
as `zh-Hans` or `ja`. `plugin.json` remains the text for every language without
a translation. Fixture: `fixtures/settings/l10n/zh-Hans.json`, with golden cases
in `fixtures/settings/localization-cases.json`.

```json
{
  "settings": {
    "dialyzer": { "title": "Dialyzer 静态分析" },
    "checks": { "title": "检查项", "options": { "format": "格式检查" } }
  },
  "sections": { "Server": "服务器" },
  "settingActions": { "rebuildPlt": { "title": "重建 PLT" } },
  "settingRegions": { "plt": { "keywords": ["PLT 缓存"] } }
}
```

| Member | Translates |
| --- | --- |
| `settings.<id>` | The setting's `title`, `description`, `placeholder`, and `unit`; `options.<value>` is the title of an `enum` or `multiSelect` option |
| `sections.<heading>` | A section heading, named exactly as `section` writes it |
| `settingActions.<id>` | The action's `title` and `description` |
| `settingRegions.<id>` | `keywords`: 1–32 search words added to the region's declared ones. The view's own text is not translated here: each view event carries the interface language. |
| `runConfigurationTypes.<buildSystemID>.<typeID>` | A [run configuration type](#run-configuration-types)'s `displayName` and `description`, and `fields.<id>` with a field's `title`, `description`, `placeholder`, and `options.<value>`; refused as `plugin.build.invalidLocalization` |
| `beforeLaunchTasks.<buildSystemID>.<taskID>` | A [before-launch task](#before-launch-tasks)'s text, shaped like `runConfigurationTypes`; refused as `plugin.build.invalidLocalization` |
| `buildSystems.<buildSystemID>` | A [build system](#build-systems)'s `displayName`, `run.<runID>.name` (only when the manifest declares `name`; provider and entrypoint run names must not contain `${`), and `tasks.<taskID>.displayName`; option text stays under `buildOptions` and run editor labels stay under `buildRunEditors`. Core applies it in `build.localizeOptions` and `plugins.installed.contributions`; refused as `plugin.build.invalidLocalization` |
| `buildOptions.<buildSystemID>.<optionID>` | A [build option](#build-systems)'s `displayName` and `description`, and `choices.<value>` with a declared choice's `title`; Core applies it to the manifest before detection (`build.localizeOptions`) and in `plugins.installed.contributions`, so the option dialogs, toolbar toggles and tree nodes show it; refused as `plugin.build.invalidLocalization` |
| `projectGenerators.<id>` | The generator's `displayName` and `description`, `fields.<id>` with `title`, `description` and a text `placeholder`, and `fields.<id>.options.<value>` with `title`, `description` and an existing `group` heading. Only declared choices can be translated. |
| `agents.<agentID>` | An [agent](#agents)'s `displayName` (1–64 characters, no surrounding whitespace or control characters); Core applies it in `plugins.installed.contributions` (`agentPlugins[].agentDisplayNames` and `summaries[].capabilities[]`); refused as `plugin.ui.invalidLocalization` |
| `ui.toolWindows.<id>`, `ui.windows.<id>`, `ui.commands.<id>`, `ui.commitActions.<id>`, `ui.customEditors.<id>`, `ui.fileMenus.<itemID>`, `ui.newItems.<id>`, `ui.newItems.<id>.<variantID>` | Each entry's `title` (1–256 UTF-8 bytes, non-blank, without control characters); Core applies it in `plugins.installed.contributions` so tool windows, application windows, commands, commit actions, custom editors, file menus and capability summaries show translated titles; refused as `plugin.ui.invalidLocalization` |

Every member is optional, and text a file leaves out stays as `plugin.json`
writes it. IDs, option values and their order, stored values, and the grouping
and order of sections are the same in every language. For the interface
language `zh-Hans-CN` the host reads `l10n/zh-Hans-CN.json`, `l10n/zh-Hans.json`,
and `l10n/zh.json`, and shows the first one Core accepts, so one `zh-Hans` file
serves every region.

For runtime sessions, the host also forwards its current UI language tag in standard
LSP `initialize.locale` when starting a language server, plugin backend, or
provider process (and omits `"locale"` when no UI locale is configured). Switching
the UI language applies to newly started sessions without restarting already
running ones. Managed-runtime `resolve` continues receiving `params.language` from
the same startup snapshot.

Core refuses a whole file, never part of it, with
`plugin.settings.invalidLocalization` when:

- it is not a JSON object, is larger than 1 MiB, repeats a key, or holds `null`;
- an entry under `settings`, `sections`, `settingActions`, or `settingRegions`
  has a field this format does not define;
- it names a setting, option value, heading, action, or region the manifest
  does not declare, gives `options` to a setting without options, or translates a field
  the manifest leaves out;
- a title, placeholder, unit, or heading is empty or longer than 120
  characters, or a description is empty or longer than 480;
- a region's `keywords` break the rules of
  [declared keywords](#settings-regions).

The host then tries the next candidate and finally shows the manifest text, so
a broken translation never hides a setting; it logs the refusal for the
plugin's author. Core ignores top-level members it does not know, so a later
host can read translations of more plugin text from the same files.
Translations need no capability or `requires` entry: a host that does not read
them shows the `plugin.json` text.

### Execution providers

`run` and `test` each name an `executable`: exactly one of a bare `command`
resolved on the host's tool path, or a host-owned project `toolchain` ID such
as `project-go`. The working directory is always the workspace root.

`test` also declares:

| Field | Meaning |
| --- | --- |
| `frameworkID` | Stable framework label such as `phpunit` or `go`. |
| `workspaceLabel` | Label of the "all tests" item and plan. |
| `projectMarkers` | File names, any one of which makes the workspace a test project. |
| `testFilePatterns` | Case-insensitive file-name patterns using only `*`. |
| `workspaceArguments`, `fileArguments`, `testCaseArguments` | Argument templates per scope. |

Argument templates are argv elements, never shell text. Each element is a
string or `{"value": …, "when": "fileSelected" | "noFileSelected"}`;
conditional elements are only allowed in `testCaseArguments`, where a file is
optional.

| Variable | Available in | Value |
| --- | --- | --- |
| `${file}` | run, file, test case | Workspace-relative file. A name starting with `-` becomes `./<name>`. |
| `${fileDirectory}` | run, file, test case | `./<directory>` of the file, or `.` at the workspace root. |
| `${testName}` | test case | Test identifier with surrounding whitespace removed. |
| `${testName:regex}` | test case | The identifier with regular-expression metacharacters escaped. |
| `${userArguments}` | run | The user's program arguments; must be a whole element and may expand to zero elements. |

In `testCaseArguments`, an element that uses `${file}` or `${fileDirectory}`
must be guarded with `"when": "fileSelected"`, and some element must use the
test name.

Discovery returns `{id: "<language>:workspace", kind: "workspace"}` followed by
`{id: "<language>:file:<path>", kind: "file", relativeFilePath}` for matching
files sorted by path, or an empty list when no project marker is present.

## Versioning

Version series start at `0`; several capabilities already support `1` or `2`.
Use the [capability and protocol tables](../../reference/capabilities-and-versions.md)
and the target host's actual declarations for existing support. A plugin states
what it needs and a host states what it runs, each per capability.

1. **Capabilities start at `0`.** A manifest lists the capabilities it uses in
   `requires`, each at the lowest existing version that covers its actual use.
   A capability version names one manifest section and, when the capability owns
   one, the runtime protocol that goes with it.
2. **A runtime protocol has no version of its own.** Its version is the owning
   capability's, and a host offers exactly that version
   (`{"versions": [<that version>]}`; the process answers `{"version": <that
   version>}`). The protocol versions today are `litheBuild` from
   `buildProviders`, `litheFunctions` from `backend`, `litheVcs` from
   `vcsProviders`, the toolchain provider protocol from `toolchainProviders`,
   `litheKeymapImport` from `keymapImportProviders`, and `litheLogging` from
   `pluginAPIVersion`. `litheBuild` and `litheToolchains` support `0` and `1`;
   all the others are `0`.
3. **A host declares a capability version when it can serve every form of
   it.** See [Host capabilities](#host-capabilities).
4. **Reuse and compatible extension come first.** API-01–45 classify domains,
   not a closed method list. Add general methods, notifications, optional fields,
   or declarations within the appropriate domain when existing interfaces are
   insufficient. An additive optional field preserves its omission behavior
   and needs no new version; strict unknown-field validation still applies.
5. **Specific requirements must not raise any system API version.** This covers
   plugin-, language-server-, and build-tool-specific needs, including base API,
   schema, individual capability, process protocol, and public document-format
   versions. Renaming a capability, protocol, or contract directory does not
   bypass the restriction. Keep tool-specific knowledge in plugins or upstream
   tools, with general typed declarations for data the host must understand.
6. **Only a public, non-specific interface change may propose a new version,
   and only when compatible extension cannot safely express it.** The PR must
   explain the public use, why optional fields or discovery are insufficient,
   why old behavior cannot remain, affected consumers, and migration. Only the
   owner of that change may gain a version; unrelated versions stay unchanged.
   Security requirements or an old host rejecting unknown fields do not alone
   justify a new version. Existing `1`, `2`, and later versions remain valid.
   The [API PR guide (Chinese)](../../guides/plugin-api-pr-guide.zh-CN.md)
   describes compatibility, release order, diagnostics, error-code checks, and
   support in all four official SDKs; new examples may follow later.

`pluginAPIVersion` versions only the base fields: `schemaVersion`, `id`,
`displayName`, `version`, `vendor`, `permissions`, `activationEvents`,
`requires`, and `requiresTools`. It is always `0`; any other value is refused
with `plugin.api.unsupported` and `field: "pluginAPIVersion"`.

The other versioned documents start at `0` too:

| Document | Version field | Value |
| --- | --- | --- |
| Plugin manifest ([schema](plugin-manifest.schema.json)); it names the file format, and any other value is `plugin.schema.unsupported` | `schemaVersion` | `0` |
| Marketplace index ([schema](plugin-index.schema.json)) | `schemaVersion` | `0` |
| Canonical build documents (`litheBuildModel`, `litheDependencies`, `litheTestResults`, `litheTestDiscovery`, `litheRunEntrypoints`, `litheBuildConfiguration`, `litheConfigurationEdit`) and the `modelInputs` snapshot | `version` | `0` |
| `plugins.editorActions.decode` request | `version` | `0` (required; Core accepts only `0`, otherwise `Unsupported editor action validation version.`) |
| Plugin web bridge | `window.lithe.version` (`bridgeVersion`) | `0` |
| `backend` member of a launch plan | `version` | the manifest's `requires.backend` |

The `version` of an exported or called plugin function (1 to 1000) is not a
contract version: the plugin that exports the function owns it.

### Capabilities

```json
"pluginAPIVersion": 0,
"requires": { "buildProviders": 0, "buildSystems": 0, "languageServers": 0, "languages": 0 }
```

- `requires` is required and lists at least one capability. IDs are
  lowerCamelCase identifiers of at most 64 characters; versions are
  non-negative integers.
- Core reads `requires` before it decodes any section. A capability this
  contract does not define, or a version absent from its support table, is
  `plugin.api.unsupported` with `field: "requires.<capability>"`, even when the
  manifest also holds a section Core does not know, so the user learns which
  capability needs a newer Lithe instead of seeing an unknown field.
  [Process start](#process-start) and
  [Executable resolution](#executable-resolution) belong to the base contract
  and are not capabilities: `requires.serverProcess` is refused like any
  unknown capability.
- `requires` lists exactly the capabilities the manifest uses. Leaving out a
  used one, or listing an unused one, is `plugin.manifest.invalid`. Any
  `buildSystems[].provider` requires `buildProviders`, whether it starts its
  own process or shares a language server. A template-only build plugin must
  omit `buildProviders`. Every VCS provider starts its own process and speaks
  `litheVcs`, so `vcsProviders` is its capability; `backend` is the capability
  of the plugin backend.
- The base fields change only with a new `pluginAPIVersion`.

Every capability has exactly one manifest section, and each runtime protocol
belongs to one capability:

| Capability | Manifest section | Runtime protocol | A host that declares it |
| --- | --- | --- | --- |
| `languages` | [`languages[]`](#languages), with TextMate [`grammar` and `configuration`](#grammars-and-editor-configuration) | — | Reads grammars and editor configuration from the package and applies them in the editor without starting a process. |
| `packageTrust` | `vendor.bundledSignatureRequirement`: origin-scoped trust for a host-sealed bundled copy of a publisher-signed plugin | — | Applies that trust rule to the bundled copy; see [Trust](#trust). |
| `languageServers` | [`languageServers[]`](#language-servers) apart from their launch fields, including [`workspaceConfiguration`](#workspace-configuration) and the [session fields](#plugin-owned-sessions) | — | Starts the server as [Process start](#process-start) says, delivers its workspace configuration, and serves its plugin-owned sessions. |
| `executionProviders` | [`executionProviders[]`](#execution-providers) | — | Runs and discovers tests through the declared commands. |
| `settings` | [`settings[]` and `settingActions[]`](#plugin-settings) with [placement, scope, effect and page buttons](#placement-scope-effect-and-page-buttons) | — | Shows the declared settings pages and applies their effects. |
| `nativeUI` | [Native library views](#native-library-views) in tool windows, settings regions or terminal providers, in addition to `ui` | — | Checks package files, enforces per-load consent and supports the native ABI. |
| `ui` | [`ui`](#host-owned-workbench-ui): text, [web](#web-content) and [plugin view](#plugin-views) tool windows, views in [settings regions](#settings-regions), commands, and [backend-only commands](#backend-only-commands) | — | Renders non-native-library windows and commands, serves the web bridge, and draws plugin views through `plugins.ui.applyResult`. |
| `buildSystems` | [`buildSystems[]`](#build-systems) without `provider`: detection, options, project model, tasks, run entries, tests, diagnostics, dependencies, sync, and [declarative preparation](#declarative-project-preparation) | — | Detects projects, loads the model, and runs the declared commands. |
| `buildProviders` | `buildSystems[].provider`, including own-process and shared language-server providers | `litheBuild` | Starts the provider and speaks `litheBuild` with workspace-owned sessions. |
| `runConfigurationTypes` | [`buildSystems[].runConfigurationTypes`](#run-configuration-types) | — | Lists the types in the Run/Debug Configurations dialog, draws their editors, and runs their saved configurations through `build.runConfigurationPlan`. |
| `beforeLaunchTasks` | [`buildSystems[].beforeLaunchTasks`](#before-launch-tasks) | — | Offers the tasks in the Add New Task menu of a configuration's Before Launch list, draws their forms, and runs their steps through `build.beforeLaunchTaskPlan`. |
| `buildModelInputs` | `buildSystems[].modelSharing` and `modelInputs`: [optional read-only model inputs](#optional-read-only-model-inputs) | — | Supplies the model snapshot between enabled workspace plugins. |
| `vcsProviders` | [`vcsProviders[]`](#vcs-providers) | `litheVcs` | Starts the provider and speaks `litheVcs`. |
| `debugAdapters` | [`debugAdapters[]`](#debug-adapters) | — | Starts the adapter and applies its [declared features and defaults](#adapter-features-and-defaults). |
| `outputLinkMatchers` | [`outputLinkMatchers[]`](#output-link-matchers) | — | Turns Run and Test console text into links through the declared patterns. |
| `projectGenerators` | [`projectGenerators[]`](#project-generators), including [`tool` fields](#tool-fields) | — | Lists the entries in the New Project window and generates the project. |
| `commandInstallers` | [`commandInstallers[]`](#command-installers) | — | Reports missing commands of `systemCommand` launches, agents' tools, required tool definitions and packaged build providers, and installs them after the user confirms the command line, the network use and the target. |
| `managedRuntimes` | [`managedRuntimes`](#managed-runtimes) | Existing backend functions | Qualifies external and cached dependencies before committing an approved install/update, downloads only missing pinned artifacts, and repairs missing state before a server starts. |
| `backend` | [`backend`](#plugin-backend): the plugin's own long-lived process | `litheFunctions` | Starts the backend with or without a page, serves the host services its permissions grant, and speaks `litheFunctions`. |
| `toolDefinitions` | `toolDefinitions[]`: [tool identities, layouts, discovery and four-layer candidates](toolchains/README.md) | — | Resolves the definitions through the four layers. |
| `toolchainProviders` | `toolchainProviders[]`: [provider declarations and permission-bound answer validation](toolchains/README.md) | toolchain provider protocol (`litheToolchains`) | Starts the provider and validates its answers. |
| `pluginExtensions` | [`pluginExtensions`](#extension-points): offered extension points and the points of other plugins a plugin extends | — (the [channel](#plugin-channels) methods are part of `litheFunctions`) | Runs a plugin only while an enabled plugin offers every point it extends, and otherwise names the plugin it depends on. |
| `pluginFunctions` | [`pluginFunctions`](#cross-plugin-calls): exported functions and declared calls between plugins | — (the relay methods are part of `litheFunctions`) | Relays calls between plugins. |
| `keymapImportProviders` | `keymapImportProviders[]`: [independent shortcut import providers](#shortcut-import-providers-core-foundation) | `litheKeymapImport` | Starts the provider and imports the shortcuts it reads. |
| `agents` | [`agents[]`](#agents): agent command-line tools, their forms and session sources | Existing backend functions and the [`agents` host service](#native-sessions) | Runs the agents' tools in Core after the user starts a session, relays native sessions through the backend, and reads session records after the user consents. |

### Host capabilities

Validating a capability is not running it. Core validates every capability it
defines on every platform, but each host implements only some of them, so a
host states what it runs as `hostCapabilities: { "<capability>": [versions] }`
in `plugins.declarative.validate`, `plugins.marketplace.validateIndex`, and
`plugins.marketplace.installReview`:

- A host declares a capability version when it accepts every manifest form of
  that version and speaks its runtime protocol. Features a provider offers on
  top of that (tests, run preparation, commands) may go unpresented, and a
  plugin must not depend on them being called. Host services a plugin needs
  are not declared here: it discovers them at runtime with `getCapabilities`
  and its permissions.
- `validate` and `installReview` refuse a manifest whose `requires` names a
  version missing from `hostCapabilities` with `plugin.api.unsupported` and
  `field: "requires.<capability>"`. Without `hostCapabilities` they check only
  what Core supports.
- `validateIndex` offers a version only when the host and this Core build both
  support every entry of its `requires`; without `hostCapabilities` it offers
  none. A plugin that uses no build systems is therefore offered on a host
  that cannot run them.

Core validates the versions it supports without a host table, but admission
must use the actual host table; Core's protocol support alone does not enable a
capability on a host.

### Publishing

- A released capability version never changes meaning, and hosts keep
  supporting it.
- A plugin declares exactly the capabilities it uses, each at the lowest
  version that covers what it uses. Raising one without using what it adds only
  cuts off older hosts.
- A new capability version is added only for a change a host must not ignore.
  Plugins that do not use the change keep their version and stay installable
  wherever they were.
- Moving a plugin to a new capability version requires a new plugin version,
  and its index entry keeps the last version with the previous requirements so
  older hosts still have a version to install. Published packages are signed
  and are never rewritten.
- A host release that supports a capability version ships before any plugin
  version that declares it.
- The manifest holds only what a host must know before it starts a process:
  what to start, with which permissions, for which files and projects. What a
  running process can answer is negotiated over its own protocol (see
  [Build providers](#build-providers)), never declared in the manifest.

## Process start

The host starts every process a plugin declares: a language server, a build
provider with its own process, a VCS provider, a debug adapter and the plugin
backend. They share one set of launch fields, one launch-template language and
one launch plan. All of it belongs to the base contract (`pluginAPIVersion` 0):
no capability is declared to use it.

| `launch.kind` | Starts |
| --- | --- |
| `packaged` | An executable inside the package: `{path}`. |
| `systemCommand` | A bare command name the host resolves with its tool discovery: `{commands}`. |
| `runtime` | A package file run by a tool-definition's executable, shipped or discovered; see [Runtime launch](#runtime-launch). |
| `backend` | A language server whose command line the plugin backend answers at each start; see [Backend-resolved launch](#backend-resolved-launch). |

`arguments`, `validationArguments`, `runtimeDependencies`, and
`initializationOptions` mean what the [language server fields](#language-servers)
say. A tool is always named by [tool-definition ID](#tool-references): the host
has no list of runtimes it knows by name.

### Runtime launch

`{"kind": "runtime", "tool", "packagedRuntime"?, "minimumVersion"?,
"runtimeArguments"?, "entry"}` starts a file inside the package with a
runtime, so the package needs no launcher script. The runtime is either
shipped by the plugin (`packagedRuntime`) or discovered by the host.

| Field | Meaning |
| --- | --- |
| `tool` | A tool-definition ID that `requiresTools` lists; the definition decides how the entry is passed (see [Tool references](#tool-references)). |
| `packagedRuntime` | Package-relative path of the runtime executable the plugin ships, for example `runtime/${arch}/bin/node`; `${arch}` is the only variable it may use. The host starts exactly this file: it never looks the tool up on the machine, and no user override or other plugin can replace it. A plugin that needs a specific runtime owns it this way, so the host carries no knowledge of where that runtime lives. It excludes `minimumVersion`. |
| `minimumVersion` | Lowest acceptable version of a runtime the host discovers: one to three dot-separated numbers such as `21` or `18.17`. Only the components it names are compared, so `21` accepts every 21.x. A runtime whose version cannot be read does not qualify. |
| `runtimeArguments` | Launch templates placed before the entry, such as runtime options. |
| `entry` | Package-relative entry file. |

The launch tool is already a requirement and must not be repeated in
`runtimeDependencies`. A runtime launch declares no `validationArguments`: the
tool definition checks the version of the executable it resolves, and a
candidate that does not satisfy `minimumVersion` is not used, the same as a
candidate that fails a validation probe.

### Tool references

A launch names every runtime by [tool-definition ID](toolchains/README.md), so a
host never learns a tool from a name. The manifest lists every tool it starts a
process with in the top-level `requiresTools`, and the definitions come from
`toolDefinitions` of the plugin itself or of another enabled plugin.

| Field | Meaning |
| --- | --- |
| `requiresTools` | At most 32 tool-definition IDs, each short (`interpreter`) or plugin-qualified (`org.example.tools:interpreter`), without duplicates; stored sorted. |
| `launch.tool` of a `runtime` launch, `runtimeDependencies[].tool`, `runSelectedRuntime.tool` of a debug adapter | A tool-definition ID that `requiresTools` lists. An ID it does not list is `plugin.runtime.undeclared` with the `field` that names it. |
| `process.executable.tool` of a `lithe/host/run/start` request | A tool-definition ID that `requiresTools` lists. An ID it does not list is refused with `plugin.run.invalidStart` and `field: "process.executable.tool"`. |

The definition, not the host, decides how its executable starts an entry: its
`launch` template says where `runtimeArguments`, the entry and `arguments` go
(`["${executable}", "${runtimeArguments}", "${entry}", "${arguments}"]` runs
`<tool> <runtimeArguments> <entry> <arguments>`, a template without `${entry}`
runs no entry). The launch plan of a process therefore returns the parts, not a
command line:

| Field | Meaning |
| --- | --- |
| `launch` | `{kind: "tool", tool, entry, runtimeArguments, minimumVersion?, packagedRuntime?}`. `entry` is the absolute path of the package file, `runtimeArguments` are expanded, and `packagedRuntime` is the expanded path of a runtime the plugin ships (the host then uses that file as the tool's executable and never looks the tool up). |
| `arguments` | Only the plugin's own arguments; the host places them where the definition's `${arguments}` is. |
| `runtimeRequirements` | `{kind: "tool", tool, minimumVersion?}` for every tool the host must resolve. |

The host resolves each tool through the four layers of
[toolchains/README.md](toolchains/README.md), checks `minimumVersion` with
`toolchains.checkVersion`, which checks the version of the executable the
definition resolves, and expands the start with `toolchains.instantiateLaunch`.
A tool that resolves to no executable is `plugin.host.toolUnresolved`
(`details.reason` says why). See `fixtures/run/tool-reference-launch.plugin.json`.

### Resolving a tool

A [plugin backend](#plugin-backend) may start a required tool itself, for
example a command-line program it talks to over standard input and output for as
long as the user works with it. `lithe/host/tools/resolve` answers which
installation to start:

```json
{ "tool": "interpreter", "context": { "contextID": "w-3f2a9c", "generation": 2 } }
```

```json
{
  "executable": "/opt/interpreter/bin/interpreter",
  "home": "/opt/interpreter",
  "version": "3.2.1",
  "environment": { "PATH": "/opt/interpreter/bin:/usr/bin:/bin" }
}
```

- The backend of a plugin whose manifest lists `requiresTools` has the host
  service `tools`, without a permission. The host answers for the tools that
  list names; any other tool is `plugin.host.permissionDenied`.
- The host resolves the tool through the same four layers as a launch, with the
  user's choice for the workspace of `context`. Without `context` only the
  choices for this machine count. A command that one of the plugin's own
  [command installers](#command-installers) installed is found too.
- `executable` is an absolute path. `home` and `version` are absent when the
  installation has none or the host does not know them. `environment` holds the
  variables the tool needs on top of the backend's own environment; it may
  replace `PATH`, and it is `{}` when the tool needs nothing.
- A tool that is not installed, or whose chosen installation cannot be used, is
  `plugin.host.toolUnresolved`. A `remote` context is
  `plugin.host.authorityUnsupported`: the tools of this machine are not those of
  the remote host.
- The answer holds for one start. The user can choose, install, or remove an
  installation at any time, so the backend asks again before each start.
- A program the backend starts in a workspace, and that can run the project's
  code, needs a trusted workspace: the backend checks `trusted` of the
  [context](#workspace-contexts-and-capability-discovery) first.

### Launch templates

`arguments`, `validationArguments`, `runtimeArguments`, and the string values
of `initializationOptions` may use these variables. A package therefore never
contains a machine path, and the host decides where state lives.

| Variable | Value |
| --- | --- |
| `${pluginDir}` | Root of the installed, read-only package. It must be used at most once per value and be followed by a `/`-rooted path inside the package; that path may vary only by `${arch}`. |
| `${stateDir}` | Writable directory the host keeps for this plugin's server and removes when the plugin is uninstalled. Not available in `validationArguments`. |
| `${workspaceStateDir}` | Writable directory for the server's state of the current workspace. Not available in `validationArguments`, nor in a [plugin backend](#plugin-backend), which belongs to no workspace. |
| `${logDir}` | Absolute current-session `plugins/<id>/files/` directory, explicitly supplied by the host as `logDirectory`. Available for language servers and plugin backends, never in `validationArguments`. The host creates it in writable log storage, outside the installed package; Core does not derive it from package resources. |
| `${arch}` | Host CPU architecture: `arm64` or `x86_64`. |
| `${setting:<id>}` | Current value of a declared [plugin setting](#plugin-settings). Not available in `validationArguments`, and never inside a package path. |

`plugins.declarative.languageServerLaunchPlan` expands a server's launch. The
host selects the process with exactly one of `languageID` (a language server),
`buildSystemID` (a build provider), `vcsProviderID` (a VCS provider), and
`backend: true` (the [plugin backend](#plugin-backend)), passes `{pluginDirectory,
stateDirectory, workspaceStateDirectory?, logDirectory?, temporaryDirectory?, architecture,
settings?, projectCodeAllowed?}`, and receives. `workspaceStateDirectory` may be omitted only when the selected
process does not use `${workspaceStateDir}`; otherwise the request is
`plugin.launch.invalidRequest`. The same error applies when a template uses `${logDir}` but `logDirectory` is absent, empty, or not absolute.
`projectCodeAllowed` is the workspace's trust as Core reports it; absent means
untrusted, and a process that would run project code is then
`plugin.launch.untrustedWorkspace` (see [Workspace trust](#workspace-trust)).

| Field | Meaning |
| --- | --- |
| `owner` | `{pluginID, version}` of the installed package Core validated for this plan. The host starts the server for that exact installation and uses this identity, not one it read elsewhere, when it later relays requests or reports the session. |
| `launch` | `{kind: "packaged", path}`, `{kind: "systemCommand", commands}`, or `{kind: "tool", tool, entry, runtimeArguments, packagedRuntime?, minimumVersion?}`: what the host resolves to an executable. A `runtime` launch returns the tool shape of [Tool references](#tool-references). A [backend-resolved launch](#backend-resolved-launch) returns `{kind: "backend", function, timeoutMilliseconds}` here, and `{kind: "tool", tool}` appears in the plan `plugins.languageServers.decodeLaunch` returns. |
| `arguments` | Argument list after the executable. A tool-shaped launch returns only the plugin's own arguments. |
| `validationArguments` | Expanded probe arguments. |
| `runtimeRequirements` | `{kind: "tool", tool, minimumVersion?}` for every tool the host must resolve through [toolchains](toolchains/README.md), a launch tool included, sorted by tool. A packaged runtime is not listed. Only the launch tool can carry a minimum version. |
| `initializationOptions` | Expanded options; absent when the server declares none. |
| `requiredDirectories` | `state`, `workspaceState`, `log`, and/or `temporary`: the directories the host must create before starting the server. |
| `requiredPackagePaths` | Sorted package-relative paths the launch points at. The host verifies each is inside the package and not a symbolic link before starting the server. |
| `settings` | Effective value of every declared setting that produced this plan; absent when the plugin declares none. |
| `resolveParams` | Present only for a backend-resolved launch: the params of the launch function, without the `context`, optional `tools`, and optional read-only `runtimes` map the host adds. |
| `environment`, `writablePaths` | Present only in the plan `decodeLaunch` returns: the variables of the process, and the paths it writes. |
| `sessionPolicy` | Present for a language server that declares session fields: the [session policy](#plugin-owned-sessions) the host passes to `lsp.startServer` unchanged. |
| `buildProvider` | Present only for a `buildSystemID` selection: `{buildSystemID, executesProjectCode, mayUseNetwork, languageServer?}`. `languageServer` names the language whose server is the provider; the rest of the plan is then that server's plan, and the host reuses its running session instead of starting a second process. |
| `vcsProvider` | Present only for a `vcsProviderID` selection: the [provider descriptor](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/rust/contracts/vcs-provider-v1.md#provider-descriptor) the host keeps for the session. |
| `backend` | Present only for a `backend` selection: `{hostServices, version}`, the sorted [host services](#host-services) the plugin's permissions grant, plus `version`, the manifest's `requires.backend` (`0`). The list holds service names (`workspace`, `credentials`) and the full names of methods a permission grants one by one, such as `lithe/host/workspace/getHostPaths`. The host passes it to `lsp.startServer.hostServices` without the method names it registered no handler for; a backend calling one of those gets `plugin.host.permissionDenied`. |

A language without a server, an undeclared build system, a build system
without a provider, an undeclared VCS provider, and a plugin without a
backend are `plugin.launch.unavailable`. Core never creates or
reads any of these paths.

In a workspace the user has not trusted, a language server, a build provider
with a process of its own, and a VCS provider are
`plugin.launch.untrustedWorkspace` unless the declaration says the process runs
no project code; [Workspace trust](#workspace-trust) lists which. The plugin
backend and a debug adapter with a process of its own are not refused: they
run plugin code, and the requests that would run the project are refused on
their own.

### Backend-resolved launch

A server whose command line depends on what the plugin finds when it starts
(a version it resolves, a tool it bootstraps, options it derives from the
project) lets the plugin backend answer the command line each time instead of
declaring one:

```json
"launch": {"kind": "backend", "function": "launch.resolve", "timeoutMilliseconds": 30000}
```

- Only a language server can use it. The plugin declares a `backend`.
  `function` is a plugin function ID. `timeoutMilliseconds` is 1000 to 120000
  and defaults to 30000.
- The server declares none of `arguments`, `validationArguments`,
  `runtimeDependencies`, `initializationOptions`, or `hostIntegration`: the
  answer carries the first four, and a host integration is host code, which
  this launch exists to avoid. `workspaceConfiguration` stays declarative
  unless the answer carries its own.
- `plugins.declarative.languageServerLaunchPlan` for such a server returns the
  first step, not a command line: `launch: {kind: "backend", function,
  timeoutMilliseconds}`, `resolveParams`, `requiredDirectories` (always
  `state`, `workspaceState`, `log`, and `temporary`), `settings`, and
  `sessionPolicy`. Its request adds `temporaryDirectory`, an absolute scratch
  directory of this start; the launch needs all four directories, so a request
  without one is `plugin.launch.invalidRequest`.
- The host creates the directories, starts the plugin backend if it is not
  running, and calls `function` through `lithe/function/invoke` with
  `resolveParams` and the workspace `context`. A host may also send `tools`,
  `{<toolID>: {executable, home, version}}`, the resolution of each tool the
  manifest lists in `requiresTools` that it could find; Core does not
  validate it. The host resolves each required tool as an installation
  with the user's choice and discovery, and leaves out a tool that is
  missing, unusable, or inside the project; `home` and `version` are present
  when the installation has them. A function must not require `tools` or any
  entry in it: it answers `{kind: "tool"}` and lets the host resolve the
  tool, and treats a missing entry as "configure nothing". A backend uses
  `tools` to point its server at the same installation the host runs, for
  example as the default runtime of a language server whose Run goes through
  the tool. A failed or timed-out call, or an answer for a context whose
  generation has changed, ends this start without a process.
- The host passes `{manifest, languageID, request, result}` to
  `plugins.languageServers.decodeLaunch`, which returns `{status: "ok", plan}`
  or a rejection. The plan is an ordinary launch plan (`launch` is `packaged`
  or `tool`) whose `sessionPolicy` also carries the answer's `gates`; the host
  starts it like any other. A server that is not launched by the backend is
  `plugin.launch.notBackend`, so a host never runs an answer it did not ask
  for.
- When an `immediate` setting changes while the server runs and its answer
  carried `workspaceConfiguration`, the host calls `function` again with the
  running start's directories, the workspace `context` and the new
  `settings`, decodes the answer the same way, and sends only the plan's
  `workspaceConfiguration` with `lsp.updateWorkspaceConfiguration`. The rest
  of the answer waits for the next start. A function whose answer carries
  `workspaceConfiguration` is therefore called more than once per start; one
  that installs or downloads does so only when something is missing. When the
  answer has no `workspaceConfiguration`, the host sends the declaration's
  expansion and does not call the function again.

`resolveParams`:

| Field | Meaning |
| --- | --- |
| `serverID` | The server's `languageID`; also its ID in the `languageServer` host methods. |
| `platform` | `{os, arch}`: the host operating system and CPU architecture (`arm64` or `x86_64`). |
| `stateDirectory`, `workspaceStateDirectory`, `logDirectory`, `temporaryDirectory` | The writable directories of this start, absolute and outside the package and the application bundle. |
| `settings` | The effective value of every declared plugin setting. |

The answer is an object with these fields; an unknown field is refused.

| Field | Meaning |
| --- | --- |
| `executable` | `{kind: "packaged", path}` is a file inside the plugin package, read-only, listed in the plan's `requiredPackagePaths`. `{kind: "tool", tool}` names a tool definition of the plugin; the host resolves it like any tool launch. |
| `arguments` | At most 1024 strings of at most 32 KiB, without NUL. |
| `environment` | At most 256 variables; a name is non-empty without `=`, a value is at most 32 KiB. |
| `initializationOptions`, `workspaceConfiguration` | JSON objects of at most 1 MiB each. |
| `gates` | At most 8; see [Plugin-owned sessions](#plugin-owned-sessions). |
| `writablePaths` | At most 32 paths the server writes. Each lies inside one of the four directories; `.` and `..` components are refused. The plan carries them sorted, and the host creates their parent directories before the start. |

Rejections: `plugin.launch.invalidResult` for a malformed or oversized answer
or gate, `plugin.launch.outsidePackage` for a packaged path that leaves the
package, `plugin.launch.undeclaredTool` for a tool the plugin does not
define, `plugin.launch.unwritablePath` for a writable path outside the host
directories, `plugin.launch.invalidRequest` for a request without a usable
directory, `plugin.launch.unavailable` for a language without a server, and
`plugin.launch.notBackend`. See `fixtures/languages/language-server-backend-launch.plugin.json`
and `fixtures/languages/language-server-launch-resolution.json`.

Limits the Lithe desktop host applies today: a `{kind: "tool"}` answer is resolved
with the user's tool choice and discovery, and a program that lies inside the
project is refused, because opening a project must not run it; a server whose
launch the backend resolves does not start in a remote workspace; and the
scratch `temporaryDirectory` is removed when the server process ends.

## Executable resolution

Declare executable sources in `invocation.executables`, in preference order.
Array order is the recommended form; no custom path setting is required for a
plugin that only needs automatic discovery. The source kinds are
`projectFile`, `environment`, `command`, `runtime`, `setting` and `toolchain`.
Executable resolution belongs to the base contract: no capability is declared
to use it. `setting` and the ordering metadata are described below:

```json
"executables": [
  { "id": "selected", "kind": "setting", "settingID": "toolPath" },
  { "id": "wrapper", "kind": "projectFile", "path": "mvnw" },
  { "id": "system", "kind": "command", "command": "mvn" }
]
```

A `setting` references a declared **global file** setting with `effect: "reload"`
or `"nextRun"`. Core receives raw `request.settings`. An absent
value uses the declared default; an explicit empty string emits a setting candidate
with `path: null`, which skips. A nonempty value must satisfy the setting rules,
be absolute, and have no surrounding whitespace or controls. Invalid stored
values reject the invocation instead of invoking the normal settings display
resolver's fallback-to-default behavior. Project overrides never select tools.
The host checks file permissions and versions: a configured failure is terminal,
including a failure to probe, and must not fall back to subsequent candidates or
a Provider's own lookup. Paths with spaces remain single paths. The selected
setting's directory precedes PATH. Runtime candidates construct their environment
before version probing and reuse it for execution; a rejected candidate's
environment does not leak into the next choice. Provider hints and task/test
execution use this same plan/selection mechanism. If resolution fails before a
configured candidate is reached (for example, an earlier Runtime is missing),
any nonempty setting in the tool or Runtime candidate sets still forbids the
Provider's independent lookup. All-empty settings retain automatic-discovery
fallback. This check applies after failure, so an earlier successful candidate
is unaffected by a later unused setting.

Optional metadata applies within **one candidate set owned by one plugin**:

- `id` is a unique stable identifier; anonymous candidates cannot be anchors.
- `priority` is a signed 32-bit integer; higher wins, absent means 0. Ties retain
  original array order.
- `insertBefore` or `insertAfter` names an ID in this set. One candidate cannot
  combine either with `priority`, or declare both insertion fields. Constraints
  mean relative order, not immediate adjacency.
- Normalize the complete set into a directed graph before platform filtering.
  Repeatedly select a zero-indegree node by descending priority, then original
  index; emit it and remove its edges. Explicit edges take precedence over
  priority. Duplicate/invalid IDs, unknown anchors, cycles/self-edges and
  conflicting metadata are manifest errors. Filter platforms only after sorting,
  so anchors remain valid even if they do not apply to the current platform.

`lithe_plugin_model::executables` owns the reusable source types and deterministic order;
`ExecutableCandidateResolver` receives file-system, Setting (already validated by
Core), Environment, Runtime and command-discovery capabilities from the host.
Results distinguish `skip`, `resolved` and `terminalFailure`; plugins declare data
and cannot inject host native code. Each operation uses a value snapshot for its
settings/environment and ordered plan. Passive import does not resolve/probe
runtimes or execute project wrappers. A project candidate remains project code
and is only executed through the consumer's existing trust/user-action workflow.

Executable candidates are used by build systems and their custom runtime
dependencies. Own build providers adapt command/runtime launches through
`BuildToolResolver` and receive the selected build tool as `tool.executable`;
their process protocol is unchanged. Language servers, execution providers,
and other launch forms name a [tool definition](#tool-references) instead of
declaring a candidate list. Any launch form adapted to this resolver must
preserve the package-realpath/executable checks, the
[workspace trust](#workspace-trust) of the operation, auto-start restrictions,
runtime ownership and cancellation.

See [`build-tool-path.plugin.json`](fixtures/build-systems/build-tool-path.plugin.json).

A candidate may use
`{ "kind": "toolchain", "toolchainID": "org.example.compiler:compiler" }`.
Core accepts the same short/qualified ID grammar as tool definitions and adds the
normalized instance `root`. The host adapter resolves installed definitions
against fresh native evidence and directory pins. Unavailable selections are terminal,
including when a prerequisite runtime fails first; they cannot silently fall
back to Provider discovery.
A runtime dependency that declares no `executables` is already this candidate
for the definition with its own ID, and that definition checks
`minimumVersion`. Core knows no runtime by name: `node` and `go` are tool
definitions like any other. A tool that needs another tool as a
prerequisite names that tool's definition; Core adds no registry entry for any
particular tool.
Passive import performs no version or runtime probes; a definition that requires
verification is not reported as an already verified import executable.
A toolchain that resolves to a project file remains project code,
including through a symlink, and native configuration requires explicit Read
before running it. See [`build-toolchains.plugin.json`](fixtures/build-systems/build-toolchains.plugin.json).

## Command installers

A [`systemCommand` launch](#process-start) names a bare command that the host
finds with its tool discovery. When the machine lacks it, `commandInstallers[]`
tells the host how to install it, so the user installs it from plugin
management instead of a terminal. An installer either runs a tool the plugin
already requires (a **tool installer**), or, with `commandInstallers: 1`,
downloads a pinned archive (a **download installer**). The section requires
`commandInstallers: 0`, or `1` when any installer declares `download` or sets `buildProvider: true`, and the
`commands.install` permission.

```json
"requiresTools": ["go"],
"commandInstallers": [
  {
    "id": "dlv",
    "commands": ["dlv"],
    "tool": "go",
    "minimumVersion": "1.22",
    "arguments": ["install", "github.com/go-delve/delve/cmd/dlv@latest"],
    "mayUseNetwork": true,
    "targets": {
      "managed": { "environment": { "GOBIN": "${installDirectory}" } },
      "toolDefault": {
        "directory": [
          { "arguments": ["env", "GOBIN"] },
          { "arguments": ["env", "GOPATH"], "pathList": true, "append": "bin" }
        ]
      }
    }
  }
]
```

| Field | Meaning |
| --- | --- |
| `id` | Lowercase letters, digits and `-`, at most 64 characters; unique within the plugin. |
| `commands` | 1 to 8 bare command names the installation provides. Each one is named by a `systemCommand` launch of this manifest (a language server, build provider, VCS provider, debug adapter or the backend), by the tool definition of one of its [agents](#agents), by one of its own `toolDefinitions[]` listed in `requiresTools` (reported with consumer kind `"tool"` when not already covered by `agents[]`), or consumed through `buildProvider: true`. Each command belongs to one installer. |
| `buildProvider` | Optional boolean, default `false`. With `true`, requires `commandInstallers: 1` and at least one `buildSystems[].provider.launch.kind: "packaged"` in this manifest. Every such provider requires all commands of this installer. |
| `tool` | Tool installer: the tool-definition ID, listed in `requiresTools`, whose executable runs the installation and the directory probes. |
| `minimumVersion` | Tool installer, optional: lowest version of `tool`, one to three dotted numbers. |
| `arguments` | Tool installer: arguments after the tool's executable, used by a target that does not replace them. Literal: no template variables. |
| `download` | Download installer: the pinned archives, see [Download installers](#download-installers). Excludes `tool`, `minimumVersion` and `arguments`. |
| `mayUseNetwork` | Required: whether the installation may download. The host shows it before the user confirms. Always `true` for a download installer. |
| `timeoutSeconds` | How long the host lets the installation run, 1 to 3600; 600 when absent. A download installation counts the download and the extraction. |
| `targets` | Where the commands may land: `managed`, `toolDefault`, or both. At least one. A download installer has only `managed`. |

The user chooses the target when installing:

- **`managed`** installs into a directory the host owns for the plugin, in its
  application data and never in the app bundle, the installation directory or
  the plugin package; the host removes it with the plugin. For a tool
  installer, `arguments` (optional, replaces the installer's) and
  `environment` (variables set over the tool's environment) may use
  `${installDirectory}`, the only template variable of this section, and
  together must use it at least once. `commandDirectory` is a package-style
  relative path, below the install directory, of the directory the commands
  land in; the install directory itself when absent.
- **`toolDefault`** installs wherever the tool installs when it is told
  nothing. `arguments` and `environment` are literal. `directory` lists up to
  4 probes, tried in order: runs of the same tool with non-empty literal
  `arguments` whose standard output names the directory the commands land in.
  With `pathList: true` the first non-empty entry of a list in the host's path
  separator counts; `append` is a package-style relative path added to the
  printed directory. Without probes the host can say only that the tool
  decides.

At most 16 installers, 64 arguments per list, 16 environment variables per
target, and 4096 bytes per argument or value. An environment name is uppercase
letters, digits and `_`, not starting with a digit.

An entry in `invocation.executables` alone does not qualify as a consumer. An
agent is served when this manifest defines its `tool`; the installer then
installs the `commands` of that tool definition.

Agent CLIs are an addition within `commandInstallers: 0`. A Core that predates
it refuses an installer whose commands only an agent's tool names, with
`plugin.manifest.invalid` on `commandInstallers[].commands[]`; a plugin that
needs it also requires `agents: 0`, which no host offers without it. See
[`command-installer-agent.plugin.json`](fixtures/command-installers/command-installer-agent.plugin.json).

### Packaged build provider commands

For either installer type, `buildProvider: true` lets a packaged provider use
helpers without declaring a separate launch or agent. A shared language server,
`runtime` launch or `systemCommand` provider cannot satisfy this requirement.
Omission or `false` retains the existing consumer checks and review data.
Core includes the opt-in in install review. Invalid declarations are rejected
with `plugin.manifest.invalid` before installation. Earlier strict decoders
reject the new field even on hosts supporting version 1 downloads. Omit it
for those hosts. See the [build fixture](fixtures/command-installers/command-installer-build.plugin.json).

After launches and agents, `requirements` lists one `kind: "buildProvider"`
consumer per helper per packaged provider, ordered by installer ID, build system
ID (the consumer's `id`) and command declaration order. Each `commands` array
contains exactly one `{command, installer}`. The installer is `null` if the
platform has no archive. Check each helper independently. Append the matching
plugin's managed command directories once to that provider process's `PATH`,
keeping existing entries first. Leave other processes and global `PATH` unchanged.

### Download installers

A download installer serves a command its upstream publishes as a prebuilt
archive, such as a debug adapter, so that the plugin package does not carry
it and the user downloads it only when it is missing:

```json
"commandInstallers": [
  {
    "id": "codelldb",
    "commands": ["codelldb"],
    "download": {
      "version": "1.12.3",
      "artifacts": [
        {
          "os": "macos",
          "arch": "arm64",
          "url": "https://github.com/vadimcn/codelldb/releases/download/v1.12.3/codelldb-darwin-arm64.vsix",
          "sha256": "2f114a990e1b368dd1dbd33c80c0e719767af2d228391ec0df0571c957f9ac91",
          "archive": "zip"
        }
      ]
    },
    "mayUseNetwork": true,
    "timeoutSeconds": 900,
    "targets": { "managed": { "commandDirectory": "extension/adapter" } }
  }
]
```

| Field | Meaning |
| --- | --- |
| `download.version` | The upstream version of the archives, 1 to 128 bytes without surrounding whitespace or control characters. The host shows it before the user confirms. |
| `download.artifacts` | 1 to 6 archives, at most one per `os` (`macos`, `windows`, `linux`) and `arch` (`arm64`, `x86_64`). Sorted by `os`, then `arch`, when normalized. |
| `artifacts[].url` | HTTPS URL with a host, without credentials or a fragment, at most 4096 bytes. |
| `artifacts[].mirrors` | Optional: up to 8 fallback HTTPS URLs serving the same bytes, each different from `url` and from each other. |
| `artifacts[].sha256` | SHA-256 of the whole archive, 64 hex digits; lowercased when normalized. |
| `artifacts[].archive` | `zip` or `tar.gz`. |
| `artifacts[].stripPrefix` | Optional directory every entry of the archive is below, removed when extracting; empty when absent. |

The archive and layout rules are those of [managed runtimes](#managed-runtimes):
`stripPrefix` and `targets.managed.commandDirectory` are empty or
`/`-separated relative paths without an empty, `.` or `..` part, backslash or
colon, at most 512 bytes. `commandDirectory` is below the extracted root, after
`stripPrefix` is removed. `targets.managed` passes no `arguments` and sets no
`environment`, because nothing runs. A platform without an archive is not
offered the installer: its commands have no installer there.

The host downloads the archive for its platform, trying `url` and then the
mirrors, checks the SHA-256 before extracting, and extracts into a directory
of its own below the plugin's managed directory, never into the plugin package
or the app bundle. It keeps the entries' modes, so an executable in the
archive stays executable, and refuses an archive whose entries leave the
extraction root, whose links point outside it, or that is not below
`stripPrefix`. One extraction is kept per `download.cacheKey` of the plan, so
updating the plugin without changing the archive reuses it.

### Installation steps

The host never installs on its own:

1. `plugins.commandInstallers.requirements` accepts `{manifest, platform?}`
   and lists each `systemCommand` launch with its commands and their
   installer, `null` when none provides it, then each agent whose `tool` this
   manifest defines (`kind: "agent"`, `id` the agent ID) with the `commands`
   of that definition, then [packaged provider helpers](#packaged-build-provider-commands). It also lists the installers offered. Each
   installer entry has `id`, `commands`, `tool`, `minimumVersion`,
   `download` (`null` for a tool installer, `{version}` for a download
   installer), `mayUseNetwork` and `targets`. With `platform: {os, arch}` a
   download installer without an archive for that platform is left out; a
   host that installs downloads always sends it. The host looks each command
   up as the launch does and offers the installer of a missing one.
2. For `toolDefault`, the host runs each probe with the resolved `tool` and
   sends their outputs to `plugins.commandInstallers.defaultDirectory`, which
   answers the directory, or `null` when no probe named an absolute one.
3. The host shows the tool and the expanded command line, or the version and
   the archive URL, whether it uses the network and the directory of each
   target, and lets the user choose one.
4. `plugins.commandInstallers.plan` accepts
   `{manifest, installerID, target, installDirectory?, platform?}` and expands
   the chosen target. Every plan has `installer`, `target`, `commands`,
   `tool`, `minimumVersion`, `mayUseNetwork`, `timeoutMilliseconds`,
   `arguments`, `environment`, `commandDirectory`, `directoryProbes` and
   `download`.
   - For a tool installer `download` is `null`. A `managed` plan needs the
     absolute `installDirectory` the host made; a `toolDefault` plan takes
     none. The host runs `tool` with `arguments` and `environment` under
     `timeoutMilliseconds`, shows the output, lets the user cancel, and then
     checks that every command is in `commandDirectory` (`managed`) or in the
     default directory (`toolDefault`).
   - For a download installer the plan needs `platform` and takes no
     `installDirectory`; `arguments` and `directoryProbes` are empty,
     `environment` is empty and `commandDirectory` is `null`. `download` is
     the archive for the platform: `installer`, `version`, `os`, `arch`,
     `url`, `sha256`, `archive`, `stripPrefix`, `cacheKey`,
     `commandDirectory` (relative to the extracted root, empty for the root)
     and `mirrors` when the archive has any. `cacheKey` is an opaque
     64-character lowercase SHA-256 of the installer ID, version, platform,
     URL, digest, format and `stripPrefix`; mirrors are left out of it.
     The host downloads, checks and extracts under `timeoutMilliseconds`,
     lets the user cancel, and then checks that every command is in
     `download.commandDirectory` below the extracted root.
5. Later launches of the plugin find the commands there: the host adds the
   plugin's managed command directories and the default directories it
   recorded to the lookup of that plugin's `systemCommand` launches, and
   resolves the `kind: "command"` executables of its agents' tools in them
   when the command is not on `PATH`.

Every installer is a program of the [install review](#trust-and-install-review)
(`kind: "commandInstaller"` with its fields), so a change to what it runs is
approved again. A download installer's program lists `download` with every
archive instead of `tool`, `minimumVersion` and `arguments`, so a new URL,
mirror, digest or version is approved again too. A host that declares only
`commandInstallers: 0` refuses a plugin with a download installer before
installing it. See
[`command-installer.plugin.json`](fixtures/command-installers/command-installer.plugin.json),
[`command-installer-download.plugin.json`](fixtures/command-installers/command-installer-download.plugin.json),
[`command-installer-agent.plugin.json`](fixtures/command-installers/command-installer-agent.plugin.json)
and the golden cases in
[`command-installer-plans.json`](fixtures/command-installers/command-installer-plans.json).

## Managed runtimes

`managedRuntimes: 0` lets a plugin qualify existing native installations and ask
the host to install only its missing, pinned dependencies. Dependencies live
outside the immutable plugin package and its versioned state directory. Their
identity is independent of `manifest.version`, so an update that changes only
plugin code reuses an already qualified runtime without another download.
No dependency path changes the user's project compiler or global tool selection.

```json
"requires": {"backend": 0, "managedRuntimes": 0},
"permissions": ["backend.launch", "runtimes.install"],
"managedRuntimes": {
  "resolve": {"function": "runtime.resolve", "timeoutMilliseconds": 30000},
  "dependencies": [{
    "id": "engine", "version": "4.2.0",
    "artifacts": [{
      "os": "linux", "arch": "x86_64",
      "url": "https://example.invalid/engine-4.2.0.tar.gz",
      "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "archive": "tar.gz", "stripPrefix": "engine-4.2.0", "home": ""
    }]
  }]
}
```

The illustration's digest and domain are inert examples, not downloadable assets.
The backend and any runtime needed to execute that backend must be packaged
(`packaged`, or `runtime` with `packagedRuntime`, without external runtime
dependencies). This prevents a bootstrap cycle: the resolver runs before the
dependency set or the new package version is committed. Declaring the resolver
is itself a backend activation trigger; it needs no workspace or UI contribution.

| Field | Contract |
| --- | --- |
| `resolve` | Required `{function, timeoutMilliseconds?}`. A private backend function ID; timeout 100–120000 milliseconds, default 30000. It uses the existing `litheFunctions` protocol and requires no export. |
| `dependencies` | 1–16 entries, sorted by `id` on normalization. IDs are unique lowercase letters, digits and hyphens, at most 64 bytes. |
| `version` | Required nonempty opaque upstream identity, at most 128 bytes, without controls or surrounding whitespace. It is not the plugin version and is not compared as semver by Core. |
| `tool` | Optional unique tool binding. The plugin must own that `toolDefinitions` ID and list it in `requiresTools`. It is available only in this plugin's language-server session. |
| `artifacts` | 1–6 entries, one per distinct exact `os`/`arch` pair. OS is `macos`, `windows` or `linux`; architecture is `arm64` or `x86_64`. No target fallback or wildcard. |
| `url`, `sha256`, `archive` | HTTPS URL without credentials or fragments, at most 4096 bytes; complete SHA-256 normalized to lowercase; explicit `zip` or `tar.gz`. The host verifies bytes before extracting. |
| `stripPrefix` | Exact archive root removed by extraction, default empty. |
| `home` | Relative to the stripped extraction root, default empty for the root itself. |
| `executable` | Relative to `home`; required and nonempty exactly when `tool` is present. The host derives the executable from the qualified home and this path. |

The three layout paths are empty or portable `/`-separated relative paths of at
most 512 bytes, with no empty, `.` or `..` component, backslash, colon, control
character or surrounding whitespace. They contain no template variables. Native
extraction also rejects escaping links, duplicate/aliased entries, oversized
archives and nonregular payload types; Core does not inspect a filesystem.
The desktop extraction budgets are 512 MiB compressed, 4 GiB expanded, 50,000
entries and a 32 MiB completion inventory. Permission bits are preserved where
the native filesystem supports them, and safe archive links are created last.

### Runtime qualification

The host calls the resolver with this typed input:

```json
{
  "platform": {"os": "linux", "arch": "x86_64"},
  "dependencies": [{"id": "engine", "version": "4.2.0", "os": "linux", "arch": "x86_64", "url": "https://example.invalid/engine.tar.gz", "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "archive": "tar.gz", "stripPrefix": "engine", "home": "", "executable": "", "cacheKey": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}],
  "candidates": {"engine": "/host/managed/engine"},
  "tools": {},
  "settings": {}
}
```

`dependencies` is the selected plan from Core, including an optional `tool`.
`candidates` maps dependency IDs to existing or newly staged managed homes;
the hook can be called repeatedly during preparation. `tools`, when available,
maps tool IDs to `{executable, home, version}` discovered by the host, with
optional `provider` and `layer` facts copied unchanged from Core's toolchain
resolution. The plugin can use those facts to distinguish an explicit selection
from automatic discovery without duplicating selection policy in the host. Settings
are the effective declared plugin settings. Optional `language` is the host UI's
BCP 47 language tag (for example `en-US` or `zh-Hans`) for localized qualification
errors; plugins fall back to English when it is absent or unsupported.
No workspace is required for install
preflight; no candidate or external home is a writable state directory.

The plugin owns compatibility: it inspects required files, probes the actual
runtime, checks extension compatibility and rejects broken explicit settings.
Explicit user paths take precedence. Otherwise it tries qualified candidates,
then eligible external installations, and reports only unmet dependencies as
missing. A configured but unusable explicit path is an error, never a request
to silently download a replacement. The host must not implement language names,
version rules, layout probes or discovery heuristics for a particular plugin.

The response has exactly `runtimes` and `missing`:

```json
{"runtimes": [{"id": "engine", "home": "/opt/engine", "version": "4.2.1"}], "missing": []}
```

Every declared dependency occurs exactly once across the two arrays. Unknown or
duplicate IDs are rejected. A returned home is an absolute path for the requested
native OS, at most 4096 bytes, without controls or dot/parent components; version
is a bounded nonempty identity under the same rules as the declaration. Core
validates structure and identity; the plugin qualifies compatibility and the host
checks native evidence. The host never writes into an external home.

### Runtime preparation, approval and reuse

Installation review includes `runtimes.install`, explaining network downloads
and installation of executable dependencies, plus one program of kind
`managedRuntime` per dependency. That program contains the complete normalized
dependency, all platform URLs and hashes, and the resolver declaration. Changing
any of them is a changed reviewed program. Package content integrity binds this
manifest as it does other program declarations. Preparation starts only after
the normal installation/update review succeeds.

The native preparation backend starts with no host-service grants and
`lsp.startServer.functionRelayEnabled: false`. This optional native flag defaults
to true for existing sessions. False excludes the temporary backend from both
incoming and outgoing cross-plugin routing, even if an installed backend shares
its plugin ID. Direct host-to-session resolver calls, capability discovery and
structured logging still work. The preparation process is stopped and disposed
before its private state is removed; it never replaces the normal backend in
the host's installed-session registry.

The host qualifies external/cached homes before downloading. It downloads only
missing dependencies into private staging, verifies pinned content and safe
extraction, and calls the resolver again with staged homes. It serializes cache
publication across windows and processes. The complete newly qualified set is
published before the approved package installation is committed; failures or
cancellation retain the previously usable package and set. Existing sessions
keep their selected homes. A failed dependency cannot produce a partially active
set or launch the new language server. The host can retry this preparation when
a declared managed dependency is absent or damaged before launch.

Storage is under a host-managed plugin directory independent of plugin version.
`cacheKey` is an opaque 64-character lowercase SHA-256 of Core's normalized
selected dependency identity (including platform, upstream version, URL, digest
and layout), excluding plugin version. Hosts use that key without reconstructing
it. Cached content must pass native integrity checks and plugin qualification;
existence alone is insufficient. A verified unchanged set works offline. A new
or damaged dependency that cannot be downloaded produces an actionable failure;
it does not destroy the prior set. Updating a plugin never clears all runtime
caches. Removal/reclamation must not remove a home used by a live session.

After preparation the host adds optional `runtimes: {<id>: {home, version}}`
to a backend-resolved language server's `resolveParams`. It is read-only launch
information, not a writable directory grant. A tool binding supplies
`tools[tool]` and the corresponding `{kind: "tool", tool}` launch from the
qualified home in that session only. Global toolchain catalogs, project pins and
project runtime selection remain independent. There is no absolute executable
answer kind and no runtime directory template variable.

### Optional tool downloads

`managedRuntimes.toolDownloads` (optional, default empty, at most 16) uses
[the same pinned archive format](fixtures/toolchains/tool-downloads.plugin.json)
for user-selected tool versions, e.g. compiler or runtime installations. It
requires the existing backend, dependencies and `runtimes.install` approval.
Each entry requires `tool` (defined and required here, never bound by this
plugin's server dependencies), an executable per target, and a `version`
matching the definition's captured probe value exactly. IDs are unique across
both lists. Give each distribution a descriptive ID: different distributions
can report the same tool version, but must have distinct archive digests for
each overlapping target. Approvals and cache keys identify the specific offer,
not just its version. Mirrors still require version 1.
Optional `vendor` and `release` labels (nonempty, trimmed, at most 64 bytes,
tool downloads only) name the distribution and the release line the host lists
it under, e.g. `"Eclipse Temurin"` and `"21"`. Without them the host shows the ID
and version. A label carries no control characters or surrounding whitespace,
both download labels share one schema definition that counts 64 characters
while Core limits the same label to 64 UTF-8 bytes, and a written `null` is a
manifest error rather than an omitted label. Labels only present an offer:
changing them changes approvals but not cache keys, so installed homes stay
recognized.
Older Core builds reject the unknown field. No capability version or SDK RPC changes.

Package review includes one `managedRuntime` program per offer with
`onDemand:true` and the normalized dependency instead of a resolver. Offers
are never resolver inputs, server tools, or automatic install/update work.
The host asks again for the single source, version and digest, verifies bytes,
stages privately, checks the fixed home and executable against workspace
boundaries and the normal tool probe, then publishes atomically. Listing,
installing and repairing do not change saved defaults or project pins.
The backend neither downloads nor gets a new network grant.

### Managed runtime Core commands

`plugins.managedRuntimes.plan` accepts `{manifest, platform:{os,arch}}` and
returns `{status:"ok", plan:{resolve, dependencies:[...]}}`. Each selected
dependency contains `id`, `version`, optional `tool`, `os`, `arch`, `url`,
`sha256`, `archive`, `stripPrefix`, `home`, `executable` and `cacheKey`.
Without a declaration it returns `plan:{dependencies:[]}` without `resolve`.
When available, `plan.toolDownloads` lists matching targets only, ordered by tool
then ID, with the same fields plus opaque `approval`, `vendor` and `release`
(defaulting to the ID and version). `plan.toolDownloadReleases` groups them as
`[{tool, release, downloads:[id]}]`: tools by ID, release lines newest first in
natural order (digit runs by value), then downloads by vendor and ID. Pass the approved value
as `confirmedDownload` with the current manifest and platform to get just
`plan:{dependencies:[],download:...}`. Changed or unavailable offers return
`plugin.managedRuntime.unavailable`. Before publication repeat with
`observedVersion`; mismatch or missing confirmation returns
`plugin.managedRuntime.invalidResolution`. Use normal operation tracing; do
not log approval, addresses, digests or paths.

`plugins.managedRuntimes.decodeResolution` accepts
`{manifest, platform:{os,arch}, result}` and returns
`{status:"ok", resolution:{runtimes,missing}}`, sorted by dependency ID.
Both commands revalidate the manifest and perform no native I/O. A target without
all required artifacts is `plugin.managedRuntime.unavailable`; invalid resolver
output is `plugin.managedRuntime.invalidResolution`; malformed declarations use
`plugin.manifest.invalid`. Malformed command envelopes use `invalid_request`.
The shared inert fixture is `rust/fixtures/plugins/managed-runtimes.json`.
Older hosts that do not advertise this capability reject
`requires.managedRuntimes` precisely, while existing manifests are unchanged.

## Permissions and activation

| Permission | Required when |
| --- | --- |
| `languageServer.launch` | `languageServers` or `vcsProviders` is not empty, or a build provider starts its own process |
| `process.run` | any provider declares `run` |
| `process.test` | any provider declares `test` |
| `process.build` | `buildSystems` is not empty |
| `process.vcs` | `vcsProviders` is not empty |
| `debug.launch` | `debugAdapters` is not empty |
| `debug.attach` | an adapter lists `attach` in `requests` (and only then); it also covers attaching to a remote host and port |
| `project.generate` | `projectGenerators` is not empty |
| `commands.install` | `commandInstallers` is not empty (and only then); permits running the declared installations after the user confirms each, nothing else |
| `runtimes.install` | `managedRuntimes` is present (and only then); permits the host to download and install its pinned archives after normal plugin install/update review, and repair their managed storage |
| `ui.contribute` | `ui` is declared or a settings region declares `view` or `nativeView` |
| `ui.web` | a tool window shows [web content](#web-content) |
| `window.show` | open the plugin's own windows with [`window/showView`](#showing-a-window) or mark its own tool-window buttons and editor tabs with `window/setViewBadge`; requires `backend` |
| `window.openSettings` | navigate to settings, an installed plugin's settings or the marketplace; no settings access |
| `workspace.requestTrust` | ask the host to confirm trust, never decide it |
| `workspace.openFolder` | request user-confirmed folder navigation, never inherit trust |
| `settings.watch` | receive the calling plugin's [effective settings](#workspace-actions-and-live-plugin-settings) in a live workspace |
| `backend.launch` | `backend` is declared |
| `keymaps.provide` | `keymapImportProviders` is nonempty; permits offering mappings, not reading files by itself |
| `keymaps.readSelectedSources` | `keymapImportProviders` is nonempty; permits reading only declared files in an explicitly selected import source |
| `credentials.store` | the backend uses the [credentials host service](#host-services); refused without a `backend` |
| `workspace.metadata` | the backend uses the [workspace host service](#workspace-contexts-and-capability-discovery); refused without `backend` |
| `editor.actions` | the backend registers independent editor actions; requires `backend` and `documents.read`, grants only `editor/registerActions`, not document edits or domain execution |
| `themes.register` | the backend offers [runtime themes](#runtime-themes); requires `backend`, grants only `themes/register` and selects no theme |
| `editor.providers` | the backend supplies [editor language features](#editor-language-feature-providers) for matching files; requires `backend` and `documents.read`, grants only `editor/registerProviders`, not document edits |
| `terminal.provide` | exactly when `ui.terminalProviders` is present; [native providers](#native-terminal-providers) only, no backend method |
| `terminal.create` | the backend creates and manages its own [native terminals](#plugin-owned-native-terminals), including bounded display history for reopen; requires `backend` |
| `run.start` | the backend starts and stops host-owned [Run sessions](#run-and-debug-sessions); grants `lithe/host/run/start`, `lithe/host/run/stop` and the `lithe/host/run/didExit` notification; requires `backend` |
| `debug.start` | the backend starts a [debug session](#run-and-debug-sessions) on one of its own adapters; grants only `lithe/host/debug/start`; requires `backend` and a declared `debugAdapters` entry |
| `languageServer.request` | a language server lists `requestMethods` or `forwardNotifications`, and only then; requires `backend`. Grants the [`languageServer` host methods](#language-server-host-methods) for the plugin's own servers and their two notifications, nothing else |
| `documents.contentProvider` | the backend registers a [content provider](#content-providers); requires `backend`. Grants `documents/registerContentProvider` only, not reading or editing documents |
| `agents.run` | `agents` is not empty (and only then); permits Core to run each agent's tool in its declared forms after the user starts a session or confirms an update. See [Agent permissions and activation](#agent-permissions-and-activation) |
| `agents.native` | an agent declares `native` (and only then); grants `lithe/host/agents/write`, `lithe/host/agents/report` and the `lithe/host/agents/did*` notifications for the plugin's own sessions |
| `agents.sessions.read` | an agent declares `sessionSources` (and only then); after the user consents, Core hands the backend lines or, for `convert`, matched raw input paths |
| `agents.usage.read` | the backend reads [usage totals](#native-sessions) with `lithe/host/agents/usage`; requires `backend`. Grants numbers and model names only, no conversation text, titles, session IDs or directories |
| `agents.configuration` | an agent declares `configuration` (and only then); after the user consents, Core reads and changes the declared instruction file and skills directory, and the backend reads the declared configuration files and edits staged copies of them. See [Agent configuration](#agent-configuration) |
| `ai.generate` | the backend generates text with the user's configured AI provider through `lithe/host/ai/generate`; requires `backend`. Grants one-shot text generation only: the plugin never learns the provider, model, endpoint or credential, and reads no other AI data |
| `git.staged.read` | the backend reads what the next commit contains with [`git/stagedChanges`](#staged-changes-and-commit-actions); requires `backend`. Grants nothing else of the repository, and files that may hold credentials are listed without their contents |
| `git.repositories.read` | the backend reads where the repository of the workspace and its worktrees are, and their branches, with [`git/repositories`](#repositories-and-worktrees); requires `backend`. Grants no commit, no change and no file contents |

| Activation event | Meaning |
| --- | --- |
| `onLanguage:<id>` | Start the language server when a document of the language opens in a project. |
| `onRun:<id>` | Activate the run provider when the user runs a file of the language. |
| `onTest:<id>` | Activate the test provider when the user lists or runs tests. |
| `onBuildSystem:<id>` | Activate the build system before its first plan, model, or decode; when the plugin also declares a [`backend`](#backend-lifecycle-and-workspace-contexts), start the backend on demand once workspace build detection finds an instance of that build system. |
| `onVcsRoot:<id>` | Start the VCS provider once a root of its VCS is detected in the workspace. |
| `onDebug:<id>` | Start the debug adapter when a debug session needs it. |
| `onWorkspaceOpen` | Start the [`backend`](#backend-lifecycle-and-workspace-contexts) process once a workspace is open. Optional, names no ID, refused without `backend`. |
| `onAgent:<id>` | Start the backend before a native session of the agent starts, its session records sync or its configuration files are read. Required for, and only for, an agent that declares `native`, `sessionSources` or a `configuration` with `read`. |

Each provider needs its event and each event needs a provider; the only
optional event is `onWorkspaceOpen`. There is no event that starts a plugin
on every launch (`onStartupFinished`, `*`): it is
`plugin.activation.invalid`. Enabling a
plugin only permits activation; nothing starts until its event occurs.

## Trust

- `publisherPackage`: the package must carry a valid publisher signature
  (`lithe-plugin-signature.json`, Ed25519 over every file) from a key the host
  trusts. Development builds may install an unsigned package from disk as a
  local development package; release builds refuse it.
- `sameTeamAsHost`: only honored for a package shipped inside the host's own
  signed installation, whose code signature already seals it.
- `none`: a community package without a required Lithe signature. A host may
  install it from a third-party marketplace source after matching the archive
  against the index checksum, or from a user-selected local ZIP or unpacked
  directory after taking a private snapshot. Both paths require the user to
  confirm the install review. IDs in the official namespace (`dev.lithe`,
  `dev.lithe.*`) may not use it (`plugin.manifest.invalid`).
  A signature document, when present, must still be verified; community trust
  cannot silently ignore an invalid signature.

A package can declare `requires.packageTrust: 0` and
`vendor.bundledSignatureRequirement: "sameTeamAsHost"`, together with
`vendor.signatureRequirement: "publisherPackage"`. Only official-namespace IDs
may use this declaration. Both the primary and bundled policies must match the
host's pinned official catalog. Only a package whose actual resolved path is
inside the host's sealed installation and whose origin is `bundled` may omit
the publisher signature. Every independently installed, imported or rolled-back
copy still needs the publisher signature. A present signature is always checked,
even inside the host seal. The optional declaration alone grants no trust.
A host that does not declare `packageTrust: 0` in `hostCapabilities` filters this
version before download and rejects its manifest. A manifest without the
declaration gets no bundled exemption. The valid example is
`fixtures/package-trust/publisher-bundled.plugin.json`.

A host pins the signature requirement of its official plugin IDs so a package
cannot downgrade itself. Selecting a file from disk never overrides that pin,
namespace restrictions, publisher-key checks, or the installation seal required
by `sameTeamAsHost`. A development build may permit an unsigned publisher package
as `localDevelopment`; release builds refuse that origin. Community `none`
packages use their own approval path in both build configurations and must not
be reclassified as development packages.

## Marketplace

A marketplace source is a JSON index (`plugin-index.schema.json`) that lists
plugins and their release archives. Hosts fetch, cache, and download; Rust
Core decides validity and availability through `plugins.marketplace.*` so
every product shows the same catalog and the same install review.

### Delta archives

A marketplace can publish [`lithe-plugin-deltas.json`](plugin-delta-index.schema.json)
beside its version-0 index. The main index remains authoritative for version,
host compatibility, permissions review and the full archive digest. GitHub
companions use the commit that supplied the main index. A source containing a
query has no delta companion, so private link credentials need not travel to it.

A `zstd-prefix` entry transforms the exact base ZIP into the target ZIP. The
publisher creates it with Zstandard `--patch-from=OLD.zip`. The asset must end
in `.zip.zst` and belong to the same GitHub Release as the target archive. The
base and target must refer to the same plugin and platform, with a strictly newer
target. An entry binds both archive SHA-256 digests, target byte size, patch URL,
patch SHA-256 and patch byte size. ZIPs up to 64 MiB and patches up to 75% of the
target byte count are eligible. The decoder allows a 128 MiB maximum window.

The host uses a cached base only from the installed version's approved source.
Missing, unsupported or invalid deltas lead to ordinary full downloads.
Cancellation ends the operation. The host verifies the target ZIP through the
same installation path regardless of how it obtained the archive. A delta
grants no extra permission or right to change marketplace source.

### Sources

- The host ships one **official** source: the index at
  `Plugins/marketplace/index.json` in the Lithe repository. A copy is bundled
  read-only with the application so the catalog works offline; refreshing
  fetches the same file from
  `https://raw.githubusercontent.com/Lithe-IDEA/Lithe-IDEA/HEAD/Plugins/marketplace/index.json`.
- Hosts also preset one **community** source, Lithe Store
  (`https://github.com/Lithe-IDEA/Lithe-store`, index
  `https://raw.githubusercontent.com/Lithe-IDEA/Lithe-store/HEAD/lithe-plugin-index.json`).
  It is a third-party source in every respect (community trust, `dev.lithe`
  IDs refused), enabled by default, and removable; a host remembers the
  removal instead of adding it back.
- Users may add **third-party** sources. `plugins.marketplace.resolveSource`
  turns what the user pasted into the index URL to fetch: an https index URL
  is used as is (fragment removed); `https://github.com/<owner>/<repo>`
  resolves to `lithe-plugin-index.json` at the repository root on its default
  branch (`HEAD`); a `…/blob/<ref>/<path>` page resolves to its raw file.
  It also returns `recommendationsURL`, the sibling `lithe-plugin-recommendations.json`
  beside `indexURL` (query and fragment cleared). Plain http, embedded
  credentials, and other GitHub pages are refused with `plugin.source.invalid`.
- raw.githubusercontent.com serves a branch URL from a cache for minutes, so a
  just-merged index can look unchanged. For a GitHub-hosted index without a
  query, `resolveSource` also returns `revision: { repository: { owner, name },
  ref }`, the ref the URL follows (`HEAD`, the first path segment, or
  `refs/heads/<name>` / `refs/tags/<name>`); it is null for other sources and
  for a URL already at a full commit. A host may look the ref's newest commit
  up with the GitHub `latestCommit` operation and call `resolveSource` again
  with `commit`, a full SHA-1 or SHA-256 object name (otherwise
  `plugin.source.commitInvalid`); the answer then adds `pinned: { commit,
  indexURL, recommendationsURL }`, the same files at that commit, or null when
  nothing can be pinned. The host fetches the pinned URLs and falls back to the
  unpinned ones when the lookup or the pinned fetch fails. `indexURL` stays the
  source's identity: a host records and compares that one, never the pinned
  URL. A branch whose name contains `/` is only pinned when written as
  `refs/heads/<name>`.
- Hosts cache fetched indexes in platform cache or application-support
  storage, never inside the installation.

### Unreviewed plugins

A source may publish a second list, `lithe-plugin-unreviewed.json`, beside its
index and in the same format (`plugin-index.schema.json`, `schemaVersion: 0`).
It holds plugins that were collected automatically and that nobody reviewed, so
the index itself stays the list the source's maintainers accepted. Lithe Store
collects repositories tagged with the `lithe-idea` GitHub topic.
`resolveSource` returns its address as `unreviewedURL`, also in `pinned`; the
address is empty for an index URL with a query. A source without the file
simply has no unreviewed plugins.

The host passes the parsed file as `unreviewed` to `validateIndex`, which adds
its plugins after the index's own, each with `unreviewed: true`:

- An ID the index names stays the index's, even when Core refuses that index
  entry; the unreviewed one is refused with `plugin.index.duplicate`.
- An ID must be `io.github.<owner>.<name>`, with the owner of the entry's
  `repository` in lowercase; any other is refused with
  `plugin.index.ownerNamespace`. The repository proves the owner, so an
  unreviewed plugin cannot claim another author's ID.
- `dev.lithe` IDs are refused whatever the source.
- A malformed list is reported in `rejected` and never hides the index.

A checksum in this list only proves that the archive is the one the collector
saw. A host labels these plugins as unreviewed in its lists, in the listing and
in the install confirmation, records `unreviewedURL` rather than `indexURL` as
the source of an installed one, never updates one without the user, and never
recommends one: `recommendForWorkspace` takes only the index.

### Listed dependencies

A source may publish `lithe-plugin-dependencies.json`
(`plugin-dependency-index.schema.json`, `schemaVersion: 0`) beside its index. It
names the plugins that the newest listed version of a plugin
[depends on](#extension-points), so a host can tell the user before an
installation:

```json
{ "schemaVersion": 0, "plugins": [
  { "id": "io.example.themes", "version": "1.2.0", "dependencies": [{ "id": "io.example.charts", "name": "Charts" }] }
] }
```

`dependencies` holds the `provider` of every entry of the package's
`pluginExtensions.extensions`, each plugin once and at most 32, and `version`
is the listed version whose package was read. The index has no field for it because released hosts refuse an index entry with unknown fields.
`resolveSource` returns the address as `dependenciesURL`, also in `pinned`; it is
empty for an index URL with a query.

The host passes the parsed file as `dependencies` to `validateIndex`, and every
listed plugin then carries `dependencies: [{ id, name }]`, empty when the source
has no such file or the file does not name the plugin. A malformed list or entry
is reported in `rejected`, with a `field` starting with `dependencies.`, and never
hides a plugin. The list only informs: what an installed plugin depends on, and
what it is missing, follows its package's manifest.

### Workspace recommendations

A marketplace source may publish a companion recommendations file
(`plugin-recommendations.schema.json`, `lithe-plugin-recommendations.json`)
beside `lithe-plugin-index.json`, keeping `lithe-plugin-index.json` (`schemaVersion: 0`)
unchanged for existing hosts. A source without `lithe-plugin-recommendations.json`
simply offers no automatic workspace recommendations.

| Field | Meaning |
| --- | --- |
| `pluginID` | Plugin ID listed in the same source's `lithe-plugin-index.json`. |
| `markers` | Optional exact workspace file basenames (for example `pom.xml`, `go.mod`, `build.gradle.kts`). Matched case-sensitively on Unix (`darwin-*`, `linux-*`) and ASCII case-insensitively on Windows (`windows-*`). No path separators, `.`, or `..`. |
| `extensions` | Optional lowercase file extensions without a leading dot (for example `java`, `go`). Matched ASCII case-insensitively against sampled workspace files (ignoring leading-dot names without a stem such as `.gitignore`). |
| `coveredBy` | Optional other plugin IDs whose installation already covers this workflow; when any listed ID is in `installedPluginIDs`, this plugin is not recommended. |

Each recommendation entry must declare at least one `markers` or `extensions`
value; duplicate `pluginID` values within one catalog are rejected with
`plugin.recommendations.duplicate` while keeping the first entry.
`plugins.marketplace.recommendForWorkspace` validates each catalog pair
(`index` + `recommendations`), filters to entries whose plugin is `available` on
the host platform and `hostCapabilities`, excludes installed, `coveredBy`-covered,
and dismissed IDs, deduplicates across catalogs (first catalog wins), and sorts
marker matches before extension-only matches, then by plugin name and ID.

### Index entries

| Field | Meaning |
| --- | --- |
| `id` | Plugin ID; must equal the package's `plugin.json` `id`. |
| `name`, `author`, `description`, `license` | Display metadata; must not be empty. |
| `localizedDescriptions` | Optional translations of `description`, keyed by language tag such as `zh-Hans`. Hosts show the entry matching the interface language and fall back to `description`. |
| `repository` | `https://github.com/<owner>/<repo>` that owns the plugin's releases and issue tracker. |
| `homepage` | Optional https URL. |
| `tags` | Optional single words, lowercased and sorted by Core. |
| `icon` | Optional `raw.githubusercontent.com` file of the same repository. |
| `versions[]` | `version`, required `pluginAPIVersion`, required `requires` (the package manifest's `requires`; a capability or capability version this contract does not define is allowed and makes the version unavailable), `releaseDate` (`YYYY-MM-DD`), and `downloads[]`. |
| `downloads[]` | `platforms` (for example `darwin-arm64`, `darwin-x64`, `windows-x64`, `windows-arm64`), `downloadURL`, and the archive's lowercase hex `sha256`. A platform may appear in at most one download of a version. |

A `downloadURL` must be a `.zip` GitHub Release asset of the entry's own
repository (`https://github.com/<owner>/<repo>/releases/download/<tag>/<asset>.zip`,
owner and repository compared case-insensitively), so an index cannot point a
plugin at another project's release.

Release tags are `<prefix><version>`: `v1.2.0` for a repository with one
plugin, and a distinct prefix per plugin when a repository publishes several
(`codex-v0.1.0`, `claude-code-v0.1.0`). A tag splits into the
`MAJOR.MINOR.PATCH` it ends with, whose major number takes every digit before
it, and the prefix before that; a prefix ending in `.` has no split, so each
tag has at most one. The index carries no prefix field, because hosts that
predate it refuse unknown fields; Core derives `releaseTagPrefix` instead (see
below).

### Validation and availability

`plugins.marketplace.validateIndex` accepts
`{ "index": object, "unreviewed"?: object, "sourceKind": "official" | "thirdParty", "platform": string, "hostCapabilities"?: object }`,
where `unreviewed` is the source's [unreviewed list](#unreviewed-plugins).
A malformed index root or a `schemaVersion` other than `0` rejects the whole
index. Otherwise it returns `{ "status": "ok", "index": { "plugins", "rejected" } }`:

- `rejected` lists refused entries in index order with their `error`, then
  those of `unreviewed`, whose `field` starts with `unreviewed.`.
  A third-party source listing an official-namespace ID is refused with
  `plugin.index.officialNamespace`; a repeated ID keeps the first listing and
  refuses later ones with `plugin.index.duplicate`.
- `plugins` lists the index's plugins sorted by ID, then the unreviewed ones
  sorted by ID; `unreviewed` tells them apart. Each accepted entry is normalized, lists
  `versions` newest first (each with its `requires`), reports
  `platforms`, `latestVersion`, and `latestReleaseDate` of the newest
  version, a `releaseTagPrefix`, and an `availability`.
- `releaseTagPrefix` is the prefix every download tag of the entry splits
  into, each with the version listing it, or null when the tags mix
  conventions, a tag does not match its version, or a tag is percent-encoded.
  A host reads the plugin's changelog with GitHub `listReleases` and this value
  as `tagPrefix` (see `rust/contracts/github.md`), so plugins sharing a
  repository each see only their own releases; null lists every release of the
  repository.
- `availability` is:
  - `{status: "available", version, pluginAPIVersion, releaseDate, downloadURL, sha256}`
    for the newest version with this platform's archive that the host can
    run: `pluginAPIVersion` `0` and every capability of its `requires` hosted
    at the version it names (see [Versioning](#versioning));
  - `{status: "unsupported", code: "plugin.index.apiUnsupported", platform, message}`
    when the platform is listed only by versions that need a capability, a
    capability version or a `pluginAPIVersion` the host does not run;
  - `{status: "unsupported", code: "plugin.index.platformUnsupported", platform, message}`
    when no version lists the platform. Hosts show "not supported on
    <platform>" instead of an install action.

### Trust and install review

- **Official**: an entry is official only when it comes from the official
  source and its package passes the Lithe publisher signature.
- **Community marketplace**: entries from third-party sources. Hosts install
  in this order: verify the archive SHA-256 against the index
  (`plugin.archive.checksumMismatch`), validate the declaration and package,
  run `plugins.marketplace.installReview`, show the review, and install only
  after the user confirms. The index checksum proves a match to that index's
  bytes, not an authenticated publisher identity.
- **Community local disk**: a user-selected ZIP or unpacked directory has no
  marketplace index or authenticated repository. The host first copies a
  private snapshot, then validates and reviews that snapshot with the same
  Core command. A local checksum must never be shown as a repository match.

`plugins.marketplace.installReview` accepts
`{ "manifest": object, "expectedID"?, "expectedVersion"?, "approvedPrograms"?: [object], "hostCapabilities"?: object }`
and returns `{ "status": "ok", "review": { id, version, permissions, programs, newPrograms } }`.
A package whose ID or version differs from the index entry is refused with
`plugin.package.mismatch`, and a package that requires a capability version
missing from `hostCapabilities` with `plugin.api.unsupported`. `programs` lists everything the host may start for
the plugin, sorted by `kind`, language, and tool:

| `kind` | Fields | Meaning |
| --- | --- | --- |
| `nativeView` | `library`, `sha256`, `dependencies`? | One entry per distinct native library and digest, including settings regions and terminal providers; a terminal provider declares no `dependencies`. `dependencies` lists the declared package libraries the entry library imports, each with its own `library` and `sha256`; omitting it leaves the entry as before. Changing any of them triggers fresh review; this is not load consent. |
| `packagedLanguageServer` | `languageID`, `path`, `arguments`, `validationArguments` | Executable inside the package, with its launch arguments and validation probe |
| `systemLanguageServer` | `languageID`, `commands`, `arguments`, `validationArguments` | Command resolved by host tool discovery |
| `runtimeLanguageServer` | `languageID`, `tool`, `packagedRuntime`, `entry`, `runtimeArguments`, `arguments`, `validationArguments` | Package entry started by a runtime; `packagedRuntime` is `null` for a discovered runtime |
| `buildSystem` | `buildSystemID`, `invocation`, `options`, `tasks`, `run`, `test`, `model`, `dependencies`, `provider`? | Every command line the build system can plan; `provider` is the shared form, which sends build requests to a language server |
| `packagedBuildProvider`, `systemBuildProvider`, `runtimeBuildProvider` | the matching language-server fields with `buildSystemID`, `executesProjectCode`, `mayUseNetwork` instead of `languageID` | A build provider with a process of its own |
| `packagedVcsProvider`, `systemVcsProvider`, `runtimeVcsProvider` | the matching language-server fields with `vcs`, `vcsTool`, `mayUseNetwork` instead of `languageID` | A VCS provider process; `vcsTool` is the declared VCS client or `null` |
| `runtime` | `tool`, `minimumVersion`? | Runtime the host discovers and passes to a language server, build provider, or VCS provider |
| `run` | `languageID`, `executable`, `arguments` | Run command and its argument template |
| `test` | `languageID`, `executable`, `workspaceArguments`, `fileArguments`, `testCaseArguments` | Test command and its argument templates |
| `projectGenerator` | `generatorID`, `command`, `arguments`, `environment`, `collect`, `mayUseNetwork`, `timeoutSeconds`, `when` | A `command` step of a [project generator](#project-generators); `files` and `archive` steps start no program |

Each entry carries everything that decides what actually runs, so an update
that keeps the same executable but changes its arguments, argument templates,
or validation probe is a new program; language-server and build-provider
entries also carry `initializationOptions` when declared. Hosts show all
`permissions` and the complete `programs`, and persist each approved program
as canonical JSON without dropping fields. A display may use readable labels
but must retain all canonical content, including a full JSON fallback for
program kinds it cannot describe completely. Recognized kinds may keep
their readable summary and offer a “Full Program Declaration” disclosure
with the complete canonical JSON; unknown kinds already render that JSON and
do not need a duplicate disclosure.

Local disk community installation requires explicit confirmation on every first
install, update, reinstall, and same-version replacement, including unchanged
programs and permissions. An empty `newPrograms` never waives disk confirmation.
Marketplace installation retains its existing policy: first install, missing
previous approval, or nonempty `newPrograms` requires confirmation; a marketplace
update with no new programs may reuse its recorded approval. A host may pass
previous `approvedPrograms` to highlight differences, but a confirmation always
shows the complete current review. Core's review remains a pure description and
comparison, not an approval grant.
When several marketplace sources list the same ID, the user chooses the source
at install time and later updates come only from that source. Local disk
provenance is never a marketplace source or an automatic update subscription.

### Local disk snapshots and installation provenance

A host's disk entry accepts a ZIP or an unpacked package directory. It does
not run code from the selection. The host's importer copies into a
fresh private directory (mode `0700`) before declaration validation, trust
checks, review, or installation. It refuses aliases, symbolic links, special
files, ambiguous manifests, and detected source changes during copying, and
applies archive/extracted-size and entry-count limits to the snapshot. Directory
copy depth is limited to 64, and its temporary root must stay outside the
selected source. Before extraction, ZIP preflight checks central and local
header paths/types and rejects duplicate or colliding paths.

The host injects `fileStorage.temporaryDirectory()`. Within that
platform-owned writable root the importer creates
`lithe-plugin-disk-<UUID>/archive.zip` for a ZIP and `package/` for copied or
extracted files. `archiveSHA256` is computed from the copied ZIP, not by reading
the original after review; an unpacked directory has no archive and this field
is absent/`nil`. The content digest covers the package files. Neither digest
authenticates a publisher or remote repository.

Disk digesting, Rust review, and candidate validation run on a native worker,
with a worker-owned Store decoder and immutable validation policy. The UI actor
remains available to close the page or cancel. Cancellation is checked between
review stages and before publishing the prepared candidate; snapshot cleanup
waits for the worker to finish reading it.

`PluginDiskProvenance` is host-owned local installation data, separate from
`PluginMarketplaceProvenance`; it is not a new field in `plugin.json` or the
marketplace index schema. A disk record contains the selected `fileName`,
optional `archiveSHA256`, `contentDigest`, and complete canonical
`approvedPrograms`. Marketplace provenance instead retains its source ID/name,
repository, index archive checksum, content digest, and approved programs.
Each community version must have exactly one of these provenance records;
missing or conflicting provenance is rejected.

The store rechecks the content digest of the installation staging copy before
publishing it, on every installed-package scan, and before rollback. Changed,
added, or removed package files reject that candidate or version. Active and
previous versions retain their own origin and provenance (`disk` /
`previousDisk`, `marketplace` / `previousMarketplace`); rollback verifies the
restored version against its own approval. Replacing the active version with
the same version retains the existing previous-version history; it does not
create a second rollback slot for the overwritten same-version bytes. A
marketplace entry with the same ID must not automatically offer updates or
reinstall a disk-managed installation.

The importer owns partial-copy cleanup on failure or cancellation. After
preparation the service owns the snapshot until review cancellation or install
success/failure and discards it in all these cases. Closing the plugin page
cancels its disk import and ends the installation session: pending snapshots
are discarded immediately and late prepared results are discarded rather than
installed. The package store owns its separate Application Support staging,
version directories, and installation records. None of these snapshots, staging files, installed versions, or approval
records are reusable worktree build resources: a content hash does not transfer
user consent or provide a version/platform/architecture/toolchain identity stamp.
They are excluded as `plugin-disk-install-state`. No runtime write targets the
signed app bundle or Windows installation resources, so these paths do not
change code signatures or Viva incremental-patch baselines.

Static checks alone do not verify the UI confirmation, complete program rendering,
cleanup, or bundle hashes in a real workflow.

## Build systems

`buildSystems` describes a project-level build tool (Cargo, Go, Gradle,
Maven, …) as data. Every build tool gets the same model and the same
commands: Core validates the declaration, detects instances, decodes the
model, and expands every command line; the host only runs the processes Core
planned and passes their output back. A plugin therefore needs no
host change to add a build tool, and no host code branches on a build-system
ID. One complete fixture covers each plugin-described model source:
`build-static-file` reads a project file, `build-command-stdout` decodes a
command's standard output, and `build-command-output-file` decodes a file the
command writes. They use Cargo, Go, and Gradle as realistic inputs;
they are not those plugins. `build-provider` and `build-provider-language-server` show the two
forms of a build provider, and `fixtures/build-systems/build-plans.json` is the golden list
of plans and decoded outputs every host gets from them.

A build system needs `buildSystems: 0` in `requires` (`1` with [command test discovery](#test-discovery)),
the `process.build` permission,
and the activation event `onBuildSystem:<id>`. IDs of build systems, tasks,
and run entries start with a lowercase letter and use lowercase letters,
digits, and hyphens. Option IDs are camelCase like setting IDs. Paths in a
declaration are relative, use `/`, and stay inside their base directory
(`plugin.path.invalid` otherwise).

| Field | Meaning |
| --- | --- |
| `detection` | `markers` are file names; a directory holding one is a candidate root. Core searches at most 6 levels below the workspace root and skips the folders hidden by default (Core's own and the names enabled plugins declare, see `layout`), plus directories Git ignores: the rules come from the `.gitignore` files inside the workspace and the `info/exclude` of each repository whose root lies in it, not from directories above the workspace root, `core.excludesFile` or the index, so a tracked manifest below an ignored directory is not a candidate. Detection also skips the workspace's ignored paths, a Build option the user edits (`.gitignore` patterns stored in the team or machine-local Build options): by default every directory whose name starts with a dot, such as `.claude/worktrees`, and the user can list more or bring one back with `!`. Optional `detection.ignoredPaths` lists up to 256 ordered `.gitignore` directory patterns of up to 1024 UTF-8 bytes each for this system only. It uses the same syntax as Build ignored paths and matches paths relative to the workspace root, which is whatever folder the user opens: a pattern with no `/` before its end, such as `snapshots/`, matches at any depth, while one with a `/` before its end, such as `/snapshots/` or `examples/*/`, matches only from the workspace root (write `**/examples/*/` for any depth), so prefer the unanchored form for plugin defaults. The editor schema checks the entry shape; its `maxLength` counts characters, not UTF-8 bytes. Core compiles each glob and measures its UTF-8 bytes when it validates the manifest and rejects the whole manifest with `plugin.manifest.invalid` at `buildSystems[<i>].detection.ignoredPaths[<j>]`, so load the plugin in a host before publishing. A candidate is dropped when it or a directory between it and the workspace root is ignored; excluded ancestors exclude their descendants, so under `outermost` nesting a marker below an ignored root does not become an instance. At each of those directories a matching workspace rule decides first: the user brings back a directory a plugin ignores by adding `!<directory>/` to the workspace's ignored paths, keeping `.*` there to go on skipping dot directories. The workspace root itself remains eligible. `build.detect` returns the lists in effect as `detection.pluginIgnoredPaths`, which hosts show apart from the editable workspace patterns; when another plugin's declaration of the same ID wins, this list neither applies nor appears. These defaults do not affect visibility, indexing, search or other systems. This is an addition within `buildSystems` 0. Older hosts reject manifests that use the field, so release a plugin that uses it only for a host that includes it. `nesting: "outermost"` folds deeper candidates into the outer instance (Gradle builds, Maven reactors); `"separate"` (default) keeps each (Cargo packages). `priority` (0–100, default 50) decides between plugins declaring the same ID; ties go to the smaller plugin ID. |
| `invocation` | `executables` in preference order: `projectFile` (a wrapper inside the root, with `requires` files; always runs project code), `environment` (a path below a variable listed in `environmentInputs`), `command` (a bare name found on `PATH`), `runtime` (a declared runtime dependency itself). `platforms` limits a candidate. `globalArguments` precede every command. `version` probes the executable with literal `arguments` and a `pattern` whose first group is the version; `minimumVersion` needs a probe. |
| `runtimeDependencies` | Core knows no runtime by name; `node` and `go` follow the same rules as any other ID. A runtime without `executables` names the [tool definition](toolchains/README.md) with the same ID, so its `id` must be a valid tool-definition ID and it declares only `minimumVersion`: `build.invocationPlan` returns it with `version: null` and the single candidate `{ "kind": "toolchain", "toolchainID": <id>, "root": <root> }`, whose resolution checks `minimumVersion`, and `build.checkToolVersion` for it is `plugin.build.unavailable` because Core reads no version. Any other runtime describes its own `executables` and `version` probe, so the runtime list is open; a runtime whose only candidate is a `toolchain` candidate may omit the probe, since the definition checks the version. |
| `options` | Build dimensions the user chooses: `boolean`, `singleSelect`, `multiSelect`, `text`, `file`, `directory`. Each contributes `arguments` and `environment` (with `${value}`) when it has a value. Choices are declared, come from the model (`choicesFromModel`, with optional `optionDefaults` for choices the tool activates when unset), or are free (`allowCustom`). A `text`, `file` or `directory` option may also get the value the tool uses while it is unset from the model's `optionDefaults` (Maven's user settings file, its local repository); `build.resolveOptions` returns it as `implicitValue` for display only, and it contributes no argument. `description` (1-512 characters) says what the option does, for the host's info icon; `displayName`, `description` and choice titles are translated through the `buildOptions` part of a [translation file](#translations); a `multiSelect` option may set `excludePrefix` (or report `optionExcludePrefixes` in `litheBuildModel`) so unchecking a default choice passes `<prefix><choice>`. |
| `provider` | The process that answers model and dependency requests when no command prints them; see [Build providers](#build-providers). |
| `model` | `static` (a `toml` file read during detection, no process), `command` (a command whose output Core decodes; it states `executesProjectCode` and `mayUseNetwork`), or `provider`. |
| `tasks` | The task catalog. `scopes` say what a task runs on (`workspace`, `project`, `target`); `targetTags` restrict targets; `requiresUserArguments` makes the host ask for arguments. A `fromModel` task is the template for tasks the model lists. |
| `run` | Run entries from model targets (`fromTargets.tags`, with `arguments`) or model tasks (`fromTasks`, reusing the template task's arguments). |
| `runConfigurationTypes` | Kinds of run configuration the user creates in the Run/Debug Configurations dialog, from declared fields and a command line; see [Run configuration types](#run-configuration-types). |
| `beforeLaunchTasks` | Kinds of step a configuration's Before Launch list runs first, declared like run configuration types; see [Before-launch tasks](#before-launch-tasks). |
| `test` | How tests run: `scopes`, `targetTags`, the `filters` (`suite`, `case`) it can select, and `results` (`junitXml` or `litheTestResults` report globs relative to the project). [Test discovery](#test-discovery) is opt-in. A workspace run reads the globs under the root and every model project. A requested filter must reach the command line through a template whose conditions hold; a `case` guarded by `suiteSelected` therefore needs its suite. |
| `diagnostics` | `lineMatcher` patterns with capture-group numbers, or `litheDiagnostics` lines. |
| `dependencies` | A command (with `scopes`) whose output Core decodes, as a flat list through a `map` or as a tree from `litheDependencies`; or `provider` (with `scopes`, `workspace` and `project` only). |
| `sync` | Files whose change makes the model stale, relative to the root and to each project. |
| `layout` | `excluded` directories relative to each project, added to every project as `excluded` content roots. `hiddenDirectoryNames` (at most 32) are folder names, such as dependency, cache and build output folders, that every workspace hides at any depth while the plugin is enabled: the project tree, search, file events, Local History, run discovery, build detection and VCS and Git repository discovery skip them. Each name is one path component compared ignoring ASCII case, never a glob: it is not `.` or `..`, has no surrounding whitespace, `/`, `\`, `*`, `?`, `[`, `]` or control character, and does not start with `!` (`plugin.path.invalid` otherwise). Search Everywhere still lists their file names when the host asks for generated file names. Users turn a name off with a `!name` hidden-file pattern, as for Core's own folders. |

An option may declare `scope: "instance"`.
Omitted scope (or `"workspace"`) keeps workspace/build-system storage. Instance
values are independently persisted by normalized detected root: changing or
resetting `a` cannot change `b`, even when both accept the same choices. Explicit
`false`, `""`, and `[]` remain stored user values. The host merges only the
matching scope before detection, static run generation, model/dependency/task
requests, synchronization fingerprints, and language import. Instance data cannot
override workspace options, and workspace values cannot silently override an
instance option. When an existing option moves to instance scope, the host copies its shared value
to each detected or previously stored root, preserving explicit instance values
and empty markers. It removes the shared representation only after readback, then
redetects static models. Failure retains the source and blocks publishing defaults
until retry; scope is not a fallback chain. See `fixtures/build-systems/build-instance-options.plugin.json`.

### Presentation

Each enabled build system gets a tool window of its own, titled with its
`displayName`; `icon` (a [UI icon](#ui-icons)) is its activity-bar
icon. As for every tool window, the host owns the shell: dock, order,
visibility, layout, and lifecycle. The host draws the window body from the
model, and three optional fields tell it where an entry goes. None of them
changes a plan.

- `options[].presentation: "toolbar"` puts a boolean option on the window's
  toolbar as a toggle, for offline mode or skipping tests; it needs an
  `icon`. `"tree"` shows a multiSelect option as a checklist node at the top
  of the tree (Maven profiles). Without `presentation` the option appears only
  in the option list. An icon on an option that is not `toolbar` is
  `plugin.manifest.invalid`.
- `tasks[].category` lists 1–4 headings, outermost first, that file the task
  in its project (`["Lifecycle"]`). Without it the host files the task by
  `group`. On a `fromModel` template it is the default for the tasks the
  model lists.
- A model task in a `litheBuildModel` document can carry its own `category`,
  an array of strings. Core trims the headings. A category that is deeper
  than four headings or has an empty heading falls back to the template's, so
  a tool that reports a bad heading still has its task filed.

Core lays out the window's tree from the model, the same way for every build
tool (`build.modelTree` in the
[Rust Core API](../../../../rust/contracts/rust-core-api.md#build-systems)):

- Each `options[]` entry with `presentation: "tree"` that currently offers at
  least one choice appears at the top of `nodes` as an `option` checklist node
  with `optionChoice` children (`checked`, `defaultActive`).
- Projects nest by `parentID`. A project with no parent in the model, or one
  whose parent chain loops back to itself, becomes a root.
- Each project lists, in this order, its tasks in their folders, a
  dependencies node when `dependencies.scopes` contains `project`, a targets
  node whose targets carry their target-scoped tasks (filtered by
  `targetTags`), and its child projects.
- A declared task with a `project` scope appears in every project. A task with
  only a `workspace` scope, or one that `requiresUserArguments`, appears once,
  beside the root projects; so do workspace dependencies and discovered
  tests. When the model has no projects, every `workspace` task appears there.
- When the model has a single root project, that project's contents become
  the build system's own, and its tasks still run on the root project. Guard
  project-only arguments with `nestedProjectSelected` so running them on the
  root builds everything.
- A filter keeps each matching node whole, together with the projects and
  folders on the way to it.

A host that draws build-system windows gives each detected build system its own tool window and uses
these presentation fields. The host-drawn windows share Build Output, docking,
layout restoration, activation, and lifecycle with other workbench contributions.

### Templates

Arguments are template strings, or `{ "value": …, "when": condition }` with
one condition or a list that must all hold: `projectSelected`,
`nestedProjectSelected` (a project other than the root one), `targetSelected`,
`suiteSelected`, `caseSelected`, and their `no…` opposites.

| Variable | Available in |
| --- | --- |
| `${root}` | every list |
| `${project.name}`, `${project.path}` (relative to the root), `${project.property:<key>}` | lists with a project scope; guard with `projectSelected` when the project may be absent |
| `${target.name}`, `${target.property:<key>}` | target-scoped tasks, tests, and target run entries; guard with `targetSelected` when the target may be absent |
| `${task.name}`, `${task.property:<key>}` | `fromModel` tasks |
| `${test.suite}`, `${test.case}`, `${test.case:regex}` (regex-escaped) | `test.arguments`, guarded by `suiteSelected` / `caseSelected` |
| `${optionArguments}`, `${optionArguments:<id>}` | every command list; a whole argument that expands to all options, or one option |
| `${userArguments}` | tasks, tests and run configuration types; a whole argument. A task with `requiresUserArguments` must pass it |
| `${pluginDir}`, `${workspaceStateDir}`, `${outputFile}` | model and dependency commands; `${outputFile}` exactly when `output` is `outputFile` |
| `${value}` | option `arguments` and `environment`, and the `arguments` of a run configuration field |
| `${field:<id>}` | the `arguments` of a [run configuration type](#run-configuration-types); a whole argument that expands to one field's arguments |

Each option's arguments are emitted once per command line: reference them
either in `globalArguments` or in the command's list, and only once within a
list, except under opposite conditions. An option that no list references
contributes nothing. Unknown, misplaced, unguarded, or repeated variables are
`plugin.template.invalid`.

### Workspace trust

Loading, building, testing or running a project can run code from it: build
scripts, build-tool extensions and plugins, and the program itself. The user
decides once per workspace, as in IntelliJ IDEA: the host asks when a workspace
opens whose trust is unknown, and the user trusts it (optionally with every
project in its parent folder) or keeps it in safe mode. Core stores the
decision in the machine-local toolchain catalog and reports it as
`projectCodeAllowed`; the host passes that value with every build plan request.

In a workspace the user has not trusted, Core refuses with
`plugin.build.untrustedWorkspace` every plan that would run project code:

- every task, test, run configuration, before-launch task, run preparation and
  debug preparation, since they run the project;
- a `command` model or dependency source that declares
  `executesProjectCode: true`;
- a request to a build provider that declares `executesProjectCode: true`.

A `command` model or dependency source that declares
`executesProjectCode: false` loads in safe mode, so declare `false` only for a
command that never runs build scripts or other project code. A `static` model
needs no process. In safe mode the host leaves automatic loads undone and asks
the user to trust the workspace before an action the user starts.

Processes that start without a user action follow the same decision. The host
passes `projectCodeAllowed` with every
[launch plan request](#process-start), and in an untrusted workspace Core
refuses with `plugin.launch.untrustedWorkspace`:

- a language server, unless it declares `executesProjectCode: false`
  (`languageServers` 1); a server that imports the build or loads project-local
  plugins keeps the default;
- a build provider with a process of its own that declares
  `executesProjectCode: true`; a provider that shares a language server
  follows that server's declaration;
- every VCS provider, since a VCS client reads the repository's own
  configuration, which can name programs to run (hooks, filters, extensions).

`plugins.languageServers.decodeLaunch` checks the same rule again, so an answer
that arrives after the user revoked trust starts nothing. A plugin backend that
starts programs itself reads the decision as `trusted` of the
[workspace context](#workspace-contexts-and-capability-discovery). The host does not
start these processes in safe mode, shows that the project is in safe mode
where they would have appeared, and starts them once the user trusts the
workspace.

### Model and outputs

A model or dependency command prints to `stdout` (default) or to the
host-allocated `${outputFile}`. Its decoder is `jsonStream`
(whitespace-separated JSON values such as NDJSON or `go list -json`, decoded
as an array; a single document becomes a one-element array) or a canonical
format that needs no `map`. A static model file is `toml`.

A `map` only selects values. A model map turns a decoded document into
projects, each with its targets and content roots, and into option values; a
dependency map turns it into a flat list. Rules select elements with `each`,
filter them with `where` predicates (`{ "pointer", "equals" | "exists" }`),
apply only as a `fallback` or `whenFile` a file exists, and read fields with
selectors: `""` (the element), `@key` (its key), `/a/b` (relative to the
element), `$/a/b` (from the document root), `*` (each item). A field is a
selector, `{ "from", "transform": "lastSegment" }`, or a literal
`{ "value": "src" }`. Target `tags` are a literal list, and a project's
parent is the deepest project containing it. Paths are relative to the root
or absolute inside the workspace; anything else is dropped. A target `fallback` is
skipped only when a non-fallback target rule with an overlapping tag already
produced a target, so an explicit binary suppresses an implicit `src/main.rs`
target while explicit test or example targets do not.

Whatever a map cannot express is the plugin's own work: other file formats,
tasks read from the tool, explicit parent links, tags computed from values,
and dependency trees. The plugin's command (a script under `${pluginDir}`,
or the tool itself with a plugin-supplied init script, as Gradle does) prints
`litheBuildModel` or `litheDependencies`, or a
[build provider](#build-providers) answers. Unlike a static file, a command
runs only when the host starts it on request. The map does not grow into a
transformation language: a rule is added only when
real plugins need it and it cannot reasonably live in the plugin.

Canonical formats let a plugin's own script print the shape Core expects:

| Format | Shape |
| --- | --- |
| `litheBuildModel` | `{ "format": "litheBuildModel", "version": 0, "projects", "targets", "tasks", "contentRoots", "optionValues", "optionDefaults"?, "optionExcludePrefixes"?, "optionActiveChoices"? }` with the model's field names; `tasks[].category` is an array of headings |
| `litheTestResults` | `{ "format": "litheTestResults", "version": 0, "tests": [{ "suite", "case", "status", "message"?, "durationMillis"?, "path"?, "line"? }] }` |
| `litheDependencies` | `{ "format": "litheDependencies", "version": 0, "dependencies": [{ "name", "group"?, "version"?, "scope"?, "properties"?, "children" }] }` |
| `litheDiagnostics` | output lines `{ "lithe": "diagnostic", "path", "line", "column"?, "severity"?, "message" }` |

A canonical model can report `optionActiveChoices: { <optionID>: [...] }` for
model-backed multi-select options. List the values the tool actually activated
for this invocation, including values activated outside the IDE's saved
options. Use an empty array if the tool reports that none are active. Omit the
entry when the tool cannot observe the active set. Report baseline defaults in
`optionDefaults`; Core restricts both sets to the available `optionValues` and
ties the observed set to the option fingerprint of the model load. For a
`text`, `file` or `directory` option, `optionDefaults: { <optionID>: [value] }`
is the value the tool uses while the option is unset; Core keeps the first
value and passes nothing for it.

Unknown fields in canonical documents are ignored, so a script may add fields
without a new version. Output that does not fit its decoder is `plugin.build.invalidOutput`.

### Provider task execution

A task with `source: "provider"` is answered by the plugin's [build provider](#build-providers).
It keeps the ordinary task ID, scopes, target tags and model selection, but
`arguments` must be `[]` and `execution` must be `task`. Application/service
launch and test discovery are separate capabilities. Provider model-task
templates cannot be referenced by `run[].fromTasks`; they need a typed Run
capability rather than an empty command plan. A provider task never
falls back to a host command or a plugin-private function. Command tasks
retain their current shape and omit `source`.

`build.taskPlan` returns a `provider` request instead of argv for this source.
`lithe/build/execute` receives the effective `buildSystemID`, workspace-relative
`root`, `options`, `optionArguments`, option `environment`, `task` declaration ID,
bounded `userArguments`, and optional `project`, `target`, `modelTask` selections
(`name`, workspace-relative `path`, `tags`, `properties`). Scope/path validation
is identical to command tasks. The provider owns build semantics; options
are not a second host-generated command. As with model/dependency requests,
the host may add `tool: { executable: <resolved absolute path> }` from the
same invocation resolver; explicit invalid tool/runtime selection is a failure,
never permission for independent discovery. It must reject stale project facts
rather than guess a target.

The host offers the `litheBuild` versions it implements, `[0, 1]` today: the
protocol's version is a version of `buildProviders`, and the provider answers
the newest one it speaks, such as `{ "version": 1 }`. Version 1 adds
`lithe/build/runEntrypoints` (see [Run entrypoints](#run-entrypoints-buildproviders-1))
and changes nothing of version 0. Unsupported negotiation fails explicitly. Task execution and
its progress notification belong to this protocol with `lithe/build/model` and
`lithe/build/dependencies`.

Core sets `params.operationID` to the unique JSON-RPC request ID (as a string);
callers cannot choose it. `lithe/build/progress` notifications echo that ID and
may include `message` (up to 4 KiB UTF-8), integer `percentage` (0–100), and
`output` (up to 64 KiB UTF-8 per notification). Malformed reports and reports
for ended, cancelled, timed-out or other requests are dropped. Core maps the
wire ID back to the host operation ID; reused host IDs cannot accept old
progress. No plugin-function negotiation is needed.

The reply is `{ "exitCode": <signed 32-bit integer>, "output": <string> }`.
`output` is the complete bounded diagnostic text (at most 32 MiB UTF-8),
including text streamed in progress; the host displays progress output and
uses final output for the existing diagnostic decoder without duplicating it
in the console. Nonzero exit codes are completed tool failures, not protocol
errors. Malformed replies end with `plugin.build.invalidResult`; JSON-RPC
errors end with `plugin.build.failed`. Timeout and cancellation use the
existing request codes and `$/cancelRequest`. Request completion occurs once;
late replies/progress do not revive it.

The host binds each call to the plugin package, build-system/workspace
session, current run, effective option fingerprint and watched configuration revision.
Settings, package replacement, disable, workspace close/reopen, cancellation
and backend failure invalidate or stop the owning operation. The existing
Provider session owns children and writable workspace state; no page,
additional runtime, directory or cross-plugin private cache is required.
Only public typed results may cross domain boundaries.

Canonical examples: `fixtures/build-providers/build-provider-execution.plugin.json` and
`fixtures/build-providers/build-execution-protocol.json`.

### Provider test execution

A build system's `test` may declare `source: "provider"`. It keeps the existing scopes, target tags and
supported filters, but `arguments` must be `[]`. It requires a plugin-owned
Provider process; `results` may be omitted or use `junitXml`/`litheTestResults`
reports: the plugin owns test execution and report production, and the host
reuses the existing report decoder.

`build.testPlan` returns `provider: { method: "lithe/build/test", params }`
and the usual `results` metadata instead of argv. The effective
`buildSystemID`, `root`, `options`, `optionArguments`, `environment`, bounded
`userArguments`, optional `project`/`target`, and optional `suite`/`case` are
typed fields. A case filter does not require a suite when the provider
supports it; providers must reject selectors they cannot honor rather than
widening the test run. Paths, scopes and declared filters are validated before
the request is sent. The host's report project list only resolves report globs;
it is not a second backend project model.

A provider receives `lithe/build/test` only for a `test` that declares `source: "provider"`. Tests use the same Core-assigned operation identity,
`lithe/build/progress`, tool hint, bounded `{ exitCode, output }` result,
timeout, cancellation and late-result rules as task execution. Reports are
read after execution using the existing freshness, path and size checks.
Workspace-wide reports still require a current project model when the build
system has one. Configuration validity is retained through diagnostic and
report decoding; late results cannot update a changed workspace/configuration.

No new resource/cache location is introduced.
Canonical examples: `fixtures/build-providers/build-provider-tests.plugin.json` and
`fixtures/build-providers/build-test-protocol.json`.

#### Test discovery

A build system can discover exact test selectors for the native test tree. Both
sources require the `suite` and `case` filters and discover the whole instance.

- **Command.** A plugin that declares `requires.buildSystems: 1` may set
  `test.discoveryCommand: { arguments, executesProjectCode, mayUseNetwork }`.
  The command uses the existing `process.build` permission, build tool selection,
  global arguments, effective options and build-instance working directory.
  Use `${outputFile}` in the discovery arguments to tell the tool where to write
  the document. The same template family as a command model also allows
  `${pluginDir}`, `${workspaceStateDir}`, root and option arguments. The host
  supplies a fresh absolute file path in its writable workspace state and
  deletes it when the attempt ends. The command must exit successfully before
  the host decodes its file. The two effect flags are required and become part
  of install review and the plan. Discovery runs on request, with a deadline
  and process-tree cancellation. The test run itself uses the separately
  declared `test.source` and existing argument or provider contract.
- **Provider.** Provider tests may declare `test.discovery: true`, using the
  existing `buildProviders` protocol. `build.testDiscoveryPlan` returns
  `lithe/build/discoverTests` with the effective options and optional
  `refresh` and `tool` hints. The provider sends the document as an inline
  result under the existing bounded request and cancellation lifecycle,
  without execution progress.

Enable one source. Project selection is refused for both. `outputFile` is
required for command plans and refused for provider plans. The command writes
and the provider returns `{ "format": "litheTestDiscovery", "version": 0,
"tests": [{ "suite", "case", "project"?, "target"? }] }`. Project and target
are the usual typed selections with workspace-relative paths. There may be at
most 10,000 items and 32 MiB UTF-8 JSON. Unknown document/item fields are
ignored; malformed selectors, invalid paths/scopes, unsupported versions and
oversized lists reject the entire result with `plugin.build.invalidOutput`.
An empty array is a successful discovery with no tests.

The host passes the original plan configuration and either the same
`outputFile` (command) or inline `result` (provider) to
`build.decodeTestDiscovery`. Core validates every selector through the same
test-plan rules, deterministically orders the list, collapses exact duplicates,
and derives an opaque `id` including project/target identity. Equal suite/case
names in sibling modules therefore remain distinct. The returned `discovery`
contains `tests: [{ id, suite, case, project?, target? }]`. No source parsing,
framework detection, or second project graph occurs in the host/Core.

Native discovery starts only on a user action and is independent of plugin
pages. A provider request reuses the workspace Provider. Source edits,
configuration changes, package changes and workspace teardown revoke cached
selectors and in-flight discovery. Before running a selected item, the host
revalidates its ID against the current list and plans the exact selectors with
`build.testPlan`. The selected command or provider must reject a selector
whose facts have become stale externally. The host records a terminal
`lithe/build/discoverTests` operation for each command attempt, following the
existing [declarative logging rules](#structured-plugin-diagnostics).

Canonical examples are
[`build-command-test-discovery.plugin.json`](fixtures/build-systems/build-command-test-discovery.plugin.json),
[command output](fixtures/build-systems/build-command-test-discovery.json)
and [the provider result](fixtures/build-providers/build-test-discovery.json).

### Provider run preparation

A run declaration may use `source: "provider"`. It uses `fromTargets.tags`,
which is required; `fromTasks`, nonempty `arguments`, and extension templates
are refused. The optional `name` is a literal display name, and `execution` is
`application` (default), `service` or `task`. `workingDirectory` is supplied by
the prepared result; the declaration's command-source default has no effect.
These declarations never generate empty command-based persisted Run entries.

`build.prepareRunPlan` validates a selected `run` declaration ID, required
`project` and `target` selections, effective options, and bounded
`userArguments`. It returns a provider request for `lithe/build/prepareRun`,
with the common instance fields, options/option arguments/environment,
`run`, `project`, `target`, and `userArguments`. An output file is refused.
The host may add the resolved build tool hint. The provider owns upstream
synchronization, build, classpath and launch facts; Core does not reconstruct
those facts from source files or build configuration.

Preparation shares the Core-assigned wire `operationID`, progress,
timeout, cancellation and stale-result handling of execution. It ends when
preparation finishes; the application is a separate host-owned process.
A JSON-RPC error aborts preparation and cannot launch an application. It retains
the common LSP `serverError` category; it is not an execution exit-code result
and does not forward a private-function `pluginErrorCode`.

The successful result is a portable launch plan:

```json
{
  "executable": { "kind": "toolchain", "value": "project-jdk" },
  "arguments": ["-cp", "classes", "example.Main"],
  "workingDirectory": "app",
  "environment": {}
}
```

The executable is either a host toolchain identifier (`toolchain`) or a bare
command resolved by the host (`command`); absolute paths and shell command
strings are refused. Arguments are separate strings, at most 1,024 entries
and 64 KiB UTF-8 each, without NUL. The environment has at most 64 entries;
keys match `[A-Za-z_][A-Za-z0-9_]*` with at most 128 bytes, values are strings
of at most 64 KiB without NUL. The complete JSON is bounded at 32 MiB.
`workingDirectory` must be an existing workspace-relative directory inside
the selected instance, including after resolving filesystem aliases.

`outputEncoding` is optional: the character encoding the process writes to
stdout and stderr, for a provider that knows it, for example because it starts
the tool with a fixed output encoding. It is one of `utf-8`, `gbk`, `gb18030`,
`big5`, `shift-jis`, `euc-jp`, `euc-kr`, `windows-874`, `windows-1250` to
`windows-1258` and `koi8-r`, matched case-insensitively; the aliases `utf8`,
`cp936`, `cp950`, `shift_jis`, `sjis`, `cp932`, `eucjp`, `euckr`, `cp949`,
`cp874`, `cp1250` to `cp1258`, `iso-8859-1`, `latin1` (both `windows-1252`)
and `koi8r` are accepted, and the decoded plan carries the id. Any other
value, UTF-16 included, fails as `plugin.build.invalidOutput`. The host still
decodes each output line on its own: with the automatic console encoding
setting it tries the declared encoding first, then UTF-8, then GBK on Windows, and a fixed encoding the user chose overrides the
declaration. Leave it out when unsure; automatic decoding uses UTF-8 everywhere and falls back to GBK on Windows.

Unknown fields are ignored. The host calls `build.decodeRunPreparation`
with its workspace root, instance root and raw result; any malformed plan
fails as `plugin.build.invalidOutput` before executable resolution.

#### Typed run options and service/task preparation

The same `lithe/build/prepareRun` method carries typed launch options. A
provider run may declare `execution: "service"` or `"task"`; it uses
`fromTargets.tags`, never host command or extension templates. Preparation ends
before the host starts the process; the host owns stdout/stderr, process
identity, Stop and cleanup. A provider does not own background services.

The optional `launchOptions` object contains required `execution`
(`application`, `service` or `task`), `runtimeArguments` and `arguments`
(string arrays), and `environment` (a string map). Optional `entrypoint` is an
opaque nonempty string of at most 4,096 UTF-8 bytes without NUL; the owning
provider validates its meaning. Optional `workingDirectory` is a nonempty
workspace-relative directory, `.` allowed, without backslashes, absolute
paths, empty components or `..`. Unknown option fields are refused. Argument
and environment bounds match the launch result above, including empty argv
values. Options describe resolved user choices; providers must preserve
argument boundaries and cannot silently ignore unsupported choices.

`execution` must match the run declaration (default `application`). Service
and task preparation require `launchOptions`; application preparation without
it uses the declaration's defaults. Both SDKs reject malformed options before
invoking a handler.
Build options, resolved tool hints and native settings remain their existing
sources; launch options do not create a second profile or tool configuration.

The host supplies `workspaceRoot` to `build.prepareRunPlan` when options contain
an explicit working directory. Core validates it against the canonical workspace,
including aliases, before preparation. The host passes the same options to
`build.decodeRunPreparation`; the result must use exactly that directory.
Only this explicit override may lie outside the selected instance. Without
an override the original instance containment rule still applies. Other
launch result validation and cancellation/stale-result behavior are unchanged.
Canonical fixtures: `fixtures/build-providers/build-provider-run-options.plugin.json` and
`fixtures/build-providers/build-run-options.json`.

#### Provider run editor

An optional `buildSystems[].run[].editor` describes the native editor and the
group of a `source: "provider"` run. It adds no command or executable
capability. Without an editor the generic form and build system group apply.

- `displayName` is required. An optional `icon` uses the same package icon
  format as a run configuration type. The target keeps its own name and ID.
- `entrypointTitle` and `runtimeArgumentsTitle` label the existing launch
  options. A provider can leave `entrypointTitle` out to keep an opaque
  entrypoint out of the text form. Saving other fields preserves that value.
- `optionsTab` names a separate page for the build options and requires at
  least one declared option. Values and their precedence do not change.
  When this page is present, `configurationTab` can rename the first page.
  `configurationOptions` lists unique option IDs to keep on that first page
  in declaration order. The remaining options appear on `optionsTab` and
  at least one option must remain there. Both fields require `optionsTab`.
- Set `hideProgramArguments` to `true` for targets such as local servers
  that do not use program arguments. Only hide an empty field. Preserve
  existing arguments and let the user edit or clear them.
- `environmentFields` contains up to eight `{variable, displayName}` objects.
  Variable names follow the environment input rules and must be unique.
  A host may present each as a dedicated text input. Its value stays in
  `launchOptions.environment` under that exact key. Do not send two copies,
  interpolate the input or use it as a command. Display the key with the
  field so users know which value changes.
- All labels use the build display name limits. To translate them use
  `buildRunEditors.<systemID>.<runID>` in `l10n/<language>.json`. Supply
  the title fields directly and key `environmentFields` by variable.
  `build.localizeOptions` checks both sections together. A missing field,
  unknown variable or invalid label rejects that file with the existing
  `plugin.build.invalidLocalization` diagnostic. The installed contributions
  catalog returns validated `editor` data on the run. The ordinary launch,
  permission, logging and cancellation contracts apply unchanged.

See `fixtures/build-providers/build-provider-editor.json`.

#### Run entrypoints (`buildProviders` 1)

A provider run may declare `entrypoints: true` instead of `fromTargets`. It is
an application that starts an entrypoint the provider names, such as a class
with a `main` method, in one of its projects. It requires `source: "provider"`
and `buildProviders` 1 in `requires`; `fromTargets`, `fromTasks`, `arguments`,
`extension`, a native `debug.adapter`, and a `service` or `task` execution
are refused. A registry `debug.configurationType` requires `buildSystems` 2.
It applies to no target, so the host never lists it per target: the user starts
it from a source file.

`build.runEntrypointsPlan` takes the common plan fields, optional `refresh`
and `tool`, and `file`, a workspace-relative file inside the instance root.
`project` and an output file are refused. It returns a request for
`lithe/build/runEntrypoints` whose params carry `file` beside the effective
options. The method uses the bounded request lifecycle of
`lithe/build/discoverTests`, without execution progress. The provider reads the
file and answers:

```json
{"format":"litheRunEntrypoints","version":0,"entrypoints":[
  {"run":"main","name":"Tool","entrypoint":"example.Tool",
   "project":{"name":"app","path":"app"}}]}
```

`run` names an entrypoint run, `name` is the display name (1–256 bytes, no
control characters), `entrypoint` is the opaque `launchOptions.entrypoint`
(1–4,096 bytes, no NUL), and `project` is a typed selection with a
workspace-relative path inside the instance. There are at most 64 entries,
in the provider's order, most relevant first. An empty list means the file
holds no entrypoint. The host passes the answer to `build.decodeRunEntrypoints`
with the plan's configuration; Core returns `entrypoints` without exact
duplicates and refuses a malformed answer whole with
`plugin.build.invalidOutput`.

The host saves an answer as an ordinary provider run reference with an empty
`targetID` and `extensions.build-run.entrypoint`, then prepares it with
`build.prepareRunPlan`: an entrypoint run takes `project`, no `target`, and
requires `launchOptions.entrypoint`; a target run still requires its target.
The provider receives `lithe/build/prepareRun` without `target`. Canonical
fixtures: `fixtures/build-providers/build-provider-run-entrypoints.plugin.json`
and `fixtures/build-providers/build-run-entrypoints.json`.

#### Registry connection debugging

A provider service run may declare `debug: {"configurationType":"example"}`.
With `buildSystems` 2, a provider application (including an entrypoint run)
may make the same declaration. Saved application configurations keep
`execution: "application"` for Run and Debug. Debug sends the existing
connection fields in `launchOptions.debug`, with no change to the
negotiated `litheBuild` version. The declaration names a public DebugAdapter Registry
alias, not another plugin's private language server or a local adapter ID.
The host selects one currently enabled adapter advertising the type and `attach`,
respecting an explicit qualified adapter selection. Missing or ambiguous entries
fail before starting the provider process. It sends:

```json
{"debug":{"adapterID":"dev.example/debug","configurationType":"example",
  "target":{"kind":"connection","host":"127.0.0.1","port":51235}}}
```

These are the exact three debug fields and three target fields. The host owns
the port (integer 1–65535), process, readiness and cleanup. Explicit null, unknown
fields, remote hosts and task execution are rejected. The type must
match the selected run declaration. The provider uses its
upstream engine to suspend the debuggee until attachment; it owns runtime-specific
flags and fails if it cannot honor the request. It returns the ordinary portable
Run process plan, without selecting an endpoint or returning DAP arguments.

The host retains the adapter's qualified identity, package and registry generation
through preparation, readiness and attach. Disable, replacement or stale input
revokes the operation and cleans its owned process. Adapter configuration is
produced by existing `debug.adapters.startArguments` with a `connection` target;
the selected registered adapter owns its transport. In particular,
`tcpLanguageServer` may refer only to a language server declared by that adapter's
own plugin. No built-in language debugger fallback is permitted.
This does not change same-package native `prepareDebug`.
Canonical fixture: `fixtures/build-providers/build-connection-debug-options.json`.

### Native debug preparation

A provider run may additionally declare `debug: {"adapter":"native"}`. `adapter` is a
local ID declared by this plugin; qualified cross-package references are refused.
The adapter must serve launch of executable targets, with bindings `program` ←
`target.path`, `cwd` ← `target.workingDirectory`, `args` ← `target.arguments`,
and `env` ← `target.environment`. These fields cannot be overridden by adapter
default arguments. It covers native executable launch only;
it does not accept attach endpoints, backend-selected adapters or arbitrary DAP JSON.

`build.prepareDebugPlan` validates the same selected run/project/target and
arguments as run preparation and returns `lithe/build/prepareDebug`. Progress, cancellation, timeouts, tool hints, workspace
ownership and JSON-RPC failure handling follow run preparation. A successful result
contains exactly these four fields:

```json
{"program":"app/bin/sample","arguments":["a b","x#y"],"workingDirectory":"app","environment":{}}
```

The provider owns synchronization/build before returning. `program` is an existing
workspace-relative regular file contained in the selected instance, including
canonical symlink resolution. Arguments, environment and directory retain run
preparation's size and containment limits. Unknown fields are refused here; there
is no adapter process, socket, shell, private function or DAP argument channel.
`build.decodeDebugPreparation` takes the selected `run` separately and returns
`preparation` with its validated `root`, declaration-owned `adapter`, and these
four fields. Missing, malformed and escaping targets fail before adapter startup.

The native host saves documents before preparation, retains model/configuration/
source/plugin identity through decode, and drops stale results. It checks executable
permissions and canonical containment again at handoff. `debug.adapters.startArguments`
binds the validated target facts; the existing Registry launches the adapter using
its own permissions and package process declaration. The launch configuration retains
`pluginID/adapterID` for routing and retry. Stopping preparation cancels only its
operation; the Debug host owns launched sessions and plugin withdrawal cleanup.
Saved Run configurations keep their existing selectors and prepare again for Debug.

Fixtures: [native declaration](fixtures/build-providers/build-provider-debug-preparation.plugin.json)
and [native result](fixtures/build-providers/build-debug-preparation.json). This does not provide
preparation through a language server, long-running services or cross-plugin collaboration.


The native Build tree re-resolves model IDs before preparation. Source/model,
option, settings, package and workspace changes revoke a pending preparation.
After validation the existing Run host resolves the executable and owns output,
stop, exit status, and argument-resource cleanup. Workspace teardown and plugin
disable stop the application by its exact host operation ID; an old owner
cannot stop a replacement process. The Run host can explicitly save a selector to the existing local Run v2 layer
as `provider: "build.provider"` with `extensions.build`. The reference contains
`pluginID`, `buildSystemID`, instance `root`, `run`, `projectID`, `targetID`, and
raw `userArguments`, never an executable, environment, or cached classpath.
Every restart re-resolves the enabled instance/model and sends a fresh preparation.
Missing plugins/targets/models fail explicitly; there is no command fallback.
Saving and running work before Run configurations are generated.
See `fixtures/build-providers/build-provider-run-preparation.plugin.json`
and `fixtures/build-providers/build-run-preparation.json`.

### Optional native configuration

An own-process provider may opt into `buildSystems[].configuration: {"source":"provider"}`.
Shared language-server providers cannot opt in.
`build.configurationPlan` uses the same selected instance/options/environment/tool
snapshot as model loading and emits `lithe/build/configuration`. It has no project,
output file, or mutation parameters. A provider that implements the method
advertises the server feature `litheBuildConfiguration: true`. Configuration reads are bounded requests
with the existing cancellation, timeout, workspace and package ownership.

`build.decodeConfiguration` validates `result` and returns `configuration`:
`{"format":"litheBuildConfiguration","version":0,"sources":[...]}`. There are at most
8 sources, each with a unique provider-owned `id`, `scope` (`installation`, `user`,
`workspace`), file `uri`, exact byte `revision` (`missing` or `sha256:` plus 64 lower-case
hex digits), `writable`, and up to 64 `fields`.
Installation sources are always read-only. Two scopes may alias one URI only when
both are read-only and have identical revision and fields. File URIs
cannot carry credentials, queries or fragments.

Each field contains `id`, `kind` (`text`, `file`, `directory`, `boolean`, `stringList`),
`value` (raw native value, or null for absent), `effectiveValue`, `effectiveSource`
(an upstream technical origin ID). IDs are opaque bindings interpreted by the
provider; there is no document-format, XPath, XML root or element binding in the
host contract. Fields cannot duplicate or expose credential/secret fields;
values and identifiers are bounded and kind-checked. Full native documents, secret
values, credential-bearing URLs and private keys must never enter this response,
logs or normal controls. Source discovery, interpolation, precedence and effective
values belong to the selected upstream engine; Core does not infer them.

The native host populates raw/inherited values, displays scope and target URI,
maintains drafts, and requires explicit Save. Opening, cancelling, losing focus
and leaving a page do not write native sources. Passive page reads refuse a
project-owned executable (such as a cold Wrapper), and cannot silently delegate
failed automatic tool discovery to the Provider. An explicit Read using project
tool action authorizes that tooling; explicit Save also owns its required read-back. The confirmed edit is
`{sourceID, revision, values:{<fieldID>:<new raw value or null>}}`; null removes only
that native override. Unchanged inherited values must not create overrides.

`build.configurationEditPlan` takes the same instance/tool/options context,
`snapshot`, confirmed `edits`, and a fresh, empty, **already existing** `outputFile`
inside the host's isolated workspace state. It validates the bounded field IDs,
types and revision, then plans `lithe/build/editConfiguration`.
The provider owns its native format and uses an upstream/mature reader/writer;
Maven XML, JSON and TOML do not add host format cases. The provider verifies the
source revision and writes replacement bytes only to that private staging file.
Open without CREATE or following a symlink, validate that it is the empty staging
file before writing, and never truncate another file. A cancelled operation cannot
recreate removed staging.
Preserve unrelated content, format-supported comments and secrets privately.

The reply is only `{format:"litheConfigurationEdit", version:0, sourceID,
revision, changed}`. `build.decodeConfigurationEdit` binds this receipt to the
same snapshot/draft and rejects extra fields. Full documents and private bytes
must never appear in RPC, UI, logs or model inputs. The native adapter validates
the staged bytes against the receipt SHA-256 before publication. A no-op creates
no source or native override. Providers never write the final source through
this workflow; publication remains the host's guarded atomic transaction.
The output uses the existing private outputs lifecycle, is never reusable across
worktrees, and is deleted on success, failure, cancellation, workspace/window
close and plugin revocation. A late backend may finish its already-open file
handle, but cannot resurrect a removed file. Installation resources stay read-only.

The platform adapter denies app/plugin installation roots, validates the selected
file and canonical target, preserves metadata and performs guarded atomic publication
against the original bytes. Before commit the operation must still own its workspace,
package, settings and monotonic option revision. Conflicts retain the draft. After
save the host invalidates build/test/language import facts and re-queries the owning
provider; read-back must identify the saved source and exact published revision.
A failed read-back is not a successful effective-value publication. Native probes,
output files and mutable provider caches live only in workspace/platform state and
are not cross-worktree reusable. Installed packages remain byte-for-byte unchanged.

Fixtures: [declaration](fixtures/build-providers/build-provider-configuration.plugin.json) and
[native facts](fixtures/build-providers/build-configuration.json).

### Optional read-only model inputs

A producer opts into `buildSystems[].modelSharing: { options: [<optionID>] }`.
Only normalized `projects`, `targets` and `contentRoots`, including their
ordinary public metadata, are published. Tasks, run entries, settings,
`optionValues`, process handles and private functions are excluded. The
options list names existing ordinary build options whose **effective values**
may be shared; omitted options stay private. A configuration fingerprint
identifies all effective options without publishing their values.

A consumer declares `modelInputs: [{ pluginID, buildSystemID }]`, requires
`buildModelInputs: 0` and `buildProviders: 0`, and owns a provider and model.
Slots are exact optional identities; Core sorts them by plugin ID and build
system ID and rejects duplicates. A producer cannot also consume
inputs, so consumers cannot recursively re-export a model.

The native host calls `build.resolveModelInputs` with the consumer manifest
and `{revision, sources: [{manifest, instances: [{buildSystemID, root, state,
model?, options?}]}]}`. Sources are enabled installed packages in the current
workspace activation, never identities supplied by another backend.
Input states are `ready`, `loading`, `stale`, or `failed`; only ready
instances include a complete normalized model. A truncated model becomes stale.
Core revalidates source manifests, ownership, shape and path containment and
returns `modelInputs: {version: 0, revision, inputs}`, where each input is:

```json
{
  "pluginID": "dev.example.source",
  "buildSystemID": "source",
  "state": "available",
  "instances": [{
    "root": "app",
    "state": "ready",
    "model": {"projects": [], "targets": [], "contentRoots": []},
    "configurationFingerprint": "<64 lowercase hex characters>",
    "options": {}
  }]
}
```

A missing, disabled, non-public or mismatched producer gives
`state: "unavailable", instances: []`. An installed public producer with no
detected instance is available with an empty list. A non-ready instance has
only `root` and `state`; no old model or options travel with it. Roots and
model paths remain workspace-relative, and instances are deterministically
ordered. There are at most 8 slots, 64 instances per source, 2,000 projects and
10,000 targets/content roots per instance, and 8 MiB of resolved JSON. The
revision is a nonnegative integer no larger than 9,007,199,254,740,991.

The host supplies this snapshot as the common plan request's optional
`modelInputs`. It is required exactly for a consumer with declared slots.
Every Provider plan copies it unchanged into `params.modelInputs`; Core
revalidates the snapshot and rejects extra fields or mismatched slots.
The running provider must have negotiated `litheBuild`; a session that has not
rejects an input-bearing request even for an existing method such as
`lithe/build/model`.

A revision belongs to one workspace activation. The host revokes consumer
model/dependency loads, discovery and in-flight execution/preparation when a
producer's model, options, watched configuration or package availability
changes. Revisions also detect changing an option away and back before a reply
arrives. Guard the result after decoding as well as after the RPC; do not
publish an old reply merely because cancellation was ignored. Already launched
applications retain their existing native ownership.

This facility never installs or activates a producer, invokes its private
functions, grants permissions, leases a process or resolves a package version.
There is no general plugin-dependency/export API. Backend authors must handle
unavailable and non-ready slots explicitly. Language integration remains
separate work. Shared fixtures:
`fixtures/build-systems/build-model-producer.plugin.json` and
`fixtures/build-systems/build-model-consumer.plugin.json`.

### Inline provider test reports

A provider test may declare `results: { "decoder": "provider" }`. Core adds
`testResults: true` to the test request. The reply includes
`testResults: { "format": "litheTestResults", "version": 0, "tests": [...] }`
next to `exitCode` and `output`. Ordinary execute replies may include the same
report when the task also ran tests. Missing required or malformed reports fail
explicitly; there is no host report-file fallback.

Each case has `suite`, `case`, `status` (`passed`, `failed`, `error`, `skipped`),
optional workspace-relative `project` and source `path`, one-based `line`,
`durationMillis`, `message`, and `invocations` (default 1). A report contains at
most 10,000 cases and 8 MiB UTF-8 JSON. Paths remain inside the selected build
root, durations are nonnegative safe integers, and messages are bounded. Core
validates and aggregates by project/suite/case, so identical names in distinct
projects remain distinct; it computes summary/success from the cases. Repeated
case durations are summed only if every invocation has a duration and the total
is a safe integer; otherwise the aggregate duration is omitted.

An optional `coverage: [{ "project": "module", "suite"?: "Suite", "case"?: "method" }]`
records completed scopes. A missing case covers the entire suite; a missing suite
covers the project (and forbids case). Scopes use canonical workspace-relative
projects inside the instance root, at most 10,000 entries, and bounded nonempty
suite/case names. Core sorts and deduplicates them. Hosts may replace old outcomes
within those scopes; without coverage they replace only the returned exact cases.
Providers must not claim a complete suite when upstream filters or interruption
could have limited execution. Opaque selectors are never parsed by hosts to infer
coverage.

The provider owns report discovery, freshness and upstream format semantics.
It must preserve reports from failing executions and reject unreadable/oversized
reports instead of returning empty success. The host passes the reply to
`build.decodeTestResults` as `request.result` with the same run/configuration
identity, checks ownership again after decode, and only presents the result.
Cancellation or configuration changes revoke late reports just like late output.
The report is operation state in a platform-provided writable directory, never
installed package state or a cross-worktree cache. Fixture:
`fixtures/build-providers/build-provider-reports.plugin.json`.

### Opaque semantic test selectors

Provider test declarations may advertise `selectorKinds`, up to 16 distinct public
namespace identifiers (120 bytes each). A test
request may then carry `selectorKind` and `selectors` instead of `suite`/`case`.
The namespace must be declared; at most 64 nonempty, control-free UTF-8 values of
4096 bytes each are allowed. An empty list explicitly selects all tests within the
request's normal project/workspace scope. Values remain opaque to the host and
Core: only the owning language engine supplies semantic identities and the build
backend translates them into its upstream runner's selection syntax. Providers
must reject identities they cannot represent exactly, rather than widen execution.

Ignoring a filter is unsafe, so Core rejects these fields before dispatch
unless the test declares the namespace. The operation identity, source/model
and configuration validity, cancellation, progress, and inline report rules
still apply. The shared example is `fixtures/build-providers/build-provider-selectors.plugin.json`.

### Declarative project preparation

A project task may declare `preparation: { "purpose": "run", "sourceRoles":
["source", "generatedSource"] }`. Purpose is
an opaque workflow identifier; `run` identifies preparation before resolving a
language launch. Roles are the canonical model content-root kinds. A provider
can declare a different task for `testSource`/`generatedTestSource`, with any
private task IDs. Hosts never prescribe task names or infer a role from a file
extension, build descriptor, class name or missing model entry.

Bindings are unique by purpose/role within each build system. Preparation
requires a project-scoped task, task execution, no argument prompt, and no
`fromModel`. Empty, overlapping, duplicate or unknown roles are rejected.
Hosts select the deepest owning project and its deepest content root from the
current model, then require exactly one declared matching task. Missing or
ambiguous declarations fail; they do not fall back to a conventional task ID.
The selected ID travels through the existing execute plan and backend method.
Shared fixture:
`fixtures/build-providers/build-provider-preparation.plugin.json`.

The build backend owns filtering, custom resource directories, profiles and
reactor semantics. Hosts await successful completion, retain one operation
identity through cancellation/configuration changes, and only then resolve and
launch the program. Per-run option/tool overrides are ephemeral host inputs to the
existing validated plan; they never mutate saved build defaults or claim that
the persistent model reflects a different configuration.

### Run configuration types

#### Workspace applications

A plugin can offer an application in **Run/Debug Configurations → +** before
a build system has been detected. The
[workspace launch fixture](fixtures/run-configuration-types/workspace-launch.plugin.json)
declares one. Use top-level `runConfigurationTypes`, `requires.runConfigurationTypes: 0`,
a packaged backend, `backend.launch`, `run.start`, `workspace.metadata` and a `launcher.tool`
listed in `requiresTools`. The optional `launcher.languageID` names the plugin's
own language server. The host awaits readiness before calling either function.
`launcher.debugConfigurationType` requires `debug.start` and a compatible
connection debugger. The type's IDs and editor follow the field rules below.

An optional `launcher.runtimeVersionField` names a separate, always visible
text field without a default or `required`. The native host shows the project's
toolchain and the versions of `launcher.tool` it can verify locally. An empty
selection inherits the project choice. A saved override is an exact version
(up to 128 bytes, with no path separators, colons or control characters).
Core places it in `runtimeVersion` on the host plan and removes it from the
backend's `values`. A target picker cannot supply this field. Hosts must
resolve and verify the requested installation again at launch. If no match
is available, fail visibly and let the user choose another version. The
override applies only to this process and does not switch the language server,
build system or project toolchain.
No argument template is needed. Localize the names and fields under
`runConfigurationTypes["@plugin"][typeID]`.

* **Pick a target.** `launcher.targets` names an unconditional text `field`
  and a separate `function`. With an active workspace context it receives
  `{}` and returns `{"targets":[{"title":"Start","detail":"app","values":{"entry":"demo.Start","module":"app"}}]}`.
  Return up to 4096 items. Each suggestion supplies the target field and may
  fill other unconditional text fields. Use a nonempty title and target value.
  Detail is optional. Each string is at most 2048 UTF-8 bytes without controls.
  A choice fills editable fields and never starts a process.
* **Run or debug.** `launcher.function` receives `{"values":{"entry":"demo.Start","options":["-Xms16m"]}}`
  in the active workspace. Visible nonempty values are text, absolute file or
  directory paths, enabled flags (`true`), or already split argument arrays.
  Debug adds the host's positive `debugPort` for a local connection. Resolve the
  target again and return `{"arguments":["-Xms16m","-cp","out","demo.Start"]}`.
  The optional `temporaryFiles` follow the `run/start` rules, including
  `${temporaryFile:name}` references. The host supplies the tool, appends the
  user's program arguments, applies the working directory and environment and
  supervises the process. Return no executable, command string, environment,
  debugger, rerun or process handle. The saved document carries only the type
  key (`buildSystemID: "@plugin"`) and editable data. Every launch requires a
  trusted project and the currently enabled plugin.

#### Build system types

`runConfigurationTypes` adds kinds of run configuration to the Run/Debug
Configurations dialog, as IntelliJ IDEA's Go plugin adds Go Build and Go
Test. A type is data only: the fields of its editor and the command line
their values make. Core draws the editor, checks and saves the values, and
expands the command line, so a type needs no backend and the host has no
code for any type. A build system that declares types needs
`runConfigurationTypes: 0` in `requires` alongside the required `buildSystems` capability. Fixture:
`fixtures/run-configuration-types/`, translated by its `l10n/zh-Hans.json`.

```json
"runConfigurationTypes": [{
  "id": "build",
  "displayName": "Go Build",
  "icon": { "host": "run" },
  "fields": [
    { "id": "runKind", "title": "Run kind", "kind": "choice", "default": "package",
      "choices": [{ "value": "package", "title": "Package" }, { "value": "file", "title": "File" }] },
    { "id": "package", "title": "Package path", "kind": "text", "required": true,
      "visibleWhen": { "field": "runKind", "equals": "package" } },
    { "id": "file", "title": "Files", "kind": "file", "required": true,
      "visibleWhen": { "field": "runKind", "equals": "file" } },
    { "id": "race", "title": "Race detector", "kind": "checkbox", "arguments": ["-race"] },
    { "id": "output", "title": "Output name", "kind": "text", "arguments": ["-o", "${value}"] }
  ],
  "arguments": ["run", "${optionArguments}", "${field:race}", "${field:output}",
                "${field:package}", "${field:file}", "${userArguments}"]
}]
```

| Field | Meaning |
| --- | --- |
| `id` | Unique within the build system, like a task ID; saved in every configuration of the type, so renaming it orphans them |
| `displayName`, `description` | Shown in the dialog's `+` menu and as the editor's automatic name; at most 120 and 512 bytes |
| `icon` | A [UI icon](#ui-icons) for the menu and the list; display only |
| `execution` | `application` (default) or `task`, as for a task; `service` is refused |
| `fields` | At most 16, in display order between the editor's header and the program arguments |
| `arguments` | The command line after `globalArguments`. Besides `${root}` and `${optionArguments}` it takes `${field:<id>}`, a whole argument that expands to the arguments of one field, and `${userArguments}`, the program arguments. The editor shows its program arguments field only when `${userArguments}` appears, and it appears at most once. Conditions (`when`) are refused |

A field has an `id` (camelCase, unique in the type), a `title`, a `kind`, and
optional `description`, `placeholder`, `default`, `required`, `visibleWhen`
and `arguments`:

| `kind` | Value | Passed as |
| --- | --- | --- |
| `text` | One line | The value as one argument, or its `arguments` with `${value}` |
| `choice` | One of `choices` (`{value, title?}`, at most 64, required) | As `text` |
| `checkbox` | On or off | Its `arguments` (required, no `${value}`) while it is on, nothing while off |
| `file`, `directory` | A path the user picks; saved project-relative inside the project, passed absolute | As `text` |
| `arguments` | Text the user types, split like program arguments | The arguments themselves; `arguments` is refused |

- `default` is the value of a new configuration: a string for `text` and
  `choice`, a boolean for `checkbox`, a list of strings for `arguments`.
  `file` and `directory` have none, since a plugin cannot know a path on the
  user's machine. A `choice` starts with its first choice and a `checkbox`
  off when they have none.
- `required` refuses an empty visible `text`, `file`, `directory` or
  `arguments` field; a `choice` or `checkbox` always holds a value, so
  `required` on one is refused.
- `visibleWhen: {field, equals}` names an earlier `choice` or `checkbox`
  field and one of its values. A hidden field is not shown, saved, checked or
  passed, so the Go Build fields above pass exactly one of the package and
  the file.
- Every field is named exactly once as `${field:<id>}` in the type's
  `arguments`, except a field that declares no `arguments` and only controls
  the visibility of others, such as `runKind`.

An unknown, misplaced or repeated variable, or a field the command line
never names, is `plugin.template.invalid`; any other mistake is
`plugin.manifest.invalid`, with `field` naming it.

Every editor also has the fields every configuration has: the name, *Store
as project file*, *Allow multiple instances*, the working directory, the
environment variables and the steps before launch. *Allow multiple
instances* is off by default: starting a running configuration again stops
the running process first; with it on, the host starts another process
beside it. A configuration is saved with provider `build.run-type` in
`.lithe/run/plugin/<pluginID>.toml` (project) or
`<pluginID>.local.toml` (this machine) and keeps the type and the visible
fields' values in `extensions.build`, so removing the plugin keeps the
configuration, which needs the plugin again to edit or run.

To run one, the host calls `build.runConfigurationPlan` with the manifest,
the build system, `workspaceRoot`, the configuration ID and the detected
instances of the build system with their stored options. Core picks the
deepest instance whose root contains the configuration's working directory.
When that directory is the workspace root and no instance contains it, Core
can instead use the deepest instance containing the parent of the sole active
file field's resolved target, provided the target is a file inside the
workspace. Equivalent spellings of the workspace root, such as `./`, qualify
for this fallback. If neither path selects an instance, a single detected
instance still works. This choice does not change
the working directory. Core returns a task plan: the global arguments, then the
type's `arguments` with the field values, the instance's options and the
program arguments, at the configuration's working directory, with its
environment over the options'. The host starts it like any build command. A
saved value that no longer fits the type, such as a choice the plugin
removed, is `plugin.build.invalidRunConfiguration` with `field:
"values.<fieldID>"`; a type the plugin no longer declares is
`plugin.build.unavailable`.

**Debug.** A type without `debug` only runs. With it, the host offers Debug
for its configurations, and a plugin may use `run/ensureConfiguration` with
`start: "debug"` on it. It takes exactly one of two forms:

```json
"debug": {
  "adapter": "delve",
  "configuration": {
    "mode": "debug",
    "program": "${field:package}${field:file}",
    "buildFlags": ["${optionArguments}", "${field:race}"],
    "args": ["${userArguments}"]
  }
}
```

```json
"debug": {
  "configurationType": "java",
  "arguments": ["run", "--debug-port=${debugPort}", "${field:script}", "${userArguments}"]
}
```

- **An adapter launches the program.** `adapter` is the ID of one of this
  plugin's [debug adapters](#debug-adapters) that serves `launch`, and
  `configuration` holds its DAP launch arguments: 1 byte to 16 KiB, at most 8
  levels deep. Its strings take `${workingDirectory}`, the absolute working
  directory, and `${field:<id>}`, the field's own value rather than its
  `arguments`. Both can be part of a longer string. A hidden or empty field is
  empty text, and a string whose variables leave it empty is left out with its
  key. A `checkbox` must be the whole string and gives `true`, or is left out
  while off. As a whole list item, `${userArguments}`, `${optionArguments}`,
  `${optionArguments:<id>}` and a field of kind `arguments` become any number
  of items; there any other field gives the arguments it passes on the command
  line. Core adds `cwd` unless the declaration sets it, and merges `env`: the
  adapter's default, then the declaration's, then the configuration's. The
  host owns `noDebug` and every key that starts with `__`.
- **The host attaches to the program.** The build tool runs `arguments`
  instead of the type's own, under the same rules, and passes `${debugPort}`,
  the local port the host chose, to the program. The host then attaches the
  registered adapter whose public type is `configurationType`, which may
  belong to another plugin. `${debugPort}` is known nowhere else in a type.
- A type that takes program arguments must pass `${userArguments}` in its
  `debug` too. Before-launch tasks have no `debug`.

The plan request adds `debug: {port?}`, with a port exactly for the second
form, and the plan adds `debug: {adapter, configuration}` or
`debug: {configurationType}`. `adapter` is `<pluginID>/<adapterID>`. For an
adapter the host does not start the plan's command. The items of
`runConfig.configurationTypes` carry the same `debug` without the
configuration. Fixture:
`fixtures/run-configuration-types/run-type-debug.plugin.json`.

The type's text is translated in the package's `l10n/<language>.json` under
`runConfigurationTypes.<buildSystemID>.<typeID>`: `displayName`,
`description`, and `fields.<fieldID>` with `title`, `description`,
`placeholder` and `options.<value>`, chosen and checked as in
[Translations](#translations). A file that does not fit is refused whole
with `plugin.build.invalidLocalization`, and the manifest's text is shown.

#### Auto-discovered run configurations

Within `runConfigurationTypes: 0`, a `buildSystems[].run[]` declaration may set
`configurationType` (naming one `runConfigurationTypes[].id` of the same build
system) and optional `values` (a map from declared field ID to initial value).
Each model target matching `fromTargets.tags` then materializes a generated
`build.run-type` configuration instead of a separate `build.provider` or raw
command entry, so discovered targets and user-created configurations share the
same group, icon, editor form, and `build.runConfigurationPlan` launch flow:

```json
"run": [{
  "id": "target",
  "fromTargets": { "tags": ["target"] },
  "configurationType": "target",
  "values": { "targets": ["${target.name}"] }
}]
```

- Requires `fromTargets` and `requires.runConfigurationTypes: 0`; `source: "provider"`,
  `debug`, `entrypoints`, `fromTasks`, `arguments`, `extension`, and `execution`
  are refused (execution comes from the target `runConfigurationTypes` entry).
  Older hosts that predate these fields refuse the manifest with
  `plugin.manifest.invalid`.
- Each key of `values` must name a declared field of `configurationType` with a
  matching JSON type (`string` for `text`/`choice`/`file`/`directory`, `boolean`
  for `checkbox`, array of strings for `arguments`). String values, `arguments`
  items, and optional `name` may use `${root}`, `${project.*}`, and
  `${target.*}` template variables. Every visible `required` field without a
  default must be supplied.
- Core expands `values` when decoding the model (`model.run[].runType`) and
  materializes deterministic `generated:run-type:<hash>` configurations in
  `runConfig.generate`. Opening one in `runConfig.editorForm` and saving with
  `runConfig.saveConfiguration` writes user overrides under that ID to the
  plugin's run document (`.lithe/run/plugin/<pluginID>.local.toml` or `.toml`).

### Before-launch tasks

`beforeLaunchTasks` adds kinds of step to the *Before launch* list every run
configuration has, as IntelliJ IDEA's Go plugin adds Run Go Command to its
*Add New Task* menu. The host lists them in that menu after Run Another
Configuration; picking one opens a form of the task's fields, and the step
keeps their values. Before the configuration starts, each step runs and must
exit with 0. A build system that declares tasks needs `beforeLaunchTasks: 0`
in `requires` alongside the required `buildSystems` capability. Fixture:
`fixtures/before-launch-tasks/`, translated by its `l10n/zh-Hans.json`.

```json
"beforeLaunchTasks": [{
  "id": "command",
  "displayName": "Run Go Command",
  "description": "Runs one go command, such as generate ./..., in the configuration's working directory.",
  "icon": { "host": "run" },
  "fields": [
    { "id": "command", "title": "Command", "kind": "arguments", "required": true,
      "placeholder": "generate ./..." }
  ],
  "arguments": ["${field:command}"]
}]
```

A task is declared like a [run configuration type](#run-configuration-types),
with the same `id`, `displayName`, `description`, `icon`, `fields` and
`arguments` rules, at most 16 per build system, with two differences:

- A task always runs to completion, so it has no `execution`; declaring one
  is `plugin.manifest.invalid`.
- A task has no program arguments, so its `arguments` do not take
  `${userArguments}`; using it is `plugin.template.invalid`.

A task's ID is separate from the type IDs: a build system may declare a type
and a task with the same ID. A step saves the task's identity and the visible
fields' values in the configuration's `beforeLaunch` list as `{task:
{pluginID, buildSystemID, type, values}}`, so removing the plugin keeps the
step, which then refuses to start until the plugin is installed again.

A step runs in the working directory of the configuration whose list names
it, without that configuration's program arguments or environment. To run
one, the host calls `build.beforeLaunchTaskPlan` with the manifest, the build
system, `workspaceRoot`, the step and its working directory as
`runConfig.beforeLaunch` returned them, and the detected instances of the
build system with their stored options. Core picks the deepest instance
containing the step's working directory, or the only instance, and returns
a task plan: the global arguments, then the task's
`arguments` with the field values and the instance's options. A saved value
that no longer fits the task is `plugin.build.invalidBeforeLaunchTask` with
`field: "values.<fieldID>"`; a task the plugin no longer declares is
`plugin.build.unavailable`.

A step a project file names runs code from the repository, so the host asks
the user before running a list it has not seen, as for steps that start other
configurations. The text is translated under
`beforeLaunchTasks.<buildSystemID>.<taskID>`, shaped like
`runConfigurationTypes`.

### Build providers

Some tools expose their model only through their own API (the Gradle Tooling
API, Mix inside the BEAM). Their plugin declares `provider`: a long-lived LSP
base-protocol process of the same kind as a language server, which answers
`lithe/build/model` and `lithe/build/dependencies`, and optionally receives the
host UI language via standard LSP `initialize.locale`. It has one of two forms,
told apart by the `languageServer` key; mixing them is
`plugin.manifest.invalid`.

| Form | Fields |
| --- | --- |
| Shared | `{ "languageServer": "<languageID>", "executesProjectCode", "mayUseNetwork" }`. The named language must have a language server in the same plugin; the host sends the requests to that session. |
| Own process | The language-server process fields (`launch`, `arguments`, `validationArguments`, `runtimeDependencies`, `initializationOptions`) plus `executesProjectCode` and `mayUseNetwork`. Validation, launch templates, settings, and the install review are those of a language server, so it needs the `languageServer.launch` permission and is listed as a `packagedBuildProvider`, `systemBuildProvider`, or `runtimeBuildProvider` program with its `buildSystemID` and flags. |

`model.source: "provider"` and `dependencies.source: "provider"` use it. A
provider no source uses, or a provider source without a provider, is
`plugin.manifest.invalid`. Detection never starts a provider: its instances
report `modelSource: "provider"` without a model.

The host starts the process from `plugins.declarative.languageServerLaunchPlan`
with `buildSystemID`. For a provider source, `build.modelPlan` and
`build.dependencyPlan` return `provider: { method, params }` instead of
`arguments`, with the request's `decoder` (`litheBuildModel` or
`litheDependencies`) and the declared `executesProjectCode` and
`mayUseNetwork`:

| Param | Meaning |
| --- | --- |
| `buildSystemID`, `root` | The instance. A model request always covers the whole instance. |
| `options` | Effective option values by option ID. |
| `optionArguments`, `environment` | Arguments from options, and selected runtime/tool environment merged with option contributions (options win). The host does not forward its complete environment. Providers use this environment for every invocation and cache identity. |
| `project` | Dependencies only: `{ name, path }` of the selected project, or `null` for the workspace. |
| `refresh` | Optional; `true` when the user asked to reload (Reload, Retry, a page's `build.refresh`) or the host reloads after a `sync` file changed. The provider must then recompute instead of answering from a cache or snapshot of its own. Absent or `false` for a first load, which a provider may answer from a snapshot it still trusts. |
| `tool` | Optional; `{ executable }`, the absolute path of the build tool the host resolved from the build system's `invocation` the same way a task run does (project wrapper, environment variable, `PATH`, the user's override), so the provider need not repeat the lookup. Absent when the host could not resolve it; the provider then looks the tool up itself. An explicit toolchain or path selection that cannot resolve fails before the Provider request; it cannot be dropped to trigger independent lookup. |

The Core-only `tool` hint may include a bounded `environment` string map. Core merges it into the existing Provider `environment` parameter, with option contributions taking precedence; the wire `tool` remains `{ executable }`. This also applies to native configuration, tasks and tests. The backend process runtime and the selected build runtime are independent.

The host passes `refresh` and `tool` in the `build.modelPlan` and
`build.dependencyPlan` requests; Core validates `tool.executable` as an
absolute path (`plugin.build.invalidSelection` otherwise) and copies both into
`params` only when they are set. Command sources ignore both.

The host passes the JSON result of the request as `result` to
`build.decodeModel` or `build.decodeDependencies`, which decode it like the
canonical format of a command; a missing result is
`plugin.build.invalidSelection`, and a result over the output limit or of
another format is `plugin.build.invalidOutput`.

The manifest only says how to start the provider and which sources use it.
Everything else is negotiated in the LSP `initialize` exchange, so a provider
can add optional data:

- The host sends `capabilities.experimental.litheBuild: { "versions": [0, 1] }`,
  the `buildProviders` versions it implements. The protocol has no version of
  its own: it is a version of `buildProviders`, and version 1 only adds
  `lithe/build/runEntrypoints`. It is the two requests above with the params and result
  formats of this section, together with the typed requests of the sections
  before it: task and test execution, test discovery, run preparation, native
  debug preparation, source-backed native configuration, inline test reports,
  opaque semantic test selectors, typed run options, and registry connection
  debugging, and, from version 1, run entrypoints. Read-only model inputs travel in the plan requests. A host presents
  the features it implements; a provider must not depend on a host calling any
  of them.
- The provider answers `capabilities.experimental.litheBuild: { "version": 1 }`
  with the version it chose from that list, the newest it speaks. A provider that answers no
  version, or one the host did not offer, is not used for build requests; a
  shared provider still serves its language.
- Both sides ignore fields they do not know in these objects and in request
  params and results, so either side can add optional data. A change the other
  side must not ignore gives `buildProviders` version `1`, and the protocol
  moves with it.

A host that declares `buildProviders` keeps providers apart:

- One process per plugin, build system, and workspace. Two plugins never
  share a process, and the host never relays messages between processes; each
  speaks JSON-RPC only with the host, over its own stdio.
- The shared form reuses a language server session of the same plugin only.
- A provider starts on the first build request, which only a user action
  sends, and stops when its workspace closes, its plugin is disabled, or
  before its package is replaced, rolled back, or uninstalled. A change of
  the plugin's settings restarts it on the next request, so its launch
  arguments always reflect the current values. A provider that exits is
  started again by the next request.
- Installation refuses a package whose provider launch points at a missing
  file, a path outside the package or through a symbolic link, or a packaged
  executable or runtime that is not a regular executable file.
- Its writable state lives in the plugin's state directory for that build
  system, never in the plugin package or the host's installation.

### Host integrations

`hostIntegration` is reserved. Core implements no build-system host
integration: every build tool is described by its plugin's data and backend,
and no host code branches on a build-system ID. Any `hostIntegration` name is
refused with `plugin.integration.unsupported` at
`buildSystems[<n>].hostIntegration`. Model, test-result, and dependency sources
have no `hostIntegration` kind: build systems use the declarative contract, a
canonical format, or a `provider`.

### Commands

The `build.*` Core commands (see `rust/contracts/rust-core-api.md`) take the
manifest, the build-system ID, and a request, and revalidate the manifest
every time. `build.detect` walks the workspace once for all enabled plugins
and returns instances, with the model of `static` sources. `build.invocationPlan` and `build.checkToolVersion` resolve the
executable; `build.localizeOptions` applies the `buildOptions` translations to the manifests before detection; `build.resolveOptions` checks stored option values and returns
each option's value, `source` (`user`, `default` or `unset`), choices,
`description`, and, for a `text`, `file` or `directory` option without a
declared `default`, the `implicitValue` the loaded model reported (also while
the user overrides it, as what removing the value returns to), with the
configuration fingerprint; `build.modelPlan`, `build.taskPlan`,
`build.testPlan`, and `build.dependencyPlan` return argv plans, or provider
requests for a provider source;
`build.decodeModel`, `build.decodeTestResults`, `build.decodeDiagnostics`,
and `build.decodeDependencies` normalize output or a provider result; `build.syncFingerprint`
digests the watched files. A selection the declaration does not allow is
`plugin.build.invalidSelection`; an operation it does not declare is
`plugin.build.unavailable`.

## VCS providers

`vcsProviders[]` declares version control systems the plugin implements, each
through its own LSP base-protocol process: the VCS ID, the static markers that
identify a root, metadata paths the host watches, the VCS client the provider
drives, and the shared [process launch](#process-start)
fields. The ID `git` is reserved for the built-in support
(`plugin.vcs.reserved`). Capabilities belong to the running process and are
negotiated in `initialize` under `experimental.litheVcs`, never declared in
the manifest. The host offers `{ "versions": [0] }`: the protocol's version is the
version of `vcsProviders`.

Detection never starts a process: `vcs.detectRoots` finds roots from the
markers, and the host starts a provider only after a root of its VCS is
found. Directory markers, such as `.svn`, are the VCS's metadata: while the
plugin is enabled every workspace hides them like the folders a build system
lists in `layout.hiddenDirectoryNames`, except that Search Everywhere never
lists their file names. The install review lists the provider as a `…VcsProvider` program with
its VCS client (`vcsTool`) and `mayUseNetwork`. Requests go through
`lsp.vcsRequest` by operation name and replies are normalized by
`vcs.decodeReply`. The fields, operations, reply shapes, and error codes are
defined in [the VCS provider contract](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/rust/contracts/vcs-provider-v1.md).

## Debug adapters

`debugAdapters[]` declares debug adapters the plugin implements. Each one is a
DAP process the host starts and talks to over stdio or a loopback TCP port, or
a debug server hosted by the plugin's own language server.
The declaration is data only: there is no resolver, workflow, host integration,
or `initializationOptions`, and any such field is refused. It requires
`debugAdapters: 0` in `requires`, `debug.launch` (plus `debug.attach` when an
adapter serves `attach`), and one `onDebug:<id>` activation event per adapter.

| Field | Meaning |
| --- | --- |
| `id`, `displayName` | Plugin-local ID (unique in the plugin) and its title. |
| `adapterID` | DAP `initialize.adapterID`; defaults to `id`. |
| `requests` | `launch` (default) and/or `attach`. |
| `selectors[]` | Optional automatic matching by `targetKinds` and `languageIDs`; absent means explicit selection only. |
| `configurationTypes` | Imported `launch.json` `type` values the adapter answers to. |
| `configurations.launch/attach` | Default DAP `arguments`, a packaged `parametersSchema`, and `targetBindings` (`program` ← `target.path`, or ← `target.directory`, the directory containing `target.path`, for an adapter that debugs a package such as Delve, `processId` ← `target.processID`, `cwd` ← `target.workingDirectory`, or ← `target.directory` for an adapter whose program runs where its package is, and for `attach` only `connection` ← `target.host`, `target.port`, `target.pathMappings`; also bounded `args` ← `target.arguments` and `env` ← `target.environment`; see [Remote attach](#remote-attach)). A configuration for an undeclared request is refused. |
| `targetBindings.adapterArguments` | Up to 8 DAP arguments only this adapter defines, as `{"<argument path>": "<fact>"}` with the fact `target.path`, `target.directory` or `target.workingDirectory`. A path is dotted like a `connection` destination: up to 4 names, each a letter or `_` followed by up to 63 letters, digits, `_` or `-`, and objects on the way are created. For example Delve builds the program in `dlvCwd`, not in its own working directory, which the host sets to the workspace root, and `go build` reads the directory from `PWD`, which Delve leaves at that root; so a Go plugin binds `{"dlvCwd": "target.directory", "env.PWD": "target.directory"}` here, and `cwd` ← `target.directory` so the program also runs in its package directory rather than in the workspace root the debug engine gives a launch without `cwd`. Inside `env` a path names one variable and adds it to the environment the configuration or the `env` binding gives; elsewhere a path may not start at `program`, `processId`, `cwd`, `args` or `env`, which have their own bindings, or at `noDebug` or a `__` name, which belong to the host. Two paths may not overlap, nor a path and a `connection` destination, and a path may not land on or under a value the configuration's own `arguments` set, which the binding could never fill. Like every binding it fills the argument only when nothing holds it, so a variable the target's environment sets stays, and a target without the fact is refused with `debug.target.invalid`. |
| `configurations.launch.executable` | For a target that is a source file the adapter cannot debug directly (C, C++, Swift): `setting` names a `file` setting of the plugin, `candidates[]` (up to 8) are the paths a host looks for when the user chose nothing. Each candidate starts with `${workspaceFolder}/` or `${fileDirectory}/`, may use `${fileBasenameNoExtension}`, and has no `..`. Declare it together with `targetBindings.program: "target.executable"` and neither without the other; a launch fills `program` with the path the host settled on. The user's setting always wins: a chosen path that is not a runnable file is an error, not a reason to try the candidates. The host shows the path it found in that setting, and the setting's `description` is where the plugin teaches how to produce the program. |
| `capabilities.disabled` | Standard DAP `supports*` names or `exceptionBreakpointFilters` the host treats as absent. |
| `features` | Adapter-specific DAP extensions the adapter implements; see [Adapter features and defaults](#adapter-features-and-defaults). |
| `defaults` | Values the adapter starts with when the user configured none. |
| `console.commandPrefix` | Text (1–8 characters, no spaces; for lldb-dap a backtick) the adapter's console reads as "what follows is a debugger command". The host puts it before the typed line only when it asks the adapter to complete, and moves the adapter's answer back, so the user never sees it. An adapter that treats a bare word as an expression (lldb-dap) otherwise mixes language keywords such as `long` into the first word's completions; the prefix limits them to commands. Declare at least this or `console.commands[]` when `console` is present. |
| `console.commands[]` | Debugger commands (`name`, optional one-line `description`) the Debug Console offers as completions. An adapter that answers the DAP `completions` request completes live, so list commands only for an adapter that does not (or whose live answers lack some commands); the host merges both. Names are inserted as written, unique, and not padded with spaces; descriptions are shown as written and not translated. |
| `launch.process` | The shared [process launch](#process-start) fields without `initializationOptions`, or `{"launch": {"kind": "runSelectedRuntime", "tool": "<tool-definition ID>"}}`, which starts the adapter with the executable the user's runtime selection resolves for that tool; the ID is listed in `requiresTools` (see [Tool references](#tool-references)). Required for every transport except `tcpLanguageServer`, which must not have it. |
| `launch.transport` | `stdio`, `tcpAnnounced` (`endpoint`: `stream`, one-line `prefix`, `value` = `port` or `hostPort`), `tcpPort` (`endpoint.port`), or `tcpLanguageServer` (`endpoint`: `languageID`, `command`). TCP endpoints are loopback only. |
| `launch.endpoint` for `tcpAnnounced` | The host reads the adapter's `stream` line by line. The first line that contains `prefix` is the announcement: the rest of that line after the prefix, without surrounding whitespace, is a port from 1 to 65535 (`port`, on `127.0.0.1`) or `host:port` with a loopback host, IPv6 in brackets (`hostPort`, for example Delve's `DAP server listening at: 127.0.0.1:54321`). Any other announcement fails the start, and so does no announcement within 10 seconds. The adapter's other output goes to the Debug Console. |
| `launch.endpoint` for `tcpLanguageServer` | For an adapter that lives inside a language server and has no process of its own (the Java Debug Server runs in JDT LS). `languageID` names a `languageServers[]` entry of the same plugin; `command` (1–128 characters of letters, digits, `.`, `_`, `:`, `-`) is the `workspace/executeCommand` the host sends to that server for each session. The server answers with the loopback port to connect to, as an integer or a numeric string from 1 to 65535. The host starts the language server for the workspace first, as it does for editing. The command is part of what the user reviews at install and update, and changing it asks again. |

### Adapter executable setting

`launch.executableSetting` can name a global `file` setting of the plugin
with an empty default and effect `reload` or `nextRun`. It is valid for a
`systemCommand` adapter process. See the
[executable setting fixture](fixtures/debug-adapters/debug-adapter-executable-setting.plugin.json).

Core reads the user settings layer and adds `launch.configuredExecutable` to
the system-command plan for a nonempty absolute path. An invalid stored value
returns `plugin.launch.invalidRequest` on `settings.<id>`. The host checks that
the file is executable on its platform. An unusable path fails the start.
Omitting the field or leaving the setting empty preserves the declared command
lookup and command installers. The process uses the same arguments and
lifecycle. The setting is included in install and update review under
`debug.launch`.

The setting selects the adapter process on the machine that starts it. Remote
attach keeps the debuggee's separate endpoint and confirmation rules. Hosts
that predate this declaration reject the manifest.

### Adapter features and defaults

A host never recognizes an adapter by its ID. What is specific to an adapter
is declared, and the shared debug engine follows the declaration:

```json
"features": {
  "hotCodeReplace": {
    "request": "script.reload",
    "event": "script.reloaded",
    "changedField": "modules",
    "errorField": "error"
  },
  "stepFilters": { "argument": "stepFilters" }
},
"defaults": {
  "stepFilters": { "classNameFilters": ["_vendor.*"], "skipSynthetics": true }
}
```

| Declaration | Meaning |
| --- | --- |
| `features.hotCodeReplace.request` | The DAP command the host sends to apply changed code to the running debuggee (the standard `redefineClasses` inspection). Present means the adapter supports hot code replace; absent means it does not. |
| `features.hotCodeReplace.event` | A DAP event whose `message` the Debug Console shows as progress. |
| `features.hotCodeReplace.changedField`, `errorField` | Fields of the response body: the list of replaced units, and a failure message the adapter reports in a successful response. A response without `changedField` replaces nothing visible. |
| `features.stepFilters.argument` | The launch argument through which the adapter receives stepping filters, shaped `{skipClasses, skipSynthetics, skipStaticInitializers, skipConstructors}`. An argument the user's configuration already sets is kept. |
| `defaults.stepFilters` | `classNameFilters` (up to 256 single-line patterns of at most 256 characters), `skipSynthetics`, `skipStaticInitializers`, `skipConstructors`, `hideFilteredStackFrames`. Used when neither the launch nor the user's settings name filters. |

Names (`request`, `event`, fields, `argument`) are a letter followed by up to
63 letters, digits, `.`, `_`, or `-`. A declaration with a malformed name, or a
field the contract does not define, is `plugin.manifest.invalid` with the
`field` that names it. The launch plan's `debugAdapter` descriptor carries
both so the host can pass them to `debug.createSession`.

### Remote attach

An adapter that attaches to a debuggee on another machine (a JVM started with
`-agentlib:jdwp`, a Node inspector, gdbserver) is an
ordinary `attach` adapter whose `targetBindings` carry a `connection`. The
adapter itself still runs on this machine, stdio or loopback as before; only
the debuggee is remote. This is the adapter-to-debuggee endpoint, not the
IDE-to-adapter DAP endpoint. By default, debugpy `--listen` starts a DAP adapter
on the target machine: the IDE must connect to that adapter, not start another
local adapter and merely pass it `connect.host` and `connect.port`.

`connection` does not declare an external DAP endpoint or remote adapter
execution (for example `ssh host gdb -i=dap`). These require separate host
integration; this contract and its validation do not establish that support.
The current transport scope is ordinary TCP connection and lifecycle, reusing
the existing socket implementation and retaining stdio. It does not add proxy,
tunnel, port-forwarding or SSH execution settings, or relax the loopback rule
for language-server-provided DAP endpoints. Adapter-native source mapping should
be reused where applicable, without translating the same path pair again in Core.

The following illustrates nested argument binding and mapping shape, not a
complete debugpy `--listen` connection configuration:

```json
"configurations": {
  "attach": {
    "arguments": { "timeout": 5000 },
    "targetBindings": {
      "connection": {
        "host": "connect.host",
        "port": "connect.port",
        "pathMappings": { "shape": "objects", "argument": "pathMappings",
                          "localKey": "localRoot", "remoteKey": "remoteRoot" }
      }
    }
  }
}
```

- The values of `connection` are paths into the adapter's `arguments`, because
  adapters name and nest them differently: java-debug takes `hostName` and
  `port`, nested arguments may use `connect.host` and `connect.port`, js-debug
  `address` and `port`, gdb one `host:port` string. A path is 1–4 dot-separated names of
  letters, digits, `_`, and `-` (up to 64 characters each) and Core creates the
  intermediate objects.
- `host` and `port` are declared together. `address` takes the endpoint as one
  `host:port` string, with an IPv6 host in brackets (`[2001:db8::1]:2345`); it
  stands in for `host` and `port`, or is a further destination beside them.
  At least one of the two forms is required.
- `pathMappings` is optional and has four shapes, one per way adapters take
  source roots:
  - `objects` fills a list of objects, one per mapping: `argument` names the
    list, `localKey` and `remoteKey` the keys of each object
    (`[{ "localRoot": …, "remoteRoot": … }]`).
  - `first` is for an adapter with a single pair of roots and fills `local`
    and `remote` from the one mapping. It takes exactly one: a target with
    more is refused rather than truncated.
  - `dictionary` fills an object at `argument` whose keys are the roots of one
    side and whose values are the other (`"keyedBy": "remote"` gives
    `{ "<remote>": "<local>" }`). A target with the same root twice on the
    keyed side is refused, since an object holds one value per key.
  - `pairs` fills a list of two-element arrays at `argument`, in the order
    `"order": "remoteLocal"` (`[["<remote>", "<local>"]]`) or `"localRemote"`.
  An adapter whose mapping is none of these declares no `pathMappings`, and a
  start that sends mappings to it is refused.
- A destination may not equal, contain, or sit inside another destination, the
  `processId` or `cwd` argument a declared binding of the same configuration
  fills, or a name that the configuration's own `arguments` already sets. Defaults win over bindings, so without this rule
  the adapter would connect somewhere other than the endpoint the user
  confirmed. A manifest that does it is `plugin.manifest.invalid`.
- `connection` is allowed under `attach` only. `selectors[].targetKinds` may
  list `connection`, and only for an adapter that declares the binding.

The target of a start is `{ "kind": "connection", "host", "port",
"pathMappings"?: [{ "local", "remote" }] }`. `host` is a DNS name or an IP
literal of 1–253 characters, with labels of up to 63 letters, digits, and
hyphens, none leading or trailing: no scheme, port, brackets, whitespace, or
user. A dotted run of digits must be a valid IPv4 address, and IPv6 zone IDs and
internationalized names (use punycode) are not accepted. `port` is 1–65535.
There are at most 16 mappings; each root is 1–1024 characters without control
characters, and a `local` root must be an absolute path on the host's
platform.

`debug.adapters.startArguments` answers with the filled `arguments` and a
`connection: { host, port, remote }`. `remote` is `false` only for what
Core can prove local from the text: `localhost` (any case), `127.0.0.0/8`, and
`::1`. Every other host, including `0.0.0.0`, `::ffff:127.0.0.1`, and
`localhost.example.org`, is `remote: true`. A host asks the user to confirm each
`remote` endpoint it has not been told to trust, and does not remember the
answer by default. `debug.attach` covers remote attach; there is no separate
permission. `plan.debugAdapter.remoteAttach` in the launch plan is
`{ "pathMappings": boolean, "maxPathMappings": number }` for an adapter that
takes a connection (`maxPathMappings` is 0 without mappings, 1 for `first`, and
16 otherwise) and `null` otherwise, so a host knows whether to offer the
host-and-port form and the mapping list, and how many rows the list may hold.

The cases in `fixtures/debug-adapters/debug-adapter-rejections.json` state the stable code and
field for each refusal and the layer that reports it: `schema`,
`coreManifest`, `corePlan` (one start: stale registration or runtime
selection, a target missing a fact a binding reads; the request defaults to
`launch` and `context.request` sets `attach`), and `coreInstall`
(a `parametersSchema` that is missing or links outside the package).
`fixtures/debug-adapters/debug-adapter.plugin.json` is a valid example, and
`fixtures/debug-adapters/debug-adapter-remote-attach.plugin.json` declares six adapters that
differ in how they take a connection.

## Output link matchers

`outputLinkMatchers[]` lets a plugin make text in the Run and Test consoles
clickable, such as a traceback frame or a panic location. The host knows no
tool's output format: the plugin declares the pattern and Core finds the
matches. Requires `outputLinkMatchers: 0` in `requires`. Matchers alone are a
complete plugin: one that declares nothing else is valid, and matchers without
`resolve` need no backend.

```json
"outputLinkMatchers": [
  { "id": "traceback", "pattern": "File \"(?P<path>[^\"]+)\", line (?P<line>\\d+)", "scope": "run" }
]
```

| Field | Meaning |
| --- | --- |
| `id` | Plugin-local ID: a lowercase letter followed by up to 63 lowercase letters, digits, `.`, `_`, or `-`; unique in the plugin. At most 16 matchers per plugin. |
| `pattern` | A regular expression of 1 to 512 bytes matched against one console line. It uses the Rust `regex` syntax, so it has no backreferences and no look-around, and its compiled size is limited. It names at most 8 groups, each a camelCase name, and must not match empty text. |
| `scope` | `run` or `test`: the console the matcher applies to. Absent means both. |
| `resolve.function` | Optional ID of a function of the plugin's `backend` process. Needs `backend`. |

Without `resolve`, the pattern must capture a `path` group and may capture
`line` and `column` (1-based); no other group name is accepted. A relative
`path` becomes one candidate per workspace root, an absolute one counts only
inside a workspace root, and a path that leaves every root is not linked: a
console line can never open a file outside the workspace. With `resolve`, the
pattern may name any groups. The host calls the function when the user
clicks, with `{groups}` (the captured text by name) and the window's `context`,
and the backend answers `{uri, range?}` or `null`.

Core owns the decision, so every host links the same text:

- `outputLinks.match` takes `{scope, platform, caseSensitive?, workspaceRoots,
  sources: [{pluginID, matchers}], lines}` and returns `{links}`. Each link is
  `{line, start, length, pluginID, matcherID}` plus either `location` (`{paths,
  line?, column?}`: the host opens the first existing path) or `resolve`
  (`{function, groups}`). `start` and `length` count UTF-16 code units of the
  line. Matches are found in source order and then declaration order, and a match
  overlapping an earlier link is skipped. Core then links the `http` and
  `https` addresses a line prints, which no plugin declares: such a link is
  `{line, start, length, url}` with no plugin, the host opens `url` in the
  browser, and an address inside a plugin's link stays part of that link. An
  address ends at whitespace, a quote or an angle bracket, without the
  sentence punctuation after it or a closing bracket it did not open. The links
  of a line are returned in the order they start. A request carries at most 256
  lines, 64 sources and 16 roots; a line is scanned up to 4096 bytes and links
  at most 8 times.
- `outputLinks.decodeResolution` takes `{reply}` (what the function answered)
  and returns the location to open, `{path, line?, column?}` with 1-based
  positions, or `null`. A reply opens only a `file:` URI and only the members
  `uri` and `range` are accepted; a 0-based `range.start` is converted.

The host runs matching only for lines it displays, never for output a plugin
has not been enabled for, and ignores a link whose file does not exist. Fixtures:
`fixtures/run/output-link-matchers.json` and `fixtures/run/tool-reference-launch.plugin.json`.

## Plugin backend

A plugin with its own pages may need code that a page cannot run: database
drivers, network clients, file formats. `backend` declares one long-lived
process that serves only the plugin itself, independent of any build system,
language, or workspace:

```json
"pluginAPIVersion": 0,
"requires": { "backend": 0, "ui": 0 },
"permissions": ["backend.launch", "credentials.store", "ui.contribute", "ui.web"],
"backend": { "launch": { "kind": "packaged", "path": "bin/backend" }, "arguments": ["--state", "${stateDir}"] }
```

- `backend` holds exactly the [process launch](#process-start) fields, with the
  same templates and install review; the review lists it as `packagedBackend`,
  `systemCommandBackend`, or `runtimeBackend`. It needs `requires.backend: 0`
  and the `backend.launch` permission. `fixtures/backend/backend.plugin.json` is
  the example; the backend cases of `fixtures/manifest/invalid-manifests.json` are the
  rejections.
- It belongs to no workspace: `${workspaceStateDir}` is refused, and its
  writable state is `${stateDir}`. The host starts it with `${stateDir}` as
  root and working directory.
- The host keeps at most one backend process per plugin, starts it on the first
  trigger listed under [Backend lifecycle and workspace contexts](#backend-lifecycle-and-workspace-contexts),
  and ends it when the plugin is disabled, updated, or uninstalled, and when the
  host quits.
  Its consent is the install review: it needs no per-workspace prompt.
- The programs a backend starts end with it, whether the host ends the backend
  or it exits or crashes on its own. A backend may give a program a process
  group of its own, to stop it alone. On macOS and Linux a program that starts
  a session of its own (`setsid`), and on Windows one that leaves the backend's
  job, is not ended.
- The backend speaks the [plugin-function protocol](#plugin-functions) and may
  ask the host for the [host services](#host-services) its permissions grant.
  It owns no domain contract: it never answers `lithe/build/*` or VCS
  requests.
- A plugin publishes one archive per platform, so its packaged path does not
  vary by `${arch}`; a macOS archive may carry a universal binary.

### Backend lifecycle and workspace contexts

A backend may start without a page and learns about workspaces only through
contexts. `fixtures/backend/backend-workspace.plugin.json` is the example.

- It may start without a page. It needs at least one way to start: a web
  tool window (first page call), a `view` or `nativeView` in a window or
  settings region (first backend call), a [`processView`](#process-views) in a
  tool window or an application window (opening it), a
  [custom editor](#custom-editors) (opening a file in it), a `ui.commands[]` entry
  (its `onCommand:<id>` also starts the backend), a
  [commit action](#staged-changes-and-commit-actions) (pressing its button), a
  [file menu](#file-menus) (picking an entry), the `onWorkspaceOpen`
  event, a declared build system (`onBuildSystem:<id>`), or a provider the host queries: a toolchain or keymap import
  provider, a language server with `launch.kind: "backend"`, whose start
  asks the backend for its command line, or an [agent](#agents) whose native
  sessions, session records or configuration files the backend serves
  (`onAgent:<id>`), or another plugin: one that calls an
  [exported function](#cross-plugin-calls) or opens a
  [channel](#plugin-channels) of a point in `pluginExtensions`. A backend
  with none of them is `plugin.manifest.invalid`. Pre-feature hosts that do not
  yet support `onBuildSystem:<id>` backend activation reject a manifest whose
  `backend` relies solely on `onBuildSystem:<id>` with `plugin.manifest.invalid`.
- It is one process per plugin, shared by every open workspace and
  window, on the machine that runs Lithe, also for remote workspaces. No
  workspace is process state: each call names its workspace explicitly
  (a context, below), so `${workspaceStateDir}` is refused.
- Starting on `onWorkspaceOpen` or `onBuildSystem:<id>` never delays opening the workspace. The host
  starts such backends after the window is shown, one plugin at a time, and
  a backend that does not finish `initialize` within its initialize timeout
  is stopped and reported like any failed server start. A failed or
  disabled backend never blocks the workspace. Automatic `onBuildSystem:<id>`
  backend activation applies only in a trusted local non-standalone workspace
  once workspace detection matches a winning instance of the plugin's build
  system (not in safe mode, standalone files, or remote workspaces); other
  triggers (`onWorkspaceOpen`, pages, commands, and providers) retain their
  existing workspace scope.
- The `workspace.metadata` permission grants the
  [`workspace` host service](#workspace-contexts-and-capability-discovery).
  It reveals the open workspaces' names, root folders and IDs, their
  authority, and the plugin's per-workspace state directory; it reads no
  file content.
- For `onWorkspaceOpen`, pages, commands, and provider triggers, activation is
  gated only by the plugin being installed, enabled, and reviewed; automatic
  `onBuildSystem:<id>` backend activation additionally requires a trusted local
  non-standalone workspace. A build operation that runs project code also needs
  a trusted workspace (see [Workspace trust](#workspace-trust)); any other
  operation that runs or changes something asks the user per operation, as the
  host's own controls do.

## Agents

> Core no longer runs agents. The Agent Manager module took over sessions,
> records, usage, the library and providers, and an agent plugin connects to it
> through its [adapter protocol](https://github.com/1lck/Lithe-IDEA/blob/main/module/agent-manager/protocol/README.md),
> which reuses the fields and messages of this section. Where this section says
> Core, read the module. A plugin that declares `agents` in its manifest is
> still validated, but Lithe does not run its agents.

`agents` (requires `agents: 0` in `requires` and the `agents.run`
permission) declares the agent command-line tools a plugin drives: coding
agents such as a chat CLI that edits the workspace. Core knows no agent.
The plugin names the tool, how a session of it starts, and where the tool
keeps its own session files; Core owns every process, every consent and
every record. `fixtures/agents/agents.plugin.json` is the example,
`fixtures/agents/terminal-agent.plugin.json` an agent without a backend, and
the agent cases of `fixtures/manifest/invalid-manifests.json` are the
rejections.

```json
"requires": { "agents": 0, "backend": 0 },
"requiresTools": ["example-agent"],
"permissions": ["agents.run", "agents.native", "agents.sessions.read", "backend.launch"],
"activationEvents": ["onAgent:example"],
"agents": [{
  "id": "example",
  "displayName": "Example Agent",
  "tool": "example-agent",
  "native": { "function": "example.launch" },
  "terminal": { "arguments": [] },
  "update": { "arguments": ["update"] },
  "latestVersion": { "function": "example.latestVersion" },
  "install": { "url": "https://example.com/agent/install" },
  "sessionSources": [{
    "id": "projects",
    "roots": ["${env:EXAMPLE_HOME}/sessions", "${userHome}/.example/sessions"],
    "include": ["**/*.jsonl"],
    "format": "jsonLines",
    "scan": "example.sessions.scan",
    "read": "example.sessions.read"
  }]
}]
```

### Agent declarations

| Field | Meaning |
| --- | --- |
| `id` | 1–64 bytes of lowercase ASCII letters, digits and `-`, not starting or ending with `-`; unique in the plugin. |
| `displayName` | 1–64 characters without leading or trailing spaces or control characters. |
| `icon` | Optional [UI icon](#ui-icons). |
| `tool` | One of the plugin's `requiresTools`: the only executable any form of the agent runs. The host discovers it and probes its version like any other tool, so a session always runs the CLI the user installed, never a path the plugin chooses. |
| `native` | `{function, timeoutMilliseconds?, imageTypes?}`: a [native session](#native-sessions). `function` is a backend function that answers the command line; Core waits `timeoutMilliseconds` (1000–120000, default 15000) for it. `imageTypes` lists the image types the CLI takes as images in a prompt, distinct values of `image/png`, `image/jpeg`, `image/gif` and `image/webp`; Core sends any other attachment, and every attachment to an agent without it, as a file link. |
| `acp` | `{arguments}`: runs `tool` with these arguments as an Agent Client Protocol server. See [Limits of version 0](#limits-of-version-0). |
| `terminal` | `{arguments, resumeArguments?}`: runs `tool` with `arguments` in a host terminal, the CLI's own interactive interface. `resumeArguments`, 1–64 arguments, continue one recorded session instead: every `${sessionID}` in them becomes the session's ID; it occurs at least once and no other `${` appears. See [Continuing a recorded session](#continuing-a-recorded-session). |
| `update` | `{arguments}`, nonempty: runs `tool` with these arguments to update the CLI, after the user confirms. A CLI without a self-update command declares none. |
| `latestVersion` | `{function}`: a backend function that looks up the newest published version of the CLI. See [CLI versions and installation](#cli-versions-and-installation). |
| `install` | `{url}`: the page that explains how to install the CLI, which the host opens in the browser when the user asks. The commands that install it are the plugin's [command installers](#command-installers). |
| `sessionSources` | Up to four [session sources](#session-records): where the CLI keeps its session files and the backend functions that parse them. |
| `configuration` | Where the CLI keeps the instructions, skills, MCP servers and hooks the [agent library](#agent-configuration) manages, and the backend functions that read and edit its files. |
| `usage` | `{rateLimits?, exchangeRates?, customPrices?, rateLimitAlerts?}`: the [usage features](#usage-features) the plugin implements for the agent. `rateLimits` and `exchangeRates` are backend functions; `customPrices` and `rateLimitAlerts` are `true` when the user may set prices for the agent's models or alerts on its rate-limit windows. At least one is declared; a feature left out is one the host shows as unsupported. |

- A plugin declares at most eight agents; the host shows them sorted by
  `id`. Each agent declares at least one of `native`, `acp` and `terminal`.
- `acp`, `terminal` and `update` hold at most 64 arguments of at most 4 KiB
  each, without NUL. Arguments are fixed: they take no templates, except
  `${sessionID}` in `terminal.resumeArguments`.
- A function ID is dot-separated lowerCamelCase segments, as in
  [plugin functions](#plugin-functions). `native`, `sessionSources`,
  `latestVersion`, the `read` and `edit` of `configuration` and the functions
  of `usage` are served by the plugin backend, so they need `backend`.
- `install.url` is an `https` URL with a host, at most 2048 bytes, without a
  user or password, fragment, space or control character; a query is
  allowed.
- Every rejection is `plugin.manifest.invalid` with `field` naming the
  place, such as `agents[0].tool` or `agents[0].sessionSources[1].include[0]`.

The install review lists one program per form: `kind: "agent"` with
`agentID`, `tool`, `form` (`native`, `acp`, `terminal` or `update`), and
`launchFunction` for `native` or the fixed `arguments` otherwise, with
`resumeArguments` (the template, `${sessionID}` kept) for a `terminal` that
declares them; one `kind: "agentLatestVersion"` entry per agent that
declares `latestVersion`, with `agentID`, `tool` and `function`, since the
function reaches the network; and one
`kind: "agentSessions"` entry per source with `agentID`, `tool`, `source`,
`roots`, `include`, `convert` when declared and `paged` only when true; and one
`kind: "agentConfiguration"` entry per agent
that declares `configuration`, with `agentID`, `tool`, `instructions?`,
`skills?` (their roots), `files` (`{id, roots}`) and `editable` (whether it
declares `edit`). The user sees every directory and file the plugin asks to
read or change before installing it.

### Agent permissions and activation

| Permission | Required when | Grants |
| --- | --- | --- |
| `agents.run` | `agents` is not empty | Core may run each agent's tool in the declared forms, after the user starts a session or confirms an update |
| `agents.native` | an agent declares `native` | `lithe/host/agents/write`, `lithe/host/agents/report` and the `lithe/host/agents/did*` notifications, only for the plugin's own sessions |
| `agents.sessions.read` | an agent declares `sessionSources` | after the user consents, the backend parses session lines and may receive raw paths for `convert` |
| `agents.usage.read` | the backend sums agent usage; needs `backend` | `lithe/host/agents/usage`: numbers and model names of the agents the user enabled, no conversation text, titles, session IDs or directories |
| `agents.configuration` | an agent declares `configuration` | after the user consents, Core reads and changes the declared instruction file and skills directory, the backend reads the declared files and edits staged copies; every change is one the user chose |

A missing permission is `plugin.permission.undeclared`; a permission no
agent needs is `plugin.manifest.invalid` (`"<permission> is declared, but no
agent needs it."`). `agents.usage.read` is the exception, since a plugin
without agents of its own may read the totals. Every agent that declares
`native`, `sessionSources`, `latestVersion`, a `configuration` with `read` or
`providers`, or a `usage` with `rateLimits` or `exchangeRates` needs the
activation event `onAgent:<id>`, and
the event is refused for an agent that needs no backend
(`plugin.activation.invalid` either way): a terminal-only or
ACP-only agent runs only its tool, and a plugin of such agents alone needs no
`backend`. `onAgent:<id>` is one of the ways a
[backend](#backend-lifecycle-and-workspace-contexts) starts: the host starts
the backend before it starts a native session of the agent, syncs its
records, reads its configuration files, checks its newest version or calls a
usage function.

### Host commands

The host loads every installed plugin with `agents.configure { plugins:
[{manifest, grantedPermissions}] }` (at most 1024), again whenever a plugin
is installed, updated, enabled, disabled, removed or its grants change. Core
validates each manifest itself, keeps the grants the manifest declares, and
answers `{agents, rejected: [{pluginID, code, message}]}`. `agents.catalog`
answers `{agents}` again. Each entry is `{pluginID, agentID, displayName,
tool, modes, forms, readsSessions, checksLatestVersion, mayRun,
mayReadSessions, icon?, imageTypes?, terminalArguments?, update?, install?,
sessionRootVariables?, configuration?, mayConfigure?}`: `modes` lists
`native` and `acp`, `forms` lists `conversation` and `terminal`,
`checksLatestVersion` says whether the agent declares `latestVersion`,
`imageTypes` is the native declaration's list when it has one, and
`sessionRootVariables` names the environment variables the session and
configuration roots read. `install` is `{installers, url?}` for an agent
that declares `install` or whose `tool` a command installer of its plugin
provides: `installers` are those installers' IDs in declaration order, and
`url` is the declared page. An agent
that declares `configuration` gives `configuration: {instructions, skills,
files, editable}`, which of them it declares and whether it declares `edit`,
and `mayConfigure`, whether its plugin is granted `agents.configuration`.
An agent that declares `usage` gives `usage: {rateLimits, exchangeRates,
customPrices, rateLimitAlerts}`, each `true` when the plugin implements the
feature, without the function IDs.

| Command | Payload | Result |
| --- | --- | --- |
| `agents.start` | `{pluginID, agentID, cwd, toolPath, rootURI?, resume?, workspaceTrusted, environment}` | `{session, mode: "native"}` |
| `agents.prompt` | `{session, text, attachments?, mode?, expectedTurn?}` | `{turn}` for `send`; `{turn, input}` for `steer` or `queue` (a queued `turn` is provisional until dispatch) |
| `agents.cancel` | `{session}` | `{turn}` |
| `agents.updateQueue` | `{session, remove?, move?: {input, to}, steer?, expectedTurn?, resume?}` | `{}` |
| `agents.respondQuestion` | `{session, request, answers?, cancelled?}` | `{turn}` |
| `agents.respondPermission` | `{session, permission, option}` | `{turn}` |
| `agents.setConfigOption` | `{session, option, value}` | `{}` |
| `agents.close` | `{session, idleMilliseconds?}` | `{}`, or with `idleMilliseconds` `{closed, reason?, retryAfterMilliseconds?}` |
| `agents.sessions` | `{}` | `{sessions}`: the live sessions |
| `agents.cliVersions` | `{agents: [{agent, installedVersion?, toolPath?}], check?}` | `{agents, updates}`; see [CLI versions and installation](#cli-versions-and-installation) |
| `agents.waitEvents` | `{after?, timeoutMilliseconds?, limit?, acknowledge?: [sequence]}` | `{events: [{sequence, session, event}], next, missed, recoveries: [{sequence, session, event}]}` |

- `agents.start`, `agents.prompt`, `agents.cancel`, `agents.updateQueue`,
  `agents.respondQuestion`, `agents.respondPermission` and
  `agents.setConfigOption` run only for a request whose origin is the user
  (`agents.userActionRequired`): a plugin cannot start a session, send a
  prompt, stop a turn, alter the queue, answer a question or permission
  request, or change a session setting.
- `agents.start` refuses, in this order: a request not from the user; a
  remote workspace (`agents.remoteWorkspace`); an untrusted one
  (`agents.untrustedWorkspace`); an agent no configured plugin declares
  (`agents.unknownAgent`); a plugin not granted `agents.run`
  (`agents.runNotGranted`); an agent without `native`
  (`agents.noNativeMode`); a fifth live session of the agent
  (`agents.tooManySessions`); a `cwd` that is not an existing absolute
  directory (`agents.invalidDirectory`); a `toolPath` that is not an
  executable file (`agents.toolNotFound`); a malformed `environment`
  (`agents.invalidEnvironment`); a `resume` outside 1–1024 bytes
  (`agents.invalidResume`); and a backend that is not running
  (`agents.backendUnavailable`).
- `toolPath` is the host's resolution of the agent's `tool`; Core never
  takes an executable from the plugin. `environment` is the environment the
  host gives tools (at most 256 variables; a name is 1–256 bytes without `=`
  or NUL, a value at most 32 KiB without NUL). The backend cannot add to it.
- `agents.prompt` takes at most 1 MiB of text, which may be empty only
  when the prompt carries attachments (`agents.invalidPrompt`), and refuses
  a second `send` while one runs (`agents.turnInProgress`). `mode` defaults
  to `send`; other modes are defined below. A host retry may include `retrySerial` only
  in `send` mode (`agents.invalidInputMode`). It must match the retained, retryable
  opening prompt, including its text and attachment paths (`agents.retryUnavailable`). `attachments` is
  the files, folders and images the user picked, pasted or dropped, in the
  user's order: at most 64 `{path}` (`agents.tooManyAttachments`), each an
  absolute path to an existing file or directory
  (`agents.invalidAttachment`). Core sets no size limit: like an ACP client
  it hands paths, not bytes, and the CLI reads each file the way it reads a
  file the user names. Core reads a file's first bytes, never trusting the
  file name, and describes it as an image when they are of a type the
  agent's `imageTypes` lists, and as a file link otherwise; a directory, an
  empty file and a file Core cannot read are file links. A refused prompt
  starts no turn. Attachment paths never reach logs or refusals. The host
  keeps a pasted image in its cache directory, never in the application
  package, and passes that path;
  `agents.cancel` refuses when no turn runs (`agents.noTurnInProgress`);
  `agents.respondPermission` refuses a request that is not pending or an
  option it does not offer (`agents.permissionNotPending`,
  `agents.unknownPermissionOption`). `agents.setConfigOption` picks a value
  of a setting the backend last reported with `configOptions`, also while a
  turn runs; it refuses a setting the backend did not report or a value it
  does not list (`agents.unknownConfigOption`, `agents.unknownConfigValue`).
  A prompt, cancel, answer or setting the backend does not take is
  `agents.backendUnavailable`. An unknown session is `agents.unknownSession`.
- `mode: "send"` starts a turn only when no turn runs and no input is queued;
  otherwise it is `agents.turnInProgress`. `mode: "steer"` targets the
  active turn and requires the exact `expectedTurn` plus the backend's
  `interactionCapabilities.steering`. A missing or stale turn is
  `agents.turnChanged`; an unsupported, stopping or already-reserved input
  is `agents.steeringUnavailable`. Core retains the content until the CLI
  confirms `inputResolved`; returning from the prompt command does not
  confirm the CLI accepted it. Unknown modes are `agents.invalidInputMode`.
- `mode: "queue"` appends to a FIFO of at most eight inputs and 4 MiB of
  retained text plus attachment metadata, including an input being
  dispatched (`agents.queueFull`). Queued content is in memory only.
  An idle, unpaused queue dispatches immediately; each completed turn
  dispatches its next entry. Failed, refused, limited or cancelled turns
  pause it and retain the remaining entries. `agents.updateQueue` changes
  at most one queued input, then clears the pause when `resume: true`:
  `remove` drops it; `move: {input, to}` puts it at zero-based position
  `to` of the queue without it, and a `to` past the end means last;
  `steer` with the exact `expectedTurn` takes it out of the queue and sends
  it to the active turn under the rules of `mode: "steer"`, keeping its
  `input` ID, so a refusal leaves it queued and a CLI rejection returns it
  to the draft. An input that already left the queue is
  `agents.inputNotQueued`. Two changes in one request, `steer` with
  `resume`, or `expectedTurn` without `steer` is
  `agents.invalidQueueUpdate`. The actual turn number is assigned at
  dispatch, never by the provisional queue result.
- `agents.cancel` is idempotent for the current turn: it marks `stopping`
  and pauses the queue before delivery. The turn ends only on a real
  `turnEnded` or session exit. Even a racing `completed` result cannot
  restart a stopped queue. A resume while stopping is `agents.turnStopping`.
  New queued input may be retained while stopping; it does not resume the queue.
- Ordinary prompt and cancel commands wait at most five seconds for
  backend transport delivery. A wait timeout means the reservation is
  accepted and its outcome remains with Core's worker; it is not permission
  to retry. Delivery failure is `agents.backendUnavailable`; Core retracts
  a queued dispatch to the queue head and pauses it. A full delivery worker
  is `agents.interactionBusy`. No runtime state lock is held across backend I/O.
- `agents.respondQuestion` reserves an answer to a pending request of the
  active, non-stopping turn. An absent, expired or already-reserved request
  is `agents.questionNotPending`. With `cancelled: false` (default),
  `answers` has exactly one `{question, options?, text?}` per question,
  unique offered option IDs, at most one choice unless `multiple`, and at
  most 16 KiB of UTF-8 text only when `allowText`. Every question needs a
  selection or nonblank text; malformed answers are
  `agents.invalidQuestionAnswer`. `cancelled: true` requires no answers and
  asks the backend to cancel this question, not the turn. The request stays
  visible in `answering` until `questionAnswered`: success removes it;
  failure releases the reservation and permits retry with the same draft.
- `agents.close` closes the CLI's standard input and ends the process after
  three seconds. With `idleMilliseconds` it ends only a session that nobody
  has used for that long and that the user can go on with later, and answers
  whether it did. Otherwise `closed` is `false`, the session goes on, and
  `reason` is `working` (a turn, a queued input or one on its way),
  `waitingForUser` (a permission request or a question), `notResumable` (the
  agent has recorded no session to resume), `recentlyActive` (with how long
  to wait in `retryAfterMilliseconds`), `commandsRunning` (a process of the
  CLI's process tree started after the agent first used a tool, so it may be
  the agent's work) or `processesUnknown` (the machine's processes could not
  be read). A session ended this way takes no more input at once and exits
  with the reason `idle`.
- `agents.waitEvents` waits at most `timeoutMilliseconds` (default 0, at
  most 30000) for events after `after` and returns at most `limit` (default
  256, at most 512). Ordinary replay retains at most 8192 events and 16 MiB
  of encoded payload plus envelope storage, evicting oldest first. `missed`
  is a boolean indicating an evicted sequence after `after`; an oversized
  event can be skipped entirely, and `next` still advances past the gap.
  Per-session `interactionState` snapshots are compacted to the latest one,
  separately from replay, until the session exits. Compaction does not set
  `missed`: the latest snapshot replaces all preceding action state. The
  host calls this off its UI thread.
- `recoveries` repeats rejected/unacknowledged steering input events until
  the owning host restores their drafts and explicitly includes their
  sequences in `acknowledge` (default empty, at most 512). A replay cursor,
  read by another window, or session exit never acknowledges a recovery.
  Recoveries may precede `after`; merge them by sequence and restore each
  once, independently of the output cursor. A future-cursor probe returns
  only the latest `next`, without recovering or consuming other windows'
  drafts. Recovery storage is reserved before steering is accepted: at most
  64 inputs / 16 MiB globally, including unresolved inputs. Exhaustion is
  `agents.interactionBusy` before delivery, leaving the new draft with the
  host. Success releases its reservation; rejection retains original content
  in memory until acknowledgement or runtime disposal. Recovery copies omit
  optional backend `message` prose, preserve controlled codes, and are not
  persisted. A host must flush acknowledgements after its last session exits.

The `terminal` form needs no command: the host runs `toolPath` with
`terminalArguments` in its own terminal, in the workspace directory, with
the same trust and remote checks. `update` runs `toolPath` with the update
arguments in a host terminal after the user confirms the command line.

### CLI versions and installation

The host shows each agent's installed CLI version, whether a newer one is
published, and how to install a CLI that is missing. Each side does what it
knows: the host's tool resolution finds the CLI (`toolPath`) and probes its
version, as for any tool; the plugin's `latestVersion` function looks up the
newest version where the CLI is published; Core decides when the plugin is
asked, checks and keeps the answer, compares the versions and lists the
update commands. Core runs no command and reaches no network itself.

`agents.cliVersions` takes:

| Field | Meaning |
| --- | --- |
| `agents` | 1–64 `{agent, installedVersion?, toolPath?}`, each agent once. `agent` is `<pluginID>/<agentID>`. `installedVersion` is the version the host's tool resolution read: 1–64 bytes of ASCII letters, digits, `.`, `-`, `_` and `+`. `toolPath` is the absolute path of the CLI the host resolved, at most 4096 bytes, without NUL. The host leaves both out for a CLI it did not find. |
| `check` | `cached` (the default) answers from what Core keeps and asks no plugin. `ifStale` asks for each agent whose last answer is missing or at least six hours old, unless its last check failed less than 15 minutes ago; the host sends it when the user opens its agents page, and may let the user turn that off. `now` asks for every agent named, and is accepted only from a request whose origin is the user. Core never checks on its own or on a timer. |

It answers, for example:

```json
{
  "agents": [{
    "agent": "dev.example.agents/example",
    "pluginID": "dev.example.agents",
    "agentID": "example",
    "displayName": "Example Agent",
    "checksLatestVersion": true,
    "mayRun": true,
    "installedVersion": "1.4.0",
    "latest": {
      "version": "1.5.0",
      "checkedAtMs": 1764806400000,
      "stale": false,
      "publishedAtMs": 1764633600000,
      "releaseNotesUrl": "https://example.com/agent/releases/1.5.0"
    },
    "comparison": "older",
    "updateAvailable": true,
    "update": { "arguments": ["update"] }
  }],
  "updates": [{
    "agent": "dev.example.agents/example",
    "displayName": "Example Agent",
    "from": "1.4.0",
    "to": "1.5.0",
    "arguments": ["update"]
  }]
}
```

- `agents` follows the request's order. `latest` is the last answer for this
  installation: `checkedAtMs` is when the plugin answered and `stale` turns
  true six hours later; it is absent until a check answered and for an agent
  without `latestVersion` (`checksLatestVersion: false`), which is never
  asked. `comparison` and `updateAvailable` are given when both versions are
  known. `update` is the declared update command. `checkFailed: {code, atMs}`
  reports the last failed check; `latest` keeps the answer before it.
- `updates` lists, in request order, every agent that is `older` than the
  newest version, declares `update` and whose plugin is granted `agents.run`:
  what "update all" runs. The host shows the list, and after the user
  confirms it runs each in its terminal one after another, as an agent's
  `update` (`toolPath` with the arguments). Core runs none of them. The host
  then probes the versions again and reads with `cached`.

Core compares the installed version with the newest one as semantic
versions: an optional leading `v` or `V`, one to four dot-separated decimal
numbers of at most 19 digits (a missing number is 0, so `1.5` is `1.5.0`),
an optional `-` pre-release of dot-separated identifiers of ASCII letters,
digits and `-`, and an optional `+` build, which is ignored. Precedence
follows Semantic Versioning 2.0.0, section 11. `comparison` is `older` (an
update), `same` or `newer` (such as a pre-release of the next version). When
either version does not read this way, Core compares the two as text,
without the `v`, and answers `same` or `different`; `different` is never an
update. `fixtures/agents/cli-versions.json` holds the cases.

Core keeps the answers in memory, for the life of the Core process, one per
agent. An answer is valid only for the plugin version, the function and the
`toolPath` it was asked for, so another plugin build or another installation
of the CLI is asked again; `agents.configure` drops the answers of agents
that are gone or no longer declare `latestVersion`. Nothing is written to
disk. One check of an agent runs at a time: a request that finds one running
waits for it, at most 35 seconds, and uses its answer. Checks of different
agents run in parallel.

The `latestVersion` function receives `{agentID, installedVersion?,
toolPath?, timeoutMilliseconds, maximumResponseBytes}` and Core waits 30
seconds for it. It looks the newest version up where the CLI is published,
within `timeoutMilliseconds` (20000) for the whole exchange and reading at
most `maximumResponseBytes` (1 MiB), with the proxy and certificates the CLI
itself would use. `toolPath` and `installedVersion` tell it how the CLI was
installed and so where it updates from, such as the registry of a package
manager or the vendor's release feed. The function only reads: it never
runs the update, and it reaches the network for nothing else. It answers:

```json
{
  "format": "litheAgentLatestVersion",
  "version": 0,
  "latest": "1.5.0",
  "publishedAtMs": 1764633600000,
  "releaseNotesUrl": "https://example.com/agent/releases/1.5.0"
}
```

`latest` is a version of 1–64 bytes as `installedVersion` is;
`publishedAtMs` is the release time in milliseconds since the Unix epoch,
1 to 2^53 − 1; `releaseNotesUrl` is a page under the rules of `install.url`.
An unknown field, another `format` or another `version` breaks the answer.

`agents.cliVersions` refuses the whole request with:

| Code | When |
| --- | --- |
| `agents.invalidPayload` | The payload does not have this shape, including an unknown field or `check`. |
| `agents.userActionRequired` | `check: "now"` from a request the user did not start. |
| `agents.invalidVersionQuery` | `agents` is empty or names more than 64, names an agent twice, or holds a malformed `installedVersion` or `toolPath`. |
| `agents.unknownAgent` | No configured plugin declares an agent named. |

A check that fails is not a refusal: the agent's `checkFailed.code` says
why, and `ifStale` waits 15 minutes before it asks again.

| Code | When |
| --- | --- |
| `agents.runNotGranted` | The plugin is not granted `agents.run`, so `ifStale` and `now` do not ask it. Core reports it and does not keep it. |
| `agents.backendUnavailable` | The plugin backend is not running. |
| `agents.latestVersionFailed` | The function failed or did not answer in time. |
| `agents.invalidLatestVersion` | The answer breaks the rules above. |

Logs carry the plugin and agent IDs, the check, the comparison, counts,
durations and these codes, with the plugin call's own failure code; never
a version, a path or a URL: `agent.versions.check_finished`,
`agent.versions.check_failed`, `agent.versions.read_finished` (debug) and
`agent.versions.read_failed`.

A CLI the host's tool resolution does not find is not installed, and the
catalog's `install` says what the host offers for it. Each of `installers`
goes through the [installation steps](#installation-steps):
`plugins.commandInstallers.requirements` lists the agent with them and
`plugins.commandInstallers.plan` expands the one the user picks, which the
host shows and runs after the user confirms, then resolves the tool again.
`url` is opened in the browser. An agent with neither has no `install`, and
the host shows only that the CLI is missing.

### Native sessions

A native session runs the CLI's own machine interface, such as a JSON-lines
stream on standard input and output. Core starts and owns the process; the
plugin backend only translates between the CLI's lines and Lithe's events:

1. Core calls `native.function` through `lithe/function/invoke` with params
   `{agentID, cwd, resume?}`. The backend answers `{executable: {kind:
   "tool", tool}, arguments}`: `tool` must be the agent's `tool`, and
   `arguments` holds at most 1024 strings of at most 32 KiB without NUL. An
   answer with `environment` or `env` is `plugin.agents.launchEnvironment`,
   another tool is `plugin.agents.undeclaredTool`, any other malformed
   answer is `plugin.agents.invalidLaunch`; a function that fails or times
   out is `agents.launchFailed` or `agents.launchTimeout`. The launch carries
   no environment, so a plugin cannot redirect the CLI's model traffic or
   inject credentials.
2. Core starts `toolPath` with the arguments in `cwd` and the host's
   environment (`agents.processStartFailed` when it cannot), then sends
   `lithe/host/agents/didStart`. If the backend does not take it, Core ends
   the process and refuses with `agents.backendUnavailable`.
3. Core forwards each line the CLI writes to standard output with
   `didOutput`; the backend translates them and reports events with
   `lithe/host/agents/report`. It writes to the CLI's standard input with
   `lithe/host/agents/write`.
4. A prompt, running-turn input, question answer, cancel, permission decision
   or setting change reaches the backend as `didPrompt`,
   `didAnswerQuestion`, `didCancel`, `didDecidePermission` or
   `didSetConfigOption`; the backend writes what the CLI expects. `didExit`
   follows the end of the process.

Notifications Core sends (the host may not send them):

| Notification | Params |
| --- | --- |
| `lithe/host/agents/didStart` | `{session, agentID, cwd, resume?, toolCommands?, composerItems?}` |
| `lithe/host/agents/didOutput` | `{session, lines}` |
| `lithe/host/agents/didPrompt` | `{session, turn, text, attachments?, references?, mode?: "steer", input?}`; `mode` and `input` occur together only for running-turn input |
| `lithe/host/agents/didCancel` | `{session, turn}` |
| `lithe/host/agents/didAnswerQuestion` | `{session, turn, request, answers: [{question, options, text}], cancelled}` |
| `lithe/host/agents/didDecidePermission` | `{session, turn, permission, option}` |
| `lithe/host/agents/didSetConfigOption` | `{session, option, value}` |
| `lithe/host/agents/didExit` | `{session, exitCode?}` |

- `didStart` carries `toolCommands: true` when Core takes a `command` on
  `toolCall` events (see below). A backend sends `command` only to a session
  whose `didStart` said so; Core revisions without it reject the field and
  refuse the whole report.
- `didStart` carries `composerItems: true` when Core accepts the
  `composerItems` event and can send `didPrompt.references`. Omitted or false
  means unsupported. A backend reports composer items only after this flag;
  it otherwise keeps its original text-only command handling. See
  [Composer items and prompt references](#composer-items-and-prompt-references).
- `didOutput` carries at most 64 lines or 4 MiB per notification, in order.
  A line longer than 16 MiB is dropped and the host receives the event
  `outputLineDropped`; a notification the backend does not take ends the
  session as failed.
- `didPrompt` carries `attachments` only when the prompt has them, in the
  user's order, the way an ACP client sends prompt content:
  `{type: "image", path, name, uri, mimeType}` for an image, `mimeType`
  being the type Core read from the file, and `{type: "file", path, name,
  uri}` for a link to any other file or a directory, like ACP's
  `resource_link`. `name` is the file or directory name and `uri` the
  path's `file:` URI, ending in `/` for a directory. The backend hands each
  image to the CLI in the CLI's own form, by path when the CLI reads files
  itself or by reading the file, and scales an image down rather than
  failing the turn when the CLI's model takes smaller ones; it names each
  file link in the prompt text as `[@name](file:///…)`, so the CLI reads it with
  its own tools. The file may change or be gone after Core described it; a
  backend that reads it fails the turn when it is gone.
- `didSetConfigOption` carries a setting and value the backend last
  reported. The backend applies it when the CLI can take it, which may be
  the next turn, and reports `configOptions` again with the new current
  value; when the CLI refuses it, the backend reports the unchanged settings
  and a `notice`.
- `didPrompt` without `mode` starts a new turn, including a queued prompt.
  With `mode: "steer"`, it must target the CLI's still-active turn and
  preserve that turn's identity. The backend reports `inputResolved` only
  after the CLI accepts or rejects it. Never emulate steering by starting
  a new turn or by acknowledging a write before the CLI responds.
- `didAnswerQuestion` contains opaque IDs from `questionRequested`. The
  plugin maps them back to the CLI's original request and option values.
  Its handler succeeds only once the response is delivered to the CLI;
  official SDKs then report `questionAnswered` automatically (false on
  handler failure). Do not also report this acknowledgement in the handler.
- `didExit` is not sent when the session ended because the backend did.
- The official SDKs route these notifications to one handler per session,
  in order, and report `turnEnded` with reason `failed` when the handler
  cannot be made or a prompt fails. Fixture:
  `fixtures/agents/native-session.json`.

Host methods the backend sends (service `agents`; Core answers them, the
host never sees them):

| Method | Permission | Params | Result |
| --- | --- | --- | --- |
| `lithe/host/agents/write` | `agents.native` | `{session, lines}` | `{}` |
| `lithe/host/agents/report` | `agents.native` | `{session, events}` | `{}` |
| `lithe/host/agents/usage` | `agents.usage.read` | `{sinceMs?, untilMs?, groupBy, utcOffsetSeconds?, hourAnchorMs?}` | `{sinceMs, untilMs, summaries, speeds, rateLimits}` |

- `write` takes 1–256 lines of at most 16 MiB together, none with a line
  break; Core adds the newline. Lines over 16 MiB are `-32602`. This bound
  replaces `hostRequestBytes`, so one line can carry a prompt's images in
  base64. The serialized request is refused with `-32014` only above 32 MiB,
  which leaves room for JSON escapes. More than 64 writes waiting for the CLI is
  `-32014`; a session that ended, or one another backend owns, is `-32016`.
- `report` takes exactly `session` and 1–256 `events`. The events are
  checked together: when one is refused, none is applied (`-32602`). An
  event of a turn that is not the active one is `-32019`; more than 16
  pending permission requests is `-32014`.
- `usage` sums the [session records](#session-records) of the agents whose
  records the user enabled, grouped by `hour`, `day`, `agent` or `model`, between
  `sinceMs` and `untilMs` (default the 30 days before tomorrow, at most 366
  days; `utcOffsetSeconds` within ±14 hours sets the local calendar boundary).
  With `groupBy: "hour"`, each summary uses `key: {kind: "hour", startMs}`.
  The start is an absolute Unix millisecond timestamp. By default the buckets
  start on the hour at the given fixed offset (UTC if omitted). Optional
  `hourAnchorMs` aligns hour boundaries to the given Unix millisecond instant.
  For a rolling window, set it to `sinceMs`. Each bucket spans 3,600,000 ms;
  the filter includes starts at `sinceMs` and excludes starts at `untilMs`.
  Only occupied buckets are returned, oldest first. An anchor on another
  grouping is invalid. Older hosts reject the new grouping or field.
  `speeds` ranks the models of the same calls by median output speed.
  `rateLimits` holds the latest quota windows of the agents the user may run
  or read. While the records are being written the answer is `-32020`; before
  they are opened, `-32601`; a failed read, `-32603`. It never carries
  conversation text, titles, session IDs or working directories.
- Other refusals follow [Host services](#host-services): an ungranted
  method is `-32010`, malformed params `-32602`.

Session events (`report`'s `events[]`, each tagged by `kind`):

| Kind | Fields |
| --- | --- |
| `session` | `agentSessionID, model?, effort?, agentVersion?`: the CLI's own session, for resume and the records |
| `message` | `turn, role` (`assistant` or `thought`), `messageID, text, delta`: `delta: true` appends `text` to the message |
| `toolCall` | `turn, toolCallID, status` (`pending`, `inProgress`, `completed`, `failed`), `toolKind?` (`read`, `edit`, `delete`, `move`, `search`, `execute`, `think`, `fetch`, `other`), `title?, command?, locations?` (at most 64 `{path, line?}`), `diff?` (`{path, oldText?, newText}`), `output?` |
| `plan` | `turn, entries`: at most 256 `{content, status}` |
| `permissionRequested` | `turn, permission, title, toolCallID?, options`: 1–8 `{id, label, optionKind}` with unique IDs, `optionKind` one of `allowOnce`, `allowAlways`, `rejectOnce`, `rejectAlways` |
| `usage` | `turn?, model?, tokens, contextUsed?, contextWindow?, costUsd?` (finite, not negative) |
| `rateLimits` | `windows`: 1–8 `{id, label?, usedPercent (0–100), windowMinutes?, resetsAtMs?}`, `plan?` |
| `turnEnded` | `turn, reason` (`completed`, `cancelled`, `maxTokens`, `maxTurns`, `refused`, `failed`), `message?` |
| `notice` | `level` (`info`, `warning`, `error`), `text, code?` |
| `configOptions` | `configOptions`: at most 16 `{id, name, description?, category?, currentValue, options}`, `category` one of `model`, `thoughtLevel`, `mode`, `options` 1–128 `{value, name, description?}` |
| `composerItems` | `items`: at most 512 `{id, kind: "command" \| "skill" \| "mcp", name, description?, argumentHint?, source?}`; no turn; replaces the previous list, including an empty list |
| `interactionCapabilities` | `steering?, questions?`, both default false; replaces the session's supported interactions |
| `questionRequested` | `turn, request, questions`: 1–8 `{id, title, text, options?, multiple?, allowText?}`, `options` at most 16 `{id, label, description?}` |
| `questionClosed` | `turn, request`: withdraws a pending question batch |
| `questionAnswered` | `turn, request, accepted`: confirms delivery of a reserved answer; emitted by the official SDKs |
| `inputResolved` | `turn, input, accepted, code?, message?`: confirms or rejects the reserved running-turn input; `code` is one of `plugin_error`, `internal_error`, `panic`, `cancelled` |

Running-turn input is identified only by notification method
`lithe/host/agents/didPrompt` together with `mode: "steer"` (the Rust SDK
decodes precisely that pair into its `Notice::Steer` variant). On a steering
handler failure all four SDKs report `inputResolved` with the controlled
failure `code`, delegating the single terminal diagnostic to Core instead
of also logging a handler failure. A CLI refusal may omit `code`, in which
case Core records `agents.inputRejected`. `cancelled` restores the input
without an error diagnostic. `message` is for display only and never logged.
Question-answer handler failures remain diagnosed by the SDK.

Only advertise interaction capabilities the CLI really supports. Questions
are plain text forms, never a way to collect passwords or credentials;
secret questions must be rejected by the plugin rather than converted to
text input. At most eight question batches may be pending. Request IDs,
question IDs and option IDs are opaque; request IDs are unique while
pending, question IDs within their batch, option IDs within their question.
Titles and option labels are 1–1024 bytes, question bodies and answers at
most 16 KiB, descriptions at most 4 KiB. A question with no options must
allow text. `multiple` and `allowText` default false; missing options and
descriptions default to empty. Requests belong to the active turn and are
cleared on turn end, withdrawal or exit. Expired or duplicate delivery
acknowledgements are `-32019`; they cannot consume another pending input.
All report objects remain strictly decoded, including the controlled
`inputResolved.code` values. A refused report applies nothing.

These are additions within API-45, `agents` 0 and `litheFunctions` 0;
`pluginAPIVersion` and `schemaVersion` remain 0. The first Core revision
and desktop release containing these interactions have not been published;
use matching Core/SDK sources for local development. Older Core revisions
strictly reject the new events and command fields, so capability version 0
alone does not prove support. A plugin targeting them must retain its
original interactions and handle rejection before advertising the extension.

- Labels and IDs are 1 byte to 1 KiB; texts at most 1 MiB.
- `configOptions` lists the settings of the session the user may change,
  as the session config options of the Agent Client Protocol (ACP's
  `thought_level` is `thoughtLevel`). Setting IDs are unique, values unique
  within a setting, and `currentValue` is one of the setting's values; a
  `thoughtLevel` setting lists its values from least to most. Each report
  replaces the last; an empty list withdraws them. The event names no turn
  and may come at any time. The host shows `model` and `thoughtLevel`
  settings by the model picker and the others as menus.
- `command` is the command line an `execute` call runs, as its shell sees
  it, 1 byte to 1 MiB; `title` then says in plain words what the command is
  for, such as the description the CLI gave it. A CLI that has no such
  description leaves `title` out or sets it to the command. Send `command`
  only when `didStart` carried `toolCommands: true`. The host shows the title
  as the step's heading and the command in its command card, and falls back
  to the title alone without `command`. This is an addition within API-45
  and `agents` 0.
- `message`, `toolCall`, `plan`, `permissionRequested` and `turnEnded` name
  the active turn; a `usage` turn is at most the latest one. `turnEnded`
  ends the turn and drops its pending permission requests.
- Only the user answers a permission request, with one of its options.
  Core sends the decision to the backend; the backend never decides.

Besides the backend's events, `agents.waitEvents` carries Core's own:
`started {pluginID, agentID, mode, resume?}`, `turnStarted {turn}`,
`permissionDecided {turn, permission, option}`, `outputLineDropped`, a
`turnEnded` with reason `failed` when `didPrompt` cannot be delivered, and
`exited {reason, exitCode?, stderrTail?}`, where `reason` is `exited`,
`closed`, `idle`, `failed` or `backendEnded` and `stderrTail` is the last 8 KiB the
CLI wrote to standard error.

Valid `questionRequested` events for the active stopping turn are checked for
shape, bounds, capability and turn identity, then suppressed without becoming
pending or reaching the host. A withdrawal for that turn may follow without
finding a pending question. Neither event prevents a same-batch `turnEnded`
from completing Stop. Malformed or foreign-turn events still reject the whole
report; reserved answer delivery confirmations keep their normal validation.

Core also emits `interactionState {activeTurn, canPrompt, canSteer, canQueue,
canStop, stopping, paused, queue, questions, steering, answering}` when an
interaction changes, not for token deltas. `activeTurn` is 0 when idle;
`queue` and `steering` carry `{id, text, attachments, references?}` (`steering` is null
when absent), `questions` carries pending request objects, and `answering`
lists request IDs awaiting delivery confirmation. `agents.sessions` includes
the same projection as `interaction` for each live session. The host renders
these action flags instead of deriving its own queue or stop state.

A queued prompt adds `promptDispatched {turn, input, content}` before
`turnStarted`; `promptRetracted {turn, input}` removes it if delivery fails.
`inputResolved` exposed to the host includes the original `content`, so an
accepted steer appears in the current turn and a rejected or unacknowledged
one returns to the draft, once. A turn ending or session exiting before
acknowledgement restores this input. `interactionFailed {method, code}`
reports asynchronous transport failures. Content never enters diagnostics.
Shared application fixture: [`turn-interaction-v1.json`](https://github.com/1lck/Lithe-IDEA/blob/main/module/agent-manager/testdata/turn-interaction.json).

### Composer items and prompt references

These are compatible additions within API-45, `agents` 0 and
`litheFunctions` 0. `pluginAPIVersion` and `schemaVersion` remain 0. No new
permission or plugin method is introduced: reporting still needs
`agents.native`, applies only to the backend's own live session, and follows
the existing atomic report rules. Older Core revisions reject the unknown
event; the backend must wait for `didStart.composerItems: true`. Matching
Core and SDK sources provide this extension before its first desktop
release; the first released host version has not been assigned.

The backend may report `{kind: "composerItems", items: [...]}` immediately
after startup or at any later point, without an active turn. Every report
replaces the session's complete list; `items: []` withdraws all candidates.
There is no `turn` field. Core retains this state for the live session and
publishes the event through `agents.waitEvents`, the `composerItems` field of
`agents.sessions`, and the conversation projection header. Before any report
the field is absent; after an empty report it is an empty array. It is
cleared on exit and is not written to the recorded-session cache.

| Item field | Rule (all string lengths are UTF-8 bytes) |
| --- | --- |
| `id` | Required, 1–256 bytes; opaque; unique per `kind` within the report. The same ID may occur in different kinds. |
| `kind` | Required, exactly `command`, `skill` or `mcp`. |
| `name` | Required, 1–128 bytes, no leading `/` or `$`, no Unicode whitespace or control character. Used literally as the insertion token. |
| `description` | Optional string, 0–1024 bytes. |
| `argumentHint` | Optional string, 0–256 bytes, for display only; not appended automatically. |
| `source` | Optional string, 0–64 bytes; an **opaque display label**, not an enum or a trust assertion. Examples are `builtin`, `user`, `project`, `plugin`, `mcp` and Core's fallback label `library`. |

Unknown fields, missing required fields, explicit nulls, wrong types, invalid
names, byte lengths or repeated `(kind, id)` pairs are
`plugin.host.invalidParams` (JSON-RPC `-32602`). More than 512 items is
`plugin.host.limitExceeded` (`-32014`). Neither refusal applies any event in
the batch. Error messages may identify the event index and failed rule,
never an item ID, name or other payload text. Existing permission, session
ownership and turn checks keep their existing codes. Correct the payload
before retrying; blindly retrying an unchanged invalid report cannot succeed.

The desktop calls Core's `agents.composerAnalyze {text, cursor}` and
`agents.composerSuggest {text, cursor, session?, agent?, limit?}` rather than
implementing trigger parsing or matching in its platform layer. `cursor`,
`replaceStart`, `replaceEnd` and `matchSpans` are **UTF-8 byte offsets** (end
exclusive). Text is at most 1 MiB; cursor must be a character boundary in
`0..=text.len()`. At the start of a whitespace-delimited token, `/` selects
commands, `$` or Chinese Shift+4 `¥` selects skills and MCP, and `@` selects
files. A marker embedded in another token, such as an email address or URL,
is inactive. The query runs from the marker to the cursor without whitespace;
replacement includes the complete token, including any suffix after the
cursor. File discovery stays with the host's existing file picker; suggestion
returns no candidates for `@`.

For commands and resources, a live session's most recent reported list is
authoritative, including an empty one. Before the first report, or before a
session starts, an `agent` catalog key enables fallback to that agent's
enabled commands, skills and MCP servers through the existing agent library
reader, its configuration grant and bounded files. With a session, Core
derives the agent key; if both are supplied they must agree. No library
configuration or no configuration grant yields no candidates. Fallback reads
configuration only and starts no agent process or conversation. It never
invents built-in commands or reads command bodies for matching.

Suggestions return `analysis`, `source` (`session`, `library` or `none`),
and `items`. Each item adds `matchSpans: [[start, end], ...]` in its name and
`insertText`. Matching uses Unicode lowercase, ranked prefix before
substring before ordered subsequence, then lowercase name, original name,
kind and ID for stable ties. The limit defaults to 50 and is 1–50.
`command` inserts `/<name> `; both `skill` and `mcp` insert `$<name> `,
including when the user typed `¥`. The desktop replaces the returned byte
range and tracks `{kind, id, name}` for each selection.

`agents.prompt` accepts optional `references: [{kind, id, name}]` for every
input mode. At most 64 references are accepted, with the same kind, ID and
name rules as above; unknown fields and explicit nulls are invalid. Core
reconciles them against the final text before any dispatch or queue change:
the complete whitespace-delimited token `/<name>` for a command or `$<name>`
for a skill/MCP must still exist. Token comparison is case-sensitive;
punctuation attached to it is part of that token. Deleted tokens are removed,
duplicates by `(kind, id)` are removed, and selection order is preserved.
`agents.composerReconcile {text, references}` exposes the same pure rule and
returns `{references}`. References identify selections, not authorization or
proof that an item is still present in a changing CLI catalog.

Core forwards only a nonempty reconciled `references` array in
`lithe/host/agents/didPrompt`; omission or an empty desktop array preserves
the old wire payload. The array survives queuing, steering, rejected-input
recovery and user rows in the conversation projection. Its serialized bytes
count toward the existing input budgets. SDK reference handlers receive
both attachments and references and default to the existing prompt/steer
handlers, so existing backends continue receiving the text unchanged.

| Desktop refusal | Trigger; no input is dispatched or queued |
| --- | --- |
| `agents.invalidPayload` | Wrong types, unknown fields, missing required values or unknown kind. |
| `agents.tooManyReferences` | More than 64 references (checked before reconciliation). |
| `agents.invalidReferences` | An empty/oversized ID or an invalid/oversized name. |
| `agents.invalidComposerText` | A composer command receives more than 1 MiB of text. |
| `agents.invalidComposerCursor` | Cursor is outside text or splits a UTF-8 character. |
| `agents.invalidComposerLimit` | Limit is outside 1–50. |

These desktop refusals use Core `invalid_request`, not new JSON-RPC business
numbers. `agents.unknownSession` and `agents.unknownAgent` retain their existing
meaning. Invalid requests can be retried after correction; existing prompt
transport/recovery behavior is unchanged. Composer reads and reconciliation
have no write side effects. Existing request-boundary failure traces, report
rejections and library-read diagnostics retain API, validated plugin/agent
identity, stable code and operation association; successful per-keystroke
reads are not logged. Draft/prompt text and reference or item IDs/names never
enter diagnostics, including on malformed enum values.

Schema: [`agent-composer.schema.json`](agent-composer.schema.json) (byte limits,
Unicode whitespace/control rules, cursor boundaries and per-kind uniqueness
are also enforced by Core). Shared rule fixture:
[`composer-v1.json`](https://github.com/1lck/Lithe-IDEA/blob/main/module/agent-manager/testdata/composer.json).
The four SDKs share the composer section of
[`native-session.json`](fixtures/agents/native-session.json).

### Session records

An agent's CLI keeps its sessions in its own files. `sessionSources` lets
Lithe list, search and sum them without the CLI running:

| Field | Meaning |
| --- | --- |
| `id` | Source ID, as an agent ID; unique in the agent. |
| `parserVersion` | Optional integer from 1 to 4294967295. Increment it when the shape or meaning of scan results changes. Keep it for performance-only changes. Omission uses legacy revision 0. |
| `roots` | 1–4 candidates. Each starts with `${userHome}` or `${env:NAME}` (`NAME` is 1–64 uppercase ASCII letters, digits and `_`, not starting with a digit) and continues with relative segments without `.`, `..`, `$`, `\` or NUL. The first candidate whose variable resolves to a nonempty value is the root. |
| `include` | 1–16 root-relative glob patterns without `..`. Only matching regular files are read; symbolic links are not followed. |
| `format` | `jsonLines`: one JSON value per line, after conversion if present. |
| `convert` | Optional [plugin function](#plugin-functions) ID (dot-separated lowerCamelCase segments). Converts raw inputs to a full snapshot before `scan`. |
| `paged` | Optional boolean, permitted only with `convert` (even `false` requires it). Omitted or `false` keeps the single-call protocol. `true` enables [paged conversion](#paged-conversion). |
| `scan` | Backend function that turns new lines of one file into records. |
| `read` | Backend function that turns recorded ranges into titles or messages. |

- Nothing is read before the user consents. The host grants
  `agents.sessions.read` only after the user enables the plugin's records,
  and syncs only the agents the user enabled. Without `convert`, Core reads
  JSON Lines directly and passes the lines to the backend as before.
- Without `convert`, a pattern that selects `a.jsonl` also selects its archives
  `a.jsonl.zst` (Zstandard) and `a.jsonl.gz` (gzip). When several exist, Core
  reads one: the plain file, else the Zstandard file. `path` is the archive's,
  and offsets and ranges count decoded bytes. An archive is read from the start
  whenever it changes. A Core that predates gzip support ignores `.jsonl.gz`.
- With `convert`, `roots` and `include` select the **raw inputs**, not the
  output files. On every authorized `agentSessions.sync`, even with unchanged
  modification times, Core calls the function once per source by default with
  `{agentID: string, sourceID: string, paths: string[]}`. These are absolute
  paths of all matching regular files, not directories or symbolic links.
  No matches means an empty snapshot without a call. Open databases read-only;
  never change, move or delete the inputs, including during cleanup or trash
  preflight. Do not log paths, database contents or converted text.
- By default return `{files: [{name: string, content: string}]}` as a complete, bounded
  replacement, not a delta. Give each file a unique, stable, safe single
  filename ending in `.jsonl` (no directory components, `/`, `\` or traversal).
  `content` is UTF-8 JSON Lines text ending in LF, not a path or base64.
  `{files: []}` clears the snapshot. Respect Core's file-count and byte limits;
  report conversion failures through the normal function error channel rather
  than returning a partial or falsely empty snapshot. Use SDK cancellation
  and diagnostics; suppress routine sync success logging.
- Core manages a separate snapshot cache for each plugin, agent and source.
  Unlike the record index it can contain message text. `scan` and `read` use
  those cached files and byte ranges, never the raw databases. Missing outputs
  are not carried forward. Only cached copies may be discarded.
  See the [manifest](fixtures/agents/converted-sessions.plugin.json) and
  [function examples](fixtures/agents/record-convert.json). This is an
  extension within `agents` 0 and `backend` 0. Older Core versions reject
  `convert` (`plugin.manifest.invalid`); ship a supporting host first.
- The host opens the cache with `agentSessions.configure {cacheDirectory,
  userHome, environment?, pricesFile?, dataDirectory?}`. `cacheDirectory` is
  a writable platform cache directory, never in the package or the
  installation. `dataDirectory` is a directory of the platform's application
  data, never the cache directory, for what the user sets and the rate-limit
  history of the [usage features](#usage-features); without it Core keeps
  neither, and one it cannot create refuses with `agentUsage.saveFailed`.
  The answer reports `pricedModels` or `pricesError`.
- Core caches the parser revision with each file. When the selected source's revision changes
  (including a downgrade), the next sync reads that file from the start. After interruption
  it resumes at the last committed chunk. Other sources keep their cached records.
  A host that predates parser revisions re-scans a versioned file with its legacy parser.
  A subsequent version-aware host recognizes that legacy write and refreshes the file.
  Older hosts reject manifests containing `parserVersion`. Release a supporting host first.
- `agentSessions.sync {pluginID, agentID}` runs any conversion first, then reads JSON Lines files whose contents or parser revision
  changed since the last sync and answers the counts, `truncatedSources` and
  `unreadableEntries`. Lines reach `scan` in chunks of at most 4 MiB; a line
  longer than 16 MiB is skipped. `agentSessions.forget {pluginID, agentID}`
  drops the agent's records and its archive marks and answers `{files}`.
- `agentSessions.archive {agent, sessionID, archived}` marks one recorded
  session archived (`true`) or clears the mark (`false`) and answers `{}`;
  setting a mark that is already set changes nothing. The mark is Lithe's own: Core keeps it in
  `archived-sessions.json` in the `dataDirectory` (owner-only; a file it
  cannot read is kept as `archived-sessions.unreadable.json`) and never
  changes the agent's session files. Only a request the user started is
  accepted (`agentSessions.userActionRequired`); it refuses without a
  `dataDirectory` (`agentSessions.noDataDirectory`), for an `agent` that is
  not `<pluginID>/<agentID>` (`agentSessions.unknownAgent`; the agent need not
  be installed, so a removed agent's session can still be restored), for a session ID that is empty,
  longer than 256 bytes or holds control characters
  (`agentSessions.invalidSession`), beyond 50,000 marks
  (`agentSessions.tooManyArchived`) and when the serialized file exceeds 16 MiB or cannot be written
  (`agentSessions.archiveSaveFailed`). A mark stays when the session's file
  goes away and applies again if the session comes back.
- `agentSessions.files {agent, sessionID}` requires a user action
  (`agentSessions.userActionRequired`). It returns `{trashable, files: [{path,
  otherSessions, size, modifiedMs, generation}]}` in path order, at most 256.
  Size is in bytes, modification time in Unix milliseconds. The count excludes
  direct children. Any sharing (including children or another agent), links,
  incomplete scans, truncation or changes prevent approval. The host checks
  the complete list and file identities before and after confirmation and
  requires `trashable: true` both times. Core never moves the files. It refuses like `agentSessions.subagents`
  (`agentSessions.unknownAgent`, `agentSessions.unknownSession`).
- `agentSessions.list {agents?, cwd?, cwdUnder?, sessionID?, activeSinceMs?,
  order?, offset, limit, titles, counts?, archived?}` (at most 500; `archived`
  is `include` (the default), `hide` or `only`, and filters the page and its
  counts alike; an archived session carries `archived: true`), `agentSessions.search {text, agents?,
  sessionID?, archived?, limit?}` (same archive filter before the hit limit, at most 200), `agentSessions.read {agent, path,
  range}` and `agentSessions.stats {agents?, sessionID?, sinceMs?, untilMs?,
  groupBy, splitBy?, utcOffsetSeconds, hourAnchorMs?, models?, providers?,
  accounts?, purposes?, cwds?, failed?, cancelled?, search?, detail?,
  sessions?, messages?}` serve the host's own views; `agent` is
  `<pluginID>/<agentID>`, and `stats` groups by `hour`, `day`, `agent`, `model`,
  `provider`, `modelProvider`, `account`, `purpose`, `session`, `cwd` or `all` (every call as one
  group, for totals that cannot be summed from other groups). Hour keys and
  alignment follow the `agents/usage` rules above. The new group names are
  the host's only: `agents/usage` still accepts the names listed above.
  - `splitBy` (`agent`, `model`, `provider`, `modelProvider`, `account` or
    `purpose`) splits every
    group once more, so `groupBy: "day"` with `splitBy: "model"` answers one
    summary per day and model; a summary then carries the second key in
    `split`, shaped like `key`. Without `splitBy` the summaries are as before.
    Another name refuses with `agentSessions.invalidSplit`.
  - `models` and `providers` keep only calls whose model that answered (or
    asked for) or provider is listed; the empty string stands for calls that
    name none. `failed` keeps only failed (`true`) or successful (`false`)
    calls. `accounts` and `purposes` keep only calls with a listed `account`
    or `purpose`, the empty string standing for calls without one;
    `cancelled` keeps only cancelled (`true`) or only other (`false`) calls.
    `cwds` keeps only calls whose session's working directory is listed,
    compared whole and byte for byte, so `/work/atlas` keeps neither
    `/work/atlas-2` nor `/work/atlas/sub`; the empty string stands for
    sessions that record no directory. A directory is matched as the `cwd`
    key of a `cwd` group gives it.
    `search` keeps calls whose model, requested model, provider, account,
    purpose, agent, session ID or directory contains every
    whitespace-separated word, ignoring case. All filters must hold, and they
    apply to the summaries, to `speeds` and to `sessions`. At most 64 each of
    models, providers, accounts, purposes and directories, each name and the
    search text at most 256 bytes and each directory at most 4096; more
    refuses with `agentSessions.invalidFilter`.
  - A `provider` key is `{kind: "provider", provider?}` and a `modelProvider`
    key `{kind: "modelProvider", model?, provider?}`, an `account` key
    `{kind: "account", account?}` and a `purpose` key `{kind: "purpose",
    purpose?}`, each field absent for calls that do not name it; the `all`
    key is `{kind: "all"}`. A `cwd` key also gives the folder `category` of
    the session list's groups (below) when the directory is not a project
    folder, so a host groups projects the same way in both views.
  - `sessions: {top?}` adds `sessions`, figures per session over the calls
    the filters keep: `count`, the sessions with at least one such call, and
    for each of `calls`, `tokens` (input, output, cache reads and writes),
    `uncachedTokens` (input and output), `costUSD` and `durationMs` the
    quantiles `{sessions, mean, p50, p90, p99, max}` over the sessions that
    have the figure. A quantile is the nearest rank: the value at rank
    `ceil(p × n / 100)` of the `n` values sorted ascending, so each is a value
    a real session has. A session's figures add up only its calls in the
    range, so a session that began before `sinceMs` counts from its first
    call inside it. `costUSD` covers the sessions with at least one priced
    call, their unpriced calls adding nothing; `durationMs` runs from the
    first call's start to the last call's end (its start plus `durationMs`,
    or its start). `costliest` lists at most `top` (at most 50, default 0)
    sessions by cost, most expensive first, ties by agent and session ID,
    each `{agent, pluginID, agentID, sessionID, cwd?, calls, tokens, cost,
    firstStartedAtMs, lastEndedAtMs}`. A quantile without a session is
    absent.
  - `messages: true` adds `messages`, `[{key, messages}]` per occupied hour
    or day, oldest first, keyed like the summaries of that grouping and, with
    `overview`, by its calendar. A message is a searchable span `scan`
    reported with an `atMs`, in the file the session list gives the session
    from, so a copied file or a subagent's file is not counted twice. The
    agent, session and time filters apply; the call filters do not, since a
    message is not a call. Another grouping refuses with
    `agentSessions.invalidMessagesGroup`.
  - With a currency the user chose, the answer also gives `currency: {code,
    perUSD, atMs}`; every cost stays in US dollars, and the host converts
    what it shows. See [Usage features](#usage-features).
  - `detail: true` adds to each summary `speed {calls, medianTokensPerSecond,
    lowerBound}`, the median output speed over the group's calls with a
    speed and at least 100 output tokens (the rule of `speeds`), and
    `firstToken {calls, averageMs}`, the mean wait for the first token over
    its successful calls that report one. Each is absent when no call of the
    group qualifies. Without `detail` neither is present.
  - The desktop may request an overview in one read. With `groupBy: "day"`
    or `"hour"`, `splitBy` and `detail: true`, pass
    `overview: {todayMs, initialOffset, offsets?: [{atMs, seconds}],
    speeds?}`.
    `todayMs` is today's local midnight in Unix milliseconds. Offsets are
    seconds east of UTC (strictly between −86400 and 86400). Changes have
    strictly increasing UTC instants, at most 4096. Supply the offset in effect
    before the first change and every change covering the requested days.
    The answer has `summaries` (the overall group), `groups` (by `splitBy`),
    `series` (time buckets split by that same dimension), and `rateLimits`.
    All three arrays respect the same readable agents, filters and database
    snapshot. Empty arrays denote no matches. Hour alignment and exact
    median rules are unchanged. The separate speed ranking is left out unless
    `overview.speeds` is `true`; then the answer also has `speeds`, the models
    ranked over the same calls by the rule of `speeds` without an overview,
    so a host needs no second read for it. A directory filter or `search`
    reads the calls of every day, since saved days keep no directory or text.
    Day buckets follow the overview calendar, including offset transitions.
    For hour buckets, `utcOffsetSeconds` supplies the alignment unless an explicit
    `hourAnchorMs` is given. Equivalent cost totals may differ in their last
    floating-point digits when daily subtotals are added together.
    A missing or unknown split refuses with `agentSessions.invalidSplit`.
    An otherwise valid grouping other than day or hour refuses with
    `agentSessions.invalidOverviewGroup`, and missing or false detail with
    `agentSessions.invalidOverviewDetail`. Invalid calendar offsets, ordering or
    too many changes refuse with `agentSessions.invalidCalendar`.
    This host command is separate from the plugin SDK method `agents/usage`.
  - All of this was added within `agents` 0.
- `agentSessions.calls {agents?, sessionID?, sinceMs?, untilMs?, model?,
  models?, providers?, accounts?, purposes?, cwds?, failed?, cancelled?,
  search?, offset?, limit, previews?}` serves
  the host's request table: the calls the
  filter keeps, most recent first, `limit` 1–500 at an `offset` of at most
  50000, with `total`, how many the filter keeps. `model` matches the model
  that answered, or the one asked for when the answer did not name it;
  `models`, `providers`, `accounts`, `purposes`, `cwds`, `cancelled` and
  `search` follow the rules of `agentSessions.stats` above (and refuse alike), and
  every filter given must hold;
  `failed` keeps only failed (`true`) or only successful (`false`) calls. Each
  row gives `agent`, `pluginID`, `agentID`, `path`, `cwd?` and `call`, the
  call as `scan` reported it, plus what Core derives: `cost {usd,
  approximate}` at API prices when the model is priced, `cacheHitRate` when
  the call reports a cache count, and `speed {kind: measured|atLeast,
  tokensPerSecond}` when its timing allows. `path` and `call.range` are what
  `agentSessions.read` takes to show the call's messages, and `generation`
  and `size` (the bytes of `path` the cache has read) with `call.range.start`
  as the cursor are what `agentSessions.page` takes to open the file round
  the call. `context {tokens, window?, share?}`, present when the call
  reports its input, tells how full the call's context was: `tokens` is the
  prompt (input, cache reads and cache writes); `window`, the model's
  `contextWindow` from the last [listed models](#listed-models) Core read
  from the agent's plugin in this run, and `share`, `tokens / window`, are
  absent when Core has no window for the model. A host draws a session's
  context curve from its rows in call order. A price the user set for the
  model applies before the table's. Another page or
  limit refuses with `agentSessions.invalidPage`. It was added within
  `agents` 0.
  - Each row also gives `readBytes` and `generation`, those of `path` (which
    may be a subagent file of the session), as a search hit does. With them
    the host shows the call in its session through `agentSessions.page
    {agent, path, size: readBytes, generation, cursor, direction}`:
    `cursor: call.range.end` with `before` answers the page that ends with
    the call's own lines, and `cursor: call.promptRange.start` with `after`
    the page that starts with the prompt of its turn. Both are whole-line
    boundaries when the backend reports whole lines, as it should; otherwise
    the page refuses with `agentSessions.invalidPage`. Rows of
    `agentSessions.subagents` carry the same two fields.
  - With `previews: true` a row whose call carries `promptRange` also gives
    `promptPreview`: the `user` messages `read` makes of that range in
    `messages` mode, joined on one line (whitespace runs become one space,
    control characters are dropped) and cut after 120 characters with `…`.
    The calls of one turn share a prompt, which is read once. Core reads at
    most 256 KiB of one prompt and 4 MiB for one page, newest row first, in
    batches like those of [search snippets](#search-snippets). A row past
    either bound, one whose file changed, one whose range holds no `user`
    text and one the backend cannot read give no `promptPreview`, and the
    command does not fail; a failed read is logged as
    `agent.records.excerpts_failed` with the plugin, agent, purpose
    (`previews`) and stable reason, never the path or text. Core keeps no
    copy of the preview. Without `previews` Core reads nothing and answers
    as before.
  - `readBytes`, `generation`, `previews` and `promptPreview` were added
    within `agents` 0.
- A listed session gives `readBytes`, how many bytes of `path` the cache has
  read; a read range ends at most there and spans at most 16 MiB. `read`
  answers `{changed, messages, end}`. `end` is where the next page starts: the
  range end when the range ends a line, otherwise the start of the line the
  range cuts, whose bytes the backend never sees. A range inside one line
  answers `end` equal to its start and no messages; ask again with a larger
  range. `changed` is true, with no messages and no `end`, when the file
  changed since the cache read it; sync and list again. A backend's whole
  `messages` answer must fit the 1 MiB function result bound, so a host pages
  a long record with ranges well below it.
- A listed session also gives `generation`, an opaque integer naming the
  cache's reading of `path`. It stays the same while the file only grows and
  changes when the file was replaced or truncated and read again from the
  start; byte offsets taken under another generation do not apply. A search
  hit gives the `generation` and `readBytes` of its own file, which may be a
  subagent file. Both were added within `agents` 0.
- `sessionID`, `readBytes` and `end` were added within `agents` 0. The
  backend skips a line of a range that is not a whole JSON value.
- `cwdUnder` keeps the sessions whose `cwd` is one of at most 64 directories
  or lies below one; each is 1–4096 bytes without control characters, and a
  trailing `/` or `\` changes nothing. A session without `cwd` is under none.
  `order` is `updated` (the default: most recently active first) or
  `started` (most recently started first). With `counts: true` the answer
  also gives `total`, how many sessions the filter keeps regardless of
  `offset` and `limit`, and `groups`: `{cwd?, count, updatedAtMs?}` per
  directory, most recently active first, at most 500, with
  `groupsTruncated` true when more exist.
- A listed session also gives `messageCount`, how many searchable spans the
  backend reported for the session in its own file (a subagent's file counts
  toward neither); `lastMessageRange`, the range of the last of them, which
  `agentSessions.read` turns into that message; `subagentCount`, how many
  distinct `threadID`s its calls carry; and `model`, the `model` or else
  `requestedModel` of its latest main-thread call, or of its latest call
  when every call carries a `threadID`. Core keeps no conversation text for
  them: the message is read from the file on request.
- `cwdUnder`, `order`, `counts` and the four session fields above were added
  within `agents` 0. A Core that predates them refuses the three fields as
  unknown and answers none of the four session fields; a host shows the list
  without them.
- A listed session also gives `resumable`: whether its agent declares
  `terminal.resumeArguments` and its `sessionID` can go on a command line
  (see [Continuing a recorded session](#continuing-a-recorded-session)). It
  says nothing of grants, which `agentSessions.resume` checks.
- A group of `counts` also gives `category` when its `cwd` is not a project
  folder, absent otherwise. The first rule that holds wins:
  - `root`: the root of a disk or share, such as `/`, `C:\` or
    `\\server\share`;
  - `temporary`: `/tmp`, `/var/tmp`, `/var/folders`, `/private/tmp`,
    `/private/var/tmp`, `/private/var/folders` or `/dev/shm`; a drive's
    `\Windows\Temp`, `\Temp` or `\Tmp`; or `AppData\Local\Temp` of a user
    folder; each with everything below it;
  - `hidden`: the first folder below the `userHome` the host configured, or
    below a folder shaped like a home (`/Users/<name>`, `/home/<name>`,
    `/root`, `<drive>:\Users\<name>`), starts with `.`, as in
    `~/.codex/worktrees/…`.

  A path with a drive letter, a `\\` prefix or a backslash follows Windows
  rules and compares case-insensitively; any other absolute path follows
  POSIX rules, whatever platform Core runs on, since session files can hold
  paths of another system. `\\?\` prefixes are ignored. Core looks at no
  file system for it. Shared cases:
  [`folder-categories-v1.json`](https://github.com/1lck/Lithe-IDEA/blob/main/module/agent-manager/internal/sessions/testdata/folder-categories.json).
- `agentSessions.search` with `snippets: true` gives each hit `snippet` and
  `snippetMatches`; see [Search snippets](#search-snippets).
- `resumable`, `category` and `snippets` were added within `agents` 0. A Core
  that predates them answers neither field and refuses `snippets` as an
  unknown field.

`scan` receives `{agentID, sourceID, path, lines: [{offset, length, text}],
state?, threads?, promptRanges?}` and has 30 seconds. It answers:

- `sessions`: `{sessionID, parentSessionID?, cwd?, startedAtMs?,
  updatedAtMs?, agentVersion?, titleRange?}`;
- `calls`: one per model call, `{key, sessionID, threadID?, startedAtMs,
  requestedModel?, model?, contextWindow?, effort?, provider?, tokens:
  {input?, output?, cacheRead?, cacheWrite5m?, cacheWrite1h?, reasoning?},
  firstTokenMs?, durationMs?, compaction, requestID?, errorCategory?,
  account?, purpose?, cancelled?, toolUses?, range: {start, end}, promptRange?}`, `key`
  unique in the file. `account` (the login or organization that made the
  call) and `purpose` (what it was for, such as the main conversation, a
  subagent or a title) are labels as the agent names them, 1–256 visible
  ASCII bytes without spaces, which Core groups and filters by and never
  interprets.
  `cancelled: true` marks a call stopped before it finished; it carries no
  `errorCategory`. `toolUses`, at most 1000000, counts the tool calls the
  response asked for. A later scan of
  the file may report a call again under its key, with a range in its own
  chunk, and the later report replaces the earlier one: a backend that
  learns a call's timing only when the turn ends reports the call again
  then. `promptRange`, only when the request has `promptRanges: true`, holds
  the prompt the user sent to start the call's turn: what the user typed,
  never a tool result or context the agent added. Every call of a turn may
  carry the same range. It lies in the same file, possibly in an earlier
  chunk (a backend keeps the last prompt's range in `state`, which is not
  conversation text), and holds `start < end <= range.end`; another range
  makes the chunk's answer invalid. Core keeps the range, never the text,
  and reads it back through `read` for the previews of
  `agentSessions.calls`. A backend returns `promptRange` only when asked,
  and leaves it out when it cannot tell which prompt started the turn.
  Example:
  [`fixtures/agents/record-scan.json`](fixtures/agents/record-scan.json);
- `spans`: `{sessionID, atMs?, range, text}`, the searchable text, of which
  Core indexes at most 256 KiB per span;
- `state`: at most 64 KiB the next scan of the file receives, never
  conversation text;
- `rateLimits`: `{atMs, windows, plan?}`, the latest quota the file shows;
- `threads`, only when the request has `threads: true`: `{sessionID,
  threadID, parentThreadID?, kind?, startedAtMs?, updatedAtMs?,
  titleRange?}`, a thread of the session other than its main one, such as a
  subagent the agent started, with the `threadID` its calls carry.
  `parentThreadID` is the thread that started it, absent when the main
  thread did, and never the thread itself; `kind` is a label of at most 256
  visible ASCII bytes, such as the CLI's subagent type, never conversation
  text; `titleRange` holds what the thread was asked to do, which Core reads
  back through `read` in `titles` mode. A file may describe a thread again:
  the latest value of each field wins in that file, and across files the
  first by path, the earliest start and the latest change.
  [`agentSessions.subagents`](#subagents) shows them. A backend returns
  `threads` only when Core asks for them. A backend that
  ignores the flag keeps working, and its subagents are the threads its
  calls name.

`read` receives `{agentID, sourceID, mode, messageIDs?, toolCalls?, toolCommands?, items: [{path, lines}]}` and has
15 seconds. It answers exactly `{items}`, one per request item: in `titles`
mode `{title}` (cut to 512 bytes), in `messages` mode `{messages}`, at most
2048 `{role, text, id?, atMs?, toolName?}` with `role` one of `user`,
`assistant`, `thought` and `tool`, `text` at most 1 MiB and `toolName` 1–256
bytes. Optional `id` is 1–256 visible ASCII bytes, opaque to the host, stable
within the source session, and equal for mirrored representations of the same
message. Return it only when `messageIDs` is `true`; when absent or `false`,
omit every `id`.
Omit it when the format has no reliable identity. Hosts may use it to
remove mirrors across adjacent record pages; it does not identify a live turn.
This optional field remains within `agents` 0. Core's `agentSessions.page`
requests IDs; title reads and the original `agentSessions.read` do not.

`agentSessions.page` also sends `toolCalls: true`. Only then may a `tool`
message carry the live [`toolCall`](#native-sessions) details: `toolCallID`
(required with any other detail), `status` (`pending`, `inProgress`,
`completed`, `failed`), `toolKind` (`read`, `edit`, `delete`, `move`,
`search`, `execute`, `think`, `fetch`, `other`), `title` and `locations`
(at most 64 `{path, line?}`), labels and paths 1 byte to 1 KiB. With
`toolCommands: true`, which `agentSessions.page` sends with `toolCalls`, a
call may also carry the live `command` (1 byte to 1 MiB); without it a
`command` is `agentSessions.invalidRead`. A call and
its result are separate messages with the same `toolCallID`, in file order;
`text` holds the result's output. A host folds them into one tool call the
way it folds live `toolCall` updates, and starts a turn at each `user`
message, so a recorded turn shows like a live one. Details on another role,
or without `toolCallID`, are `agentSessions.invalidRead`. A backend
translates its records with the same mapping its live session uses. This
remains within `agents` 0; a backend that ignores `toolCalls` keeps working.
Existing backends may ignore `messageIDs` and keep returning no IDs. This is
a normal plugin function in all four official SDKs; no new handler or SDK
version is required. Fixture: `fixtures/agents/record-read.json`.

A summary is `{key, calls, failedCalls, compactionCalls, cancelledCalls,
toolUses, tokens: {input, output, cacheRead, cacheWrite5m, cacheWrite1h,
reasoning}, cacheHitRate?, cost?, firstStartedAtMs, lastStartedAtMs}`;
`toolUses` adds up the calls that report it. `key` is `{kind: "day", date}`,
`{kind: "agent", agent}`, `{kind: "model", model?}`, `{kind: "session",
agent, sessionID}` or `{kind: "cwd", cwd?}`. `cost` is `{usd, basis:
"apiPriceEquivalent", pricedCalls, unpricedCalls, approximateCalls}`: what
the tokens would cost at the API prices of `pricesFile`, or at a price the
user set for the agent's model, not what the user paid. `stats` and `usage` also answer `speeds`, the models ranked fastest
first by the median output speed of their calls, each `{model, calls,
medianTokensPerSecond, lowerBound}`. A call's speed is its output tokens per
second after the first token; a call without a first-token time counts only
with at least 1000 output tokens over at least a second, as a lower bound, and
then `lowerBound` is true. Calls with fewer than 100 output tokens, failed
and cancelled calls and speeds above 10000 tokens per second are left out,
and cancelled calls stay out of the first-token average. Rate limits are
`{atMs, windows, plan?, pluginID, agentID}`; Core keeps the latest per agent
in `rate-limits.json` in the cache directory. A window with alert
thresholds the user set also gives `alert: {thresholds, reached?}`,
`reached` being the highest threshold its `usedPercent` reaches.

#### Paged conversion

With [`paged: true`](fixtures/agents/paged-sessions.plugin.json), use the same
`convert` function for every [page](fixtures/agents/record-convert.json).
Keep one consistent snapshot across calls, even if the raw inputs change.
Every request has the same `agentID`, `sourceID` and `paths`, plus exactly one field:

- First call: `known: { [name: string]: string }`. Each value is the 64-digit
  lowercase hex SHA-256 of the original UTF-8 bytes of the complete `content`
  (including LF, without JSON string encoding or normalization) last committed
  for that plugin, agent and source. Core may send a subset or `{}`.
- Subsequent calls: `cursor: string` copied verbatim from the previous
  `nextCursor`. Never repeat `known`. Cursors are opaque, 1–128 ASCII characters.

Return `{files: [...], nextCursor?: string}`. Omit `nextCursor` only on the
final page. Each entry uses the same safe `.jsonl` naming rules as above and
has exactly one of these forms:

- `{name, content, more?: true}`: each fragment is LF-terminated UTF-8 JSON
  Lines. `more: true` requires the next entry, even across pages, to continue
  the same name. Concatenate without separators. Omit `more` on the last or
  only fragment. Never interleave files or reopen a completed name.
- `{name, unchanged: true}`: reuse a complete file only if the first request
  listed its name in `known` and the current content matches that digest.
  Otherwise send content. Never combine reuse with fragments.

At most 256 pages, each at most 1 MiB of serialized UTF-8 JSON result.
Count assembled and reused files alike: at most 4096 files, 8 MiB of UTF-8
content per file and 16 MiB total. Together the pages enumerate **all** current
files, not changes. Only after the final page and the entire snapshot validate
does Core atomically replace the previous snapshot, deleting omitted files.
Any failure, cancellation, inconsistent snapshot, unfinished file or limit
violation discards the staged pages and preserves the previous commit. Report
errors through the existing function channel; never log cursors or digests.
Older hosts reject `paged` (`plugin.manifest.invalid`); ship host support first.

#### Search snippets

`agentSessions.search {…, snippets: true}` reads each hit's range through
`read` in `messages` mode and gives the hit:

- `snippet`: a piece of the first message in which a word of `text` occurs,
  or, when none does, of the first message with text. Whitespace runs
  become one space and control characters are dropped. It runs from 36
  characters before the first match to 120 characters after its end, or
  over the first 120 characters without a match, with `…` at an end where
  the message goes on.
- `snippetMatches`: `[start, end]` pairs, UTF-8 byte offsets into `snippet`
  (start inclusive, end exclusive), in order, where the words of `text`
  occur. Overlapping and touching ranges are merged; a match cut by an end
  of the snippet is marked up to the cut.

A word occurs where the index finds it: a word of letters and digits where
it starts a word of the message, ignoring case (`conn` marks `Conn` in
`Connection`); two adjacent Chinese, Japanese or Korean characters where they
stand together; one such character wherever it stands. The search keeps its
rule that a hit holds every word; a snippet marks whichever occur in the
messages, which are what `read` makes of the range rather than the text
`scan` indexed. Core reads at most 256 KiB of a hit and 4 MiB for one search,
in hit order. A hit beyond either bound, one whose file changed, and one the
backend cannot read give neither field, and the search does not fail.
Without `snippets` Core reads nothing and answers as before.

#### Continuing a recorded session

`agentSessions.resume {agent, sessionID, toolPath, shell?}` answers how the
user continues a recorded session in the agent's own terminal interface:

```json
{
  "pluginID": "org.example.agents",
  "agentID": "example",
  "sessionID": "0a1b-2c3d",
  "executable": "/usr/local/bin/example-agent",
  "arguments": ["--resume", "0a1b-2c3d"],
  "cwd": "/Users/me/my project",
  "shell": "posix",
  "commandLine": "cd '/Users/me/my project' && /usr/local/bin/example-agent --resume 0a1b-2c3d"
}
```

- `arguments` are the agent's `terminal.resumeArguments` with every
  `${sessionID}` replaced. Core replaces it only in a session ID of 1–256
  ASCII letters, digits, `.`, `_`, `:` and `-` that does not start with `-`,
  so an ID from a session file can neither become an option of the CLI nor
  reach a shell as syntax.
- `executable` is `toolPath`, the agent's tool as the host resolved it, as
  for `agents.start`; `cwd` is the session's recorded directory, absent when
  the record has none.
- `commandLine` is the text to copy, quoted for `shell`: `posix` gives
  `cd <cwd> && <tool> <arguments>` for `sh`, `bash` and `zsh`; `powershell`
  gives `Set-Location -LiteralPath <cwd>; & <tool> <arguments>`. Without
  `shell` it is the host platform's: `powershell` on Windows, `posix`
  elsewhere. A word is single-quoted unless the shell would take it as it is;
  `commandLine` is absent when a part holds a control character, or a `"`
  for PowerShell, which Windows PowerShell 5.1 drops from arguments.
- Core starts nothing. The host runs `executable` with `arguments` in `cwd`
  through the terminal form it already has, as it runs `terminalArguments`,
  passing the arguments without a shell. Continuing runs the agent, so the
  command needs `agents.run` as well as `agents.sessions.read`.
- Refusals: `agentSessions.unknownAgent`, `agentSessions.readNotGranted`,
  `agentSessions.noSources`, `agentSessions.runNotGranted`,
  `agentSessions.toolNotFound` (`toolPath` is not an existing absolute
  file), `agentSessions.unknownSession` (the records hold no such session of
  the agent), `agentSessions.noResume` (the agent declares no
  `resumeArguments`) and `agentSessions.unsafeResume` (the session ID fails
  the rule above).

#### Exporting a recorded session

`agentSessions.export {agent, sessionID, labels, maxBytes?, keep?,
utcOffsetSeconds?}` answers `{changed: false, markdown, messages,
truncated}`: the session's own file as Markdown, for the user to save,
share or hand to another agent.

- `labels` holds every word the export shows. The user reads the file, so
  the host takes the labels from its translations in the interface
  language; Core has no text of its own and writes only Markdown syntax, the
  session's text, times, IDs and paths. All 13 fields are required, each a
  string of 1–256 bytes that is not blank and holds no control character;
  no other field is allowed:

  | Field | Where it appears |
  | --- | --- |
  | `untitled` | The `#` title of a session `list` reads no title for |
  | `agent` | Header line `- <agent>: <name> (<key>)` |
  | `session` | Header line `- <session>: <ID>` |
  | `directory` | Header line `- <directory>: <cwd>`, when the record has one |
  | `started` | Header line `- <started>: <time>`, when known |
  | `lastActive` | Header line `- <lastActive>: <time>`, when known |
  | `timeZone` | Header line `- <timeZone>: UTC±hh:mm` |
  | `user` | Heading `## <user>` of each user message |
  | `assistant` | Heading `## <assistant>` of each reply |
  | `tool` | Start of each tool call's line `- <tool>: …` |
  | `failed` | `(<failed>)` after a tool call that failed |
  | `earlierOmitted` | The italic line before the kept messages when `keep` is `end` and earlier ones are left out |
  | `laterOmitted` | The italic line after the kept messages when `keep` is `start` and later ones are left out |

- A header gives the title (as `list` reads it, else `untitled`), then one
  line each for the agent, the session ID, the directory, the start and last
  activity and the time zone. Then, in file order, each `user` and
  `assistant` message under its heading with its time, and one line per tool
  call: its name, its command or title, its first three locations and
  whether it failed. Thoughts and tool output are left out. A message
  mirrored under the same `id` and the records of one call under the same
  `toolCallID` appear once.
- `maxBytes` bounds the UTF-8 text, 4 KiB to 4 MiB, by default 1 MiB.
  `keep` is `start` (the default) or `end`: whole messages are kept from
  that side, and the `laterOmitted` or `earlierOmitted` line says the others
  are left out. A first message longer than the room is cut. `messages`
  counts the messages kept; `truncated` is true when anything was left
  out.
- Core reads the file from the side it keeps, through `read` with
  `messageIDs` and `toolCalls` as `agentSessions.page` does, and stops once it
  has enough text or has read 64 MiB, so a long session costs what the
  export holds. Subagent files are not included.
- `utcOffsetSeconds`, −14 to +14 hours, sets the times; by default UTC.
- `{changed: true}` alone answers when the file was replaced or truncated
  during the export; list and export again.
- Refusals: those of `agentSessions.read`, `agentSessions.unknownSession` and
  `agentSessions.invalidExport` (`labels` missing, a label missing, unknown
  or invalid, or `maxBytes` or `utcOffsetSeconds` out of range).

To continue a session with another agent, a host exports it, keeping the
end, starts the other agent with `agents.start` in the session's `cwd` and
sends the Markdown in its first `agents.prompt`, as text or as an attached
file. No command takes initial content: `agents.prompt` carries it.

#### Subagents

`agentSessions.subagents {agent, sessionID}` answers `{subagents,
subagentsTruncated}`, the session's threads other than its main one, earliest
first:

```json
{
  "subagents": [
    {
      "threadID": "t1",
      "kind": "reviewer",
      "title": "Check the diff",
      "startedAtMs": 1764720000000,
      "usage": {"calls": 2, "failedCalls": 0, "compactionCalls": 0, "tokens": {"input": 150, "output": 20, "cacheRead": 0, "cacheWrite5m": 0, "cacheWrite1h": 0, "reasoning": 0}, "firstStartedAtMs": 1764720001000, "lastStartedAtMs": 1764720002000},
      "callsTruncated": false,
      "calls": [{"agent": "org.example.agents/example", "pluginID": "org.example.agents", "agentID": "example", "path": "/Users/me/.example/sessions/a.jsonl", "readBytes": 4096, "generation": 7, "call": {"key": "c1", "sessionID": "s1", "threadID": "t1", "startedAtMs": 1764720001000, "model": "example-model", "tokens": {"input": 100, "output": 10}, "compaction": false, "range": {"start": 120, "end": 380}}}]
    }
  ],
  "subagentsTruncated": false
}
```

- A subagent is a thread that `scan` described in `threads` or that a call
  names in `threadID`. Its entry gives the fields `scan` described
  (`threadID`, `parentThreadID?`, `kind?`, `startedAtMs?`, `updatedAtMs?`),
  `title?`, read from its `titleRange` through `read` in `titles` mode, and:
  - `usage`: a [summary](#session-records) without `key` over all its calls,
    absent when it has none;
  - `calls`: its calls oldest first, shaped like `agentSessions.calls` rows,
    at most 2000 across the answer, with `callsTruncated` true when some of
    its calls are not listed.
- Order: by start, or by the first call when `scan` gave no start; then by
  `threadID`. At most 256 subagents; `subagentsTruncated` says more exist.
- A backend that reports no `threads` and no `threadID` gives `subagents:
  []`, not an error. Core joins and sums what the backend reports and knows
  no agent's subagents itself.
- Refusals: those of `agentSessions.read` and `agentSessions.unknownSession`.

`resumeArguments`, `threads` and the three commands above were added within
`agents` 0. A Core that predates them rejects a manifest that declares
`terminal.resumeArguments` with `plugin.manifest.invalid`, so a plugin
declares them only in a version that requires a host with them; it never
asks `scan` for `threads`; and it refuses the commands as unknown. No
operation here writes the agent's session files: Core only reads them.

#### Usage features

The agent's `usage` declaration names what its plugin implements; Core
defines the shapes, checks what the plugin answers and keeps what the user
sets. A command for a feature the declaration leaves out refuses with
`agentUsage.notDeclared` (`not_supported`), which the host shows as "this
plugin does not support this feature". Core makes no network request for
any of them: how a plugin learns rate limits or exchange rates is its own
business.

| Command | Payload | Result |
| --- | --- | --- |
| `agentUsage.read` | `{}` | `{currency?, exchangeRates, gateways, agents}` |
| `agentUsage.setPrice` | `{pluginID, agentID, model, price}` | `{}` |
| `agentUsage.setAlert` | `{pluginID, agentID, window, thresholds}` | `{}` |
| `agentUsage.setCurrency` | `{currency}` | `{}` |
| `agentUsage.setGateway` | `{provider, gateway}` | `{}` |
| `agentUsage.refreshRateLimits` | `{pluginID, agentID}` | `{rateLimits}` |
| `agentUsage.refreshExchangeRates` | `{pluginID, agentID, currencies}` | `{exchangeRates}` |
| `agentUsage.rateLimitHistory` | `{pluginID, agentID, window?, sinceMs?, untilMs?}` | `{windows}` |

- A command that names an agent names an installed one
  (`agentUsage.unknownAgent`) the user enabled to run or to read its
  sessions (`agentUsage.notGranted`). Every command needs the
  `dataDirectory` of `agentSessions.configure`
  (`agentUsage.notConfigured`), except `refreshRateLimits`, whose snapshot
  goes where any other does.
- `setPrice`, `setAlert`, `setCurrency`, `setGateway`, `refreshRateLimits`
  and `refreshExchangeRates` run only for a request whose origin is the user
  (`agentUsage.userActionRequired`).
- **Prices** (`customPrices`). `price` is `{input, output, cacheRead?,
  cacheWrite?, reasoning?}` in US dollars per million tokens, each 0 to
  100000, or `null` to remove the model's price. `model` is the name calls
  are counted under (the model that answered, or the one asked for), 1–256
  bytes; at most 256 models per agent (`agentUsage.invalidPrice`). A price
  applies to the agent's calls of that model whatever provider served them,
  before the table of `pricesFile`, and without a table too; costs,
  summaries, the daily cache and call rows change at once.
- **Alerts** (`rateLimitAlerts`). `thresholds` is up to four percentages
  from 1 to 100 for the window ID the agent reports, duplicates dropped;
  `[]` removes them; at most eight windows per agent
  (`agentUsage.invalidAlert`). The rate limits of `agentSessions.stats` and
  `refreshRateLimits` mark each window with `alert`, and Core logs
  `agent.usage.alert_hit` when a kept snapshot reaches a higher threshold
  than the one before it. The host decides how to tell the user.
- **Rate limits** (`rateLimits`). Core calls the function with `{agentID}`
  and waits 15 seconds. It answers `{windows, plan?}` as the `rateLimits`
  session event does; anything else is `agentUsage.invalidAnswer`. Core
  keeps it, timed now, as the agent's latest snapshot and answers the
  agent's entry as `agentSessions.stats` gives it.
- **Exchange rates** (`exchangeRates`). `currencies` is 1–32 ISO 4217 codes
  other than `USD` (`agentUsage.invalidCurrency`). Core calls the function
  with `{agentID, base: "USD", currencies}` and waits 15 seconds; it answers
  exactly `{rates}`, units of each currency per US dollar (above 0, at most
  10000000) for some of the asked currencies (`agentUsage.invalidAnswer`
  otherwise). Core keeps the last rate of each currency with the time and
  the agent that gave it, and answers every kept rate as `{currency, perUSD,
  atMs, pluginID, agentID}`. `setCurrency {currency}` chooses the currency
  costs are shown in: a code with a kept rate (`agentUsage.noExchangeRate`
  without one), or `null` or `USD` for US dollars.
- **Gateways.** Some agents send every request through a gateway, a
  provider that forwards it to another and names that provider as the
  prefix of the model ID (`upstream/model`). `setGateway {provider,
  gateway}` marks or unmarks a provider, as calls record it, as a gateway:
  1–256 bytes without `/`, at most 64 (`agentUsage.invalidGateway`). It
  needs no `usage` declaration; plugins keep reporting the provider and
  model as the session file records them. Every read of the records then
  counts a call whose provider is a gateway and whose model ID has a
  non-empty prefix before its first `/` under that prefix as its provider
  and the rest as its model; the requested model loses the same prefix.
  The gateway's own name is not kept; a call whose model has no prefix keeps
  it as its provider. Statistics, the overview's cached days, call rows and
  their filters follow at once. `read` gives the marked providers as
  `gateways`, in order.
- **Rate-limit history.** Every snapshot Core keeps, from a session event,
  a session file or `refreshRateLimits`, adds a point `{atMs, usedPercent,
  resetsAtMs?}` per window. Within one cycle points are at least five
  minutes apart: a closer reading replaces the last point's value and keeps
  its time. A new cycle (the reset time moves by more than a minute, or the
  used share drops) always starts a point, and a reading equal to the last
  point adds none. Points older than 35 days and the oldest beyond 4000 per
  window are dropped. `rateLimitHistory` answers `{windows: [{window,
  label?, windowMinutes?, points}]}`, points oldest first from `sinceMs`
  (inclusive) to `untilMs` (exclusive), only `window` when given
  (`agentUsage.invalidRange` when the range ends before it starts).
  `agentSessions.forget` removes the agent's history.
- `read` answers `currency?` (absent for US dollars), `exchangeRates` and
  `agents: [{pluginID, agentID, prices: [{model, input, output, …}],
  alerts: [{window, thresholds}]}]` for the installed agents with any.
- Files: `usage-settings.json` (prices, currency, rates, alerts) and
  `rate-limit-history.json` in `dataDirectory`, owner-only, written whole
  through a temporary file. A settings file Core cannot read is moved to
  `usage-settings.unreadable.json` rather than overwritten. Prices and
  alerts stay when an agent's records are forgotten.
- Refusals of calling the plugin: `agentUsage.backendUnavailable` (its
  backend is not running) and `agentUsage.pluginFailed` (the function
  failed or timed out); a settings file that cannot be written is
  `agentUsage.saveFailed`, and nothing changes.

`agentSessions.*` refusals: `agentSessions.notConfigured`,
`agentSessions.invalidDirectory`, `agentSessions.invalidEnvironment`,
`agentSessions.unknownAgent` (always `entry_not_found`, for an `agent` key
that is malformed as for one no installed plugin declares),
`agentSessions.outsideSources` (a read path not
under the agent's direct sources or isolated converted snapshots), `agentSessions.discoveryFailed`,
`agentSessions.backendUnavailable`, `agentSessions.scanFailed`,
`agentSessions.invalidScan`, `agentSessions.readFailed`,
`agentSessions.invalidRead`, `agentSessions.invalidGroup`, `agentSessions.invalidSplit`,
`agentSessions.invalidOverviewGroup`, `agentSessions.invalidOverviewDetail`,
`agentSessions.invalidCalendar`, `agentSessions.invalidMessagesGroup`,
`agentSessions.unknownSession`,
`agentSessions.runNotGranted`, `agentSessions.toolNotFound`,
`agentSessions.noResume`, `agentSessions.unsafeResume` and
`agentSessions.invalidExport`.

### Agent configuration

An agent's CLI keeps the user's instructions, skills, MCP servers, hooks,
environment variables, subagents, slash commands and rules in its own
files. `configuration` says where, so the host's agent library
can show what each agent has and, when the user asks, turn an item of the
library on or off for it. The library is Lithe's own data; the host draws
every view of it. The host shows an agent by its `displayName` and `icon`
and keeps no name or icon of its own for any agent.

```json
"configuration": {
  "instructions": {"roots": ["${env:SAMPLE_HOME}/INSTRUCTIONS.md", "${userHome}/.sample/INSTRUCTIONS.md"]},
  "skills": {"roots": ["${userHome}/.sample/skills"]},
  "files": [{"id": "main", "roots": ["${userHome}/.sample/config.json"]}],
  "read": "configuration.read",
  "edit": "configuration.edit",
  "mcpServers": {"transports": ["stdio", "http"], "fields": ["environment", "headers", "enabled", "disabledTools"]},
  "hooks": {"events": {"turn-end": {"event": "TurnEnded"}, "before-tool": {"event": "ToolStarting", "matchers": {"shell": "shell_exec"}}}},
  "subagents": {"roots": ["${userHome}/.sample/agents"], "extension": "md", "fields": ["model", "tools"]},
  "commands": {"roots": ["${userHome}/.sample/commands"], "extension": "md", "fields": ["argumentHint"]},
  "rules": {"roots": ["${userHome}/.sample/rules"], "extension": "md", "fields": ["paths"]},
  "providers": {
    "read": "providers.read",
    "edit": "providers.edit",
    "operations": ["addProvider", "updateProvider", "removeProvider", "setModel", "setProvider"]
  }
}
```

| Field | Meaning |
| --- | --- |
| `instructions` | `{roots}`: the Markdown file the CLI reads as the user's own instructions. Core reads it and writes only its own block in it (see [Instruction files](#instruction-files)). |
| `skills` | `{roots}`: the directory of the CLI's user skills, one directory with a `SKILL.md` per skill. Core reads it and links library skills into it. |
| `files` | At most 8 `{id, roots}`: the files in the CLI's own format that hold its MCP servers, hooks, environment variables, model and model providers. `id` is 1–64 bytes of lowercase ASCII letters, digits and `-`, not starting or ending with `-`, unique in the agent. Only the backend reads their format. |
| `read` | Backend function that reports the MCP servers, hooks and environment variables `files` hold, and the documents in the directories of `subagents`, `commands` and `rules`. Required with `files`, unless `providers` is declared, and with any of `subagents`, `commands` and `rules`; refused without `files` and without all three. |
| `edit` | Backend function that applies one change to a staged copy of one of `files` or of one document file. Needs `read`. Without it the agent's MCP servers, hooks, environment variables and documents are shown, never changed. |
| `mcpServers` | `{transports?, fields?}`: what the CLI's MCP servers can hold, as `read` reports them and `edit` writes them (see [MCP servers](#mcp-servers)). Needs `read`. `transports` lists the transports the CLI connects with, each of `stdio`, `http` and `sse` at most once and at least one; absent is all three. `fields` lists the server fields the CLI keeps beyond name, transport, command, arguments and URL, each at most once: `environment`, `headers`, `enabled`, `disabledTools`, `startupTimeout` and `callTimeout`; absent is none. Added within `agents` 0. |
| `hooks` | `{events}`: what the CLI calls each portable hook event it runs and each matcher that narrows it (see [Hooks](#hooks)). Needs `read`. `events` maps at least one portable event to `{event, matchers?}`. `event` is the CLI's name for it, 1–64 ASCII letters, digits and `_`, a different one for each portable event. `matchers` maps matchers the portable event takes to the CLI's matcher for each, 1–256 characters without leading or trailing whitespace or control characters, a different one for each. A portable event or matcher left out is one the CLI does not run or cannot narrow to. Added within `agents` 0. |
| `subagents`, `commands`, `rules` | `{roots, extension, fields?}`: the directory of the CLI's user subagents, slash commands or rules, one file per document in the CLI's own format (see [Subagents, commands and rules](#subagents-commands-and-rules)). Needs `read`. `extension` is what every document file's name ends with after a `.`, without that `.`: 1–32 bytes of lowercase ASCII letters and digits in parts joined by single dots, such as `md`, `toml` or `agent.md`. `fields` lists the fields of the category the CLI keeps, each at most once: for `subagents` `model`, `effort`, `tools`, `skills` and `mcpServers`; for `commands` `argumentHint` and `model`; for `rules` `paths`. Absent is none. Added within `agents` 0. |
| `providers` | `{read, edit?, operations?, listKeptBy?, editsHeaders?, probe?, probes?}`: backend functions that report and change the CLI's model, model providers and profiles kept in `files`, and may list the models the agent offers and the providers it can add (see [Models and providers](#models-and-providers)). Needs `files`. `edit` and `operations` come together; `operations` lists each change `edit` makes at most once, from `addProvider`, `updateProvider`, `removeProvider`, `setProviderEnabled`, `setModel`, `setEffort`, `setSpeed`, `setModelMenu`, `setProviderModels`, `setProvider` and `setProfile`; `setProviderModels` needs `addProvider` with either `listKeptBy` value (added within `agents` 0). `listKeptBy` is `cli` (the default) when the CLI's configuration holds every custom provider, or `lithe` when it holds one active custom endpoint and Lithe keeps the list the user saved (see [Providers Lithe keeps](#providers-lithe-keeps)). `editsHeaders: true` says `edit` saves a provider's request headers (see [Request headers](#request-headers)); it needs `addProvider` or `updateProvider` and `listKeptBy: "cli"`. `probe` is the function that reaches a provider over the network for the user, and `probes` lists, each once, the requests it answers: `fetchModels` and `testConnection` (see [Probes](#probes)); the two come together. |

- A configuration declares at least one of `instructions`, `skills`,
  `files`, `subagents`, `commands` and `rules`. A function ID is
  dot-separated lowerCamelCase segments.
- Roots are written like [session roots](#session-records): 1–4 candidates,
  each `${userHome}` or `${env:NAME}` followed by at least one relative
  segment. The first candidate whose variable resolves to a nonempty value
  is the path, whether or not anything is there yet.
- The plugin declares `agents.configuration`. Until the user grants it, the
  agent is listed with `mayConfigure: false` and nothing of it is read or
  changed.
- `configuration` was added within `agents` 0. A Core that predates it
  refuses a manifest that declares it as invalid (`configuration` is an
  unknown field of the agent), and answers none of the `agentLibrary.*`
  commands.
- `providers` and the filters of `agentLibrary.read` were added later within
  `agents` 0. A Core that predates them refuses a manifest that declares
  `providers` as invalid, refuses a `read` payload with filters as
  `agents.invalidPayload`, and answers no `agentProviders.*` command. A
  host that sees no `configuration.providers` in the catalog shows no
  models or providers for the agent.
- The backups of the library's own changes, `backup` in
  `agentLibrary.read` and restoring an agent without `providers` were added
  later still within `agents` 0; see [Backups and restore](#backups-and-restore)
  for what a Core that predates them does.

#### The library

The host opens the library with `agentLibrary.configure {directory,
userHome, environment?}`. `directory` is a directory of the platform's
application data, never in the package or the installation, and both paths
are absolute (`agentLibrary.invalidDirectory`). `environment` gives the
values of the catalog's `sessionRootVariables`: at most 256, each name 1–256
bytes and each value at most 32 KiB (`agentLibrary.invalidEnvironment`). In
`directory`, created owner-only, Core keeps `library.json` (the servers with
the values of their environment variables and headers, the hooks, the
instruction sets, the subagents, commands and rules, and the environment
variables with their values; always written owner-only), `skills/<name>/` (one
directory per skill), `sources.json` (the folder each skill copied in from
this machine came from; always written owner-only; see
[Library skills](#library-skills)),
`state.json` (a digest of what Core last put in each agent's instruction
block, and of each document file Core wrote; see
[Subagents, commands and rules](#subagents-commands-and-rules)), `staging/` (the copies plugins edit and the skills being made or
copied in) and `backups/` (each agent's files as they were before Lithe
changed them, and the versions of a library skill Lithe replaced; see
[Backups and restore](#backups-and-restore)).

The library is `{mcpServers, hooks, instructions, subagents, commands,
rules, environment}`; each list but `mcpServers`, `hooks` and
`instructions` may be absent, which is empty:

- `mcpServers`: at most 256 `{name, transport, command?, args?, url?,
  environment?, headers?, note?, enabled?, pausedAgents?, disabledTools?,
  startupTimeoutSeconds?, callTimeoutSeconds?, icon?}`, names unique. A
  `stdio` server has a nonblank `command`, at most 64 `args` and may have
  `environment`; an `http` or `sse` server has an `http://` or `https://`
  `url`, neither `command` nor `args`, and may have `headers`.
  [MCP servers](#mcp-servers) describes the other fields.
- `hooks`: at most 256 `{id, name?, description?, event, matcher?, command,
  timeoutSeconds?}`. The host chooses `id` (1–64 bytes of lowercase ASCII
  letters, digits and `-`, unique); `name` is a name as below and
  `description` at most 1024 characters without NUL, both the library's own;
  `event` is a portable event, whose `matcher` is one the event takes, or an
  event as a CLI names it, 1–64 ASCII letters, digits and `_`, with any
  matcher (see [Hooks](#hooks)); `command` is nonblank; `timeoutSeconds` is
  1–86400.
- `instructions`: `{sets, agents}`. `sets` holds at most 64 `{id, name,
  text, on?, agents?}`, `id` like a hook's and `text` at most 256 KiB
  without NUL. `on` (default `false`) switches the set on; `agents` lists at
  most 256 distinct agent keys `<pluginID>/<agentID>` the set gives its text
  to, and an empty or absent list is every agent. `agents` of
  `instructions` maps at most 256 agent keys to `{enabled, extra?}`: whether
  the agent's instruction file follows the library, and at most 64 KiB of
  text only that agent gets. An agent key is at most 512 bytes and holds a
  `/`; it need not name an agent the catalog has now.
- `subagents`, `commands` and `rules`: at most 256 each `{name,
  description?, body, fields?}`, names unique in the category, as
  [Subagents, commands and rules](#subagents-commands-and-rules) describes.
- `environment`: at most 256 `{name, value?, note?}`, names unique, as
  [Environment variables](#environment-variables) describes.

A name is 1–128 characters without leading or trailing spaces or control
characters. A command, URL, matcher or argument is at most 4 KiB without
NUL.

An agent's instructions are the text of each set that is on and gives the
agent its text, in `sets` order, without trailing whitespace, then the
agent's `extra` without leading or trailing whitespace; the parts that have
text are joined by a blank line and end with one line break, and the
instructions are empty when none has text.

Each set had no switch of its own before, and `instructions` named the one
set every agent got in `active`. Core still reads such a `library.json`: the
set `active` names is on for every agent and every other set off, so each
agent's instructions are byte for byte what they were (an `active` that
names no set is `agentLibrary.invalidLibraryFile`). `read` never answers
`active`, Core writes the switches at the next save, and a `save` that gives
`active` is `agentLibrary.invalidLibrary`. `read` answers every set's `on`,
and its `agents` when not empty.

#### Library commands

| Command | Payload | Result |
| --- | --- | --- |
| `agentLibrary.configure` | `{directory, userHome, environment?}` | `{}` |
| `agentLibrary.read` | `{query?, agent?, presence?, sort?}` | `{directory, revision, library, portableHookEvents, skills, states, stateDetails, found, agents, matches?}` |
| `agentLibrary.save` | `{revision, library}` | `{revision, instructions}` |
| `agentLibrary.parseServers` | `{text}` | `{servers, problems}` |
| `agentLibrary.apply` | `{agent, change}` | `{changed}`; `{changed, revision, instructions}` for an instructions `import`, `{changed, revision}` for the `import` of a server, subagent, command, rule or environment variable |
| `agentLibrary.createSkill` | `{name, description, body?}` | `{name, revision}` |
| `agentLibrary.readSkill` | `{name}` | `{name, text, revision, files, truncated?}` |
| `agentLibrary.writeSkill` | `{name, revision, text}` | `{changed, revision}` |
| `agentLibrary.importSkill` | `{agent, name}` or `{directory}` | `{name, files, skipped}` |
| `agentLibrary.checkSkillSources` | `{names?}` | `{skills}` |
| `agentLibrary.reinstallSkill` | `{name, discardEdits?}` | `{name, files, skipped, changed}` |
| `agentLibrary.removeSkill` | `{name}` | `{unlinked}` |
| `agentLibrary.checkServer` | `{server, environment?, stderr?}` | `{server, transport, result, durationMs, toolCount, tools, toolsTruncated, …}` |
| `agentLibrary.serverProcesses` | `{agentTools?}` | `{processes, truncated}` |
| `agentLibrary.endServerProcess` | `{processID, startKey}` | `{ended}` |

- `save`, `apply`, `createSkill`, `writeSkill`, `importSkill`,
  `reinstallSkill`, `removeSkill`, `checkServer`, `serverProcesses` and
  `endServerProcess` run only for a request whose origin is the user
  (`agentLibrary.userActionRequired`): a plugin never changes the library
  or an agent's configuration, starts or reaches a server, or reads or ends
  a process. `parseServers` only reads the text it is given (see
  [Pasted servers](#pasted-servers)); `readSkill` and `checkSkillSources`
  only read. [Server checks and processes](#server-checks-and-processes)
  describes the last three of the first list.
- `revision` is the SHA-256 of `library.json` in lowercase hex, or `empty`
  before the first save. `save` replaces the library only while the file is
  still at `revision` (`agentLibrary.revisionChanged`) and never replaces a
  file it cannot read. A `library.json` Core cannot read as a library is
  `agentLibrary.invalidLibraryFile`; Core never rewrites it on its own.
- `agent` is `<pluginID>/<agentID>` of an agent that declares
  `configuration` (`agentLibrary.unknownAgent`) and whose plugin is granted
  `agents.configuration` (`agentLibrary.notGranted`).
- After the library is saved, Core brings the instruction block of every
  agent the library says follows it up to date and answers what it did in
  `instructions`, as [Instruction files](#instruction-files) describes. The
  library is saved whatever happens to an agent's file.

`read` answers `directory`, the library directory as configured, so the
host can show where the library is; the library, as `save` takes it back,
with each variable of a server and each environment variable given as
`{name, valueSet}` (and a variable's `note`) in place of its value; and `portableHookEvents`, `skills`, `states`, `stateDetails`, `found`
and `agents`:

- `portableHookEvents`: the portable hook events, each `{event, matchers}`,
  in the order and with the matchers of [Hooks](#hooks), for the host to
  offer.
- `skills`: the library's skills, `{name, description?, agents, source?}`,
  sorted by name; of more than 512, the first 512 by name. `agents` maps each agent key to `on` (the agent's skills
  directory has a link of that name into the library), `conflict` (an entry
  of that name that is not) or `off`. `source` is `{path, installedAtMs}`
  for a skill copied in from a folder (see [Library skills](#library-skills)).
- `states.mcpServers` maps each library server's name, `states.hooks` each
  library hook's `id`, `states.subagents`, `states.commands` and
  `states.rules` each library document's name, and `states.environment`
  each library variable's name, to the same kind of map. A server's state
  is as [MCP servers](#mcp-servers) describes, a document's as
  [Subagents, commands and rules](#subagents-commands-and-rules) and a
  variable's as [Environment variables](#environment-variables). A hook is `on`
  when the agent has a hook with the `event`, `matcher` and `command` a
  `put` writes (an empty matcher is no matcher), `unsupported` when a `put`
  would be refused as [Hooks](#hooks) describes, otherwise `off`.
  An agent whose plugin is not granted, whose `read` failed or that declares
  no `read` is in none of these maps, and one whose directory of a document
  category Core could not list is in none of that category's; one whose
  skills directory Lithe could not read, or that declares no `skills`, is in
  no skill's `agents`.
- `stateDetails` is `{mcpServers, hooks, subagents, commands, rules,
  environment}`, keyed like `states`, with an entry only where there is
  something to say: `{reason?, unsupportedFields?}`. `reason` is why the
  item cannot be put into the agent, as the refusal of that `put` would say
  it: for a hook `agentLibrary.noTarget`, `agentLibrary.hooksNotDeclared`,
  `agentLibrary.unsupportedEvent` or `agentLibrary.unsupportedMatcher`, for
  a server those of [MCP servers](#mcp-servers), for a document those of
  [Subagents, commands and rules](#subagents-commands-and-rules), for a
  variable those of [Environment variables](#environment-variables); for a
  server, a document or a variable also for a `conflict` the library's
  item cannot replace. `unsupportedFields` lists the fields the server or
  document uses that the agent does not keep, as
  `configuration.mcpServers.fields` or the category's `fields` names them,
  in the contract's order.
- `found`: what agents hold outside the library, one group per item (see
  [Found items](#found-items)).
- `agents`: one entry per agent that declares `configuration`, in catalog
  order: `{agent, pluginID, agentID, displayName, icon?, mayConfigure,
  editable, mcpServerSupport?, hookSupport?, backup?, instructions?, skills?,
  mcpServers?, hooks?, hookEvents?, providedSkills?, environment?, targets?,
  readError?, subagents?, commands?, rules?}`.
  An agent whose plugin is not granted gives only the fields up to
  `editable`.
  - `mcpServerSupport`: `{transports, fields}`, the agent's
    `configuration.mcpServers` with the defaults applied, for an agent that
    declares `read`.
  - `hookSupport`: the agent's `configuration.hooks`, for an agent that
    declares it.
  - `backup`: `{savedAtMs, modifiedSince}` while Core keeps a backup of the
    agent's files, whichever command changed them, as
    [Backups and restore](#backups-and-restore) describes; the same that
    `agentProviders.read` gives an agent that declares `providers`.
  - `instructions`: `{path, state, ownLines?}`, for an agent that declares
    `instructions`. `state` compares the file with the agent's
    instructions, as [Instruction files](#instruction-files) describes:
    `absent`, `noBlock`, `current`, `stale`, `edited`, `tooLarge` or
    `unreadable`. `ownLines`, given whenever the file could be read, counts
    the lines of the user's own text outside Lithe's block.
  - `skills`: `{path, items}` with up to 512 `{name, kind, description?}`
    sorted by name, the first 512 by name when the directory holds more,
    `kind` being `library` (a link into the library), `own` (a directory of
    the agent's own) or `link` (a link elsewhere); or `{path, error:
    "agentLibrary.unreadable"}`. Entries without a readable `SKILL.md`,
    hidden entries and plain files are left out.
  - `mcpServers` and `hooks` are what `read` reported, each with
    `inLibrary`, whether the library holds the same item (for a server,
    whether the library's server of its name writes exactly it into this
    agent; for a hook, whether a library hook's `put` writes it). A hook
    that is a portable event under the names `hookSupport` gives also has
    `portable: {event, matcher?}`, the portable event and matcher it is
    (see [Hooks](#hooks)). A server's variables are `{name, valueSet}`,
    whether the plugin reported a value, never the value, and names
    reported alone are variables without one. `hookEvents` and `providedSkills` are as `read`
    reported them; `targets` is `{mcpServers, hooks, environment}`, whether
    the plugin names a file for each.
  - `environment` is the variables `read` reported, each `{name, valueSet,
    origin, provider?, inLibrary}`: `valueSet` whether the plugin reported a
    value, never the value, and `inLibrary` whether the library holds the
    variable with that value.
  - `subagents`, `commands` and `rules`, for an agent that declares the
    category and whose directory resolves: `{path, fields, items}`, `fields`
    the ones the agent keeps and `items` the documents `read` reported, each
    `{name, origin, file?, description?, provider?, inLibrary}`, `file`
    naming the listed file that holds one of the user's own and `inLibrary`
    whether it is a library document Core wrote there as it is now; `{path,
    fields, error: "agentLibrary.unreadable"}` when Core could not list the
    directory. Without a successful `read` there are no `items`.
  - `readError` is the code of a failed `read` (`agentLibrary.backendUnavailable`,
    `agentLibrary.readFailed` or `agentLibrary.invalidSnapshot`); the rest
    of the entry still answers.

The filters of `read` are optional. Without any, the answer is exactly as
above and has no `matches`. With any, `library`, `skills`, `states`,
`stateDetails`, `found` and `agents` are still whole, because `save` replaces the whole library, and
`matches` is `{mcpServers, hooks, skills, subagents, commands, rules,
environment}`: the keys (server name, hook `id`, skill name, document name,
variable name) of the library items the filters keep, in the order
`sort` gives, or in library order without `sort`.

| Filter | Keeps |
| --- | --- |
| `query` | Items whose text contains it, ignoring case: a server's name and note; a hook's `id`, `name`, `description`, `event`, `matcher` and `command`; a skill's name and description; a document's name and description; a variable's name and note, never its value. At most 256 characters without NUL. |
| `agent` with `presence` | Items whose state for the agent key `agent` is `on` (`presence: "present"`) or anything else (`"missing"`: `off`, `conflict` or `unsupported`). An agent with no state for the item, such as one whose `read` failed, keeps nothing. The two come together. |
| `sort` | `name` orders by name ignoring case, a hook by its `name`, or its `id` when it has none, and hooks of the same name by `id`; `agentCount` orders by how many agents have the item `on`, most first, then by name. |

A query that is too long or holds NUL, or an `agent` without `presence` or
the other way round, is `agentLibrary.invalidFilter`. An `agent` that is not
a configurable agent is `agentLibrary.unknownAgent`, and one whose plugin is
not granted `agentLibrary.notGranted`. Any other field or value is
`agents.invalidPayload`.

`apply` makes one `change`, and answers `changed: false` when the agent
already had what it asks for:

| `change` | Effect |
| --- | --- |
| `{category: "mcpServers", op: "put", name}` | puts the library server `name` into the agent |
| `{category: "mcpServers", op: "remove", name}` | removes the agent's own server `name` |
| `{category: "mcpServers", op: "import", name, revision}` | copies the agent's server `name`, values included, into the library at `revision` (see [MCP servers](#mcp-servers)); the agent's files stay as they are |
| `{category: "hooks", op: "put", id}` | puts the library hook `id` into the agent |
| `{category: "hooks", op: "remove", id}` | removes from the agent the hook a `put` of the library hook `id` writes |
| `{category: "hooks", op: "remove", hook: {event, matcher?, command, timeoutSeconds?}}` | removes the agent's own hook that is this hook, as the agent's entry lists it |
| `{category: "skills", op: "link", name}` | links the library skill `name` into the agent's skills directory |
| `{category: "skills", op: "unlink", name}` | removes the agent's link of that name into the library |
| `{category: "instructions", op: "write", replace?}` | brings Lithe's block in the agent's instruction file up to date |
| `{category: "instructions", op: "import", id, name?, revision, replace?}` | moves the user's own text in the agent's instruction file into the set `id` of the library |
| `{category: "subagents" \| "commands" \| "rules", op: "put", name}` | writes the library document `name` into the agent's file for it (see [Subagents, commands and rules](#subagents-commands-and-rules)) |
| `{category: "subagents" \| "commands" \| "rules", op: "remove", name}` | removes the agent's own files that hold a document `name` |
| `{category: "subagents" \| "commands" \| "rules", op: "import", name, revision}` | copies the agent's own document `name` into the library at `revision`; the agent's files stay as they are |
| `{category: "environment", op: "put", name}` | puts the library variable `name`, with its value, into the agent (see [Environment variables](#environment-variables)) |
| `{category: "environment", op: "remove", name}` | removes the agent's own variable `name` |
| `{category: "environment", op: "import", name, revision}` | copies the agent's variable `name`, value included, into the library at `revision`; the agent's files stay as they are |

Any other combination, such as a hook `remove` with both `id` and `hook` or
neither, is `agentLibrary.invalidChange`; a library item that does not exist
is `agentLibrary.unknownItem`.

A server, hook or environment variable changes through the plugin, on a
copy (a document as
[Subagents, commands and rules](#subagents-commands-and-rules) describes):

1. Core asks `read` for what the files hold now and takes the file its
   `targets` names for the category (`agentLibrary.noTarget`; an agent
   without `edit` is `agentLibrary.notEditable`). Removing an item the
   user's own configuration does not hold, including one the CLI installed
   itself, is `agentLibrary.notInAgent`; putting a hook, a server or a
   variable the agent cannot take is refused as [Hooks](#hooks),
   [MCP servers](#mcp-servers) and
   [Environment variables](#environment-variables) describe.
2. Core follows links in the file's path to the file itself (a link to
   nothing is `agentLibrary.brokenLink`), copies the file, or nothing when it
   does not exist, into an owner-only file in `staging/`, and calls `edit`
   on the copy.
3. When `edit` answers `changed` and the copy differs from the file, Core
   calls `read` again with the copy in place of the file. The change must
   show there (`agentLibrary.editNotApplied`). When `edit` answers
   `changed: false`, or leaves the copy as the file was, nothing is written,
   but the change must already show in the file: Core drops whatever the
   plugin left in its copy and calls `read` again with a fresh copy of the
   file (`agentLibrary.editNotApplied` when the change is not there). So a
   plugin that ignores a change cannot pass it off as already made.
4. Core replaces the file only if it still holds the bytes it copied
   (`agentLibrary.fileChanged`): a new file next to it, with the old file's
   permissions (owner-only for a new file), written to disk and renamed over
   it. The copy is removed either way.
5. Before replacing the file, Core backs it up
   ([Backups and restore](#backups-and-restore)); when it cannot, the file
   is not changed (`agentLibrary.backupFailed`).

A skill is linked as a symbolic link to `skills/<name>` of the library.
Unlinking removes only a link into the library
(`agentLibrary.notLibraryLink`); linking over an entry of the agent's own is
`agentLibrary.agentSkillExists`. On Windows a link needs Developer Mode or
an elevated process, otherwise `agentLibrary.linkFailed`. An agent without
`skills` is `agentLibrary.noSkills`. A link replaces and removes nothing of
the agent's own, so Core keeps no backup for it, and a restore leaves links
as they are.

Instructions are written and imported as
[Instruction files](#instruction-files) describes.

The library's own skills are made, edited, copied in and installed again
as [Library skills](#library-skills) describes.

#### Library skills

A library skill is a directory `skills/<name>/`, not a link, holding a
regular file `SKILL.md` Core can open, whose YAML front matter gives the
skill's `name` and `description`. Of the front matter Core reads only these
two, as YAML reads them: a plain scalar ends where a comment starts, at a
`#` that opens the value or follows a space or tab; a single- or
double-quoted scalar is the text between its quotes, `#` included, and may
be followed by a comment; the lines of a block scalar (`|` or `>`) are its
text. `read` cuts a description to 1024 characters, and reads a `SKILL.md`
larger than 64 KiB as a skill without one. A skill's name is 1–64 bytes of
ASCII letters, digits, `.`, `_` and `-`, not starting with `.`
(`agentLibrary.invalidSkillName`). `read` lists at most 512 skills, the
first 512 by name.

A skill that enters the library, made or copied in, also has a name that
does not end with `.` and is no Windows device name such as `con`. Names
are compared ignoring ASCII case, so that every host can hold the library:

- a skill `read` lists of that name is `agentLibrary.skillExists`;
- any other entry of `skills/` of that name is
  `agentLibrary.skillNameTaken`: a file, a link, a directory without a
  `SKILL.md` Core can open, or a skill beyond the 512 `read` lists. `read`
  lists none of them; the user removes or renames the entry in the library
  directory (`directory` in `read`);
- a library that lists 512 skills is `agentLibrary.libraryFull`.

A skill is made or copied in `staging/` and moved into `skills/` whole,
never over anything there.

`createSkill {name, description, body?}` makes a skill whose `SKILL.md` is
front matter with `name` and `description`, a blank line, then `body`, or a
heading `# <name>` without one. Core joins the description's lines and runs
of whitespace into single spaces; it is then 1–1024 characters without
other control characters (`agentLibrary.invalidSkillDescription`). Each
value is written as a plain YAML scalar when YAML reads it back as the same
string, otherwise single-quoted. The file is at most 64 KiB
(`agentLibrary.fileTooLarge`) without NUL (`agentLibrary.invalidSkillFile`).
It answers the skill's `name` and the `revision` of its `SKILL.md`.

`readSkill {name}` answers the skill's `SKILL.md` whole as `text`, with its
`revision`, the SHA-256 of the file in lowercase hex. The file must be a
regular file of at most 64 KiB (`agentLibrary.fileTooLarge`) that is UTF-8
(`agentLibrary.unreadable`). `files` lists the skill's other regular files,
`{path, size}` in path order, `path` relative to the skill with `/` and
`size` in bytes; Core never reads or writes them. It lists at most 1024 of
them, 16 levels deep, and adds `truncated: true` when there are more. A
name the library has no skill of is `agentLibrary.unknownItem`.

`writeSkill {name, revision, text}` replaces the `SKILL.md` with `text`
while the file is still at `revision` (`agentLibrary.revisionChanged`).
`text` is at most 64 KiB (`agentLibrary.fileTooLarge`), has no NUL and
opens with front matter between two `---` lines
(`agentLibrary.invalidSkillFile`); its `name` is the skill's name, or the
`name` the file gives now (`agentLibrary.skillNameMismatch`), and its
`description` has 1–1024 characters, not all whitespace, without control
characters other than whitespace (`agentLibrary.invalidSkillDescription`).
Text the file already holds answers `changed: false` and writes nothing.
Before the file is replaced, Core backs it up
([Backups and restore](#backups-and-restore)); when it cannot, the file is
not changed (`agentLibrary.backupFailed`). The new file replaces the old
one with the old one's permissions. Every agent the skill is linked into
reads the new text at once. It answers `changed` and the new `revision`.

`importSkill` copies a skill into the library: `{agent, name}` the agent's
own skill directory `name` (a link is `agentLibrary.notOwnSkill`; an agent
without `skills` is `agentLibrary.noSkills`), `{directory}` an absolute
folder the user chose (`agentLibrary.invalidSkillDirectory`); any other
shape is `agentLibrary.invalidImport`. The directory needs a `SKILL.md`
that is a regular file, not a link (`agentLibrary.notSkill`). The skill's
name is `name`, else the `name` of the `SKILL.md` front matter, else the
directory's name. The copy:

- reads the directory through handles that never follow a link, so nothing
  outside it is read; links inside it are left out;
- leaves behind entries named `.git` and `.DS_Store`, wherever they are;
- refuses a device, socket, pipe or other entry that is not a regular file,
  directory or link (`agentLibrary.specialFile`);
- takes at most 1024 files, 16 MiB and 16 levels (`agentLibrary.skillTooLarge`);
- keeps a file's executable bit where the platform has one.

It answers how many regular files it copied (`files`) and how many entries
it left out (`skipped`). A copy that fails leaves nothing behind.

A skill copied in from `{directory}` has a source, which `sources.json`
records: the folder's path as given, when the copy was made
(`installedAtMs`, milliseconds since the epoch), and the digest of what was
copied. The digest is the SHA-256 over each copied file's path, whether it
is executable, and the SHA-256 of its bytes, so it changes when a file the
copy takes changes and not when a link or a left-behind entry does. A skill
made with `createSkill` or copied from an agent has no source. `read` gives
each skill's source as `{path, installedAtMs}`.

`checkSkillSources {names?}` answers `skills`, one `{name, path,
installedAtMs, state, reason?, edited}` for each library skill with a
source, or each of `names` (at most 512 skill names; more is
`agentLibrary.invalidFilter`, an invalid one `agentLibrary.invalidSkillName`)
that has one:

| `state` | Meaning |
| --- | --- |
| `unchanged` | The folder holds what was copied. |
| `changed` | The folder holds something else; `reinstallSkill` copies it. |
| `unavailable` | The folder cannot be copied now; `reason` is the refusal `reinstallSkill` would give: `agentLibrary.sourceMissing` (not a directory any more), `agentLibrary.notSkill`, `agentLibrary.specialFile`, `agentLibrary.skillTooLarge` or `agentLibrary.unreadable`. |

`edited` says whether the library's copy differs from what was copied, as
the same digest of the library's directory tells, or cannot be read in
full. The check reads every file of each folder it compares; it changes
nothing and never uses the network.

`reinstallSkill {name, discardEdits?}` copies the skill again from its
source, as `importSkill` copies, and puts the copy in place of the
library's. A skill without a source is `agentLibrary.noSource`, and the
refusals of the copy are those of `importSkill` with
`agentLibrary.sourceMissing` for a folder that is no longer a directory.
When the library's copy is `edited`, it is replaced only with
`discardEdits: true` (`agentLibrary.skillEdited`). When the library already
holds what the folder holds, nothing changes (`changed: false`). Otherwise
the library's directory moves into the skill's backups
([Backups and restore](#backups-and-restore)) and the copy takes its
place; when the directory cannot move there nothing changes
(`agentLibrary.backupFailed`), and when the copy cannot take its place
the directory is put back (`agentLibrary.writeFailed`). The source record
then holds the new time and digest. Links into the library keep pointing at
the skill, so agents read the new version at once.

`removeSkill {name}` removes the skill's links from the skills directory of
every agent whose plugin is granted, then the skill with its source record
and its backups, and answers how many links it removed. A link in an agent
whose plugin is not granted is left, and leads nowhere.

These commands, `sources.json`, the skill backups and `source` in `read`
were added within `agents` 0, as were the refusal of special files, the
entries left behind, the stricter names of skills entering the library,
`agentLibrary.skillNameTaken`, comments in front matter, the first 512 by
name, and `agentLibrary.backupFailed` for the library's commands.

#### MCP servers

A library server's fields beyond `name`, `transport`, `command`, `args` and
`url`:

| Field | Meaning |
| --- | --- |
| `environment` | At most 64 `{name, value?}`, the environment variables of a `stdio` server. A name is 1–128 bytes of ASCII letters, digits, `_` and `-`, unique in the list; a value is at most 32 KiB without NUL. |
| `headers` | At most 64 `{name, value?}`, the HTTP headers of an `http` or `sse` server: names as above, unique ignoring ASCII case; a value also has no line break. |
| `note` | At most 1024 characters without NUL: the user's own note on the server. |
| `enabled` | `false` switches the server off; absent is on. |
| `pausedAgents` | At most 256 distinct agent keys, only while the server is off: the agents the host took the server out of when it switched it off, to put it back into when it switches it on. Core keeps them and does nothing else with them. |
| `disabledTools` | At most 256 distinct names of the server's tools, each a name as for a server, that agents leave out. |
| `startupTimeoutSeconds` | 1–86400: how long an agent waits for the server to start. |
| `callTimeoutSeconds` | 1–86400: how long one call of the server's tools may take. |
| `icon` | `{type, data}`: a picture for the server, `data` its bytes in standard Base64, 1 byte to 32 KiB decoded, and `type` `image/png`, `image/jpeg`, `image/gif` or `image/webp`, which the bytes must start as. Core fetches no icon. |

`note`, `icon` and `pausedAgents` are the library's own and never reach an
agent.

The values of environment variables and headers are secrets, written and
never read back:

- `library.json` keeps them, and Core writes it owner-only.
- `read` gives each variable as `{name, valueSet}`, in the library and in
  each agent's servers, never its value.
- In a `save`, a variable with `value` takes that value; one without (such
  as the `{name, valueSet}` `read` gave) keeps the value the library has
  for the variable of that name, ignoring ASCII case for a header, in the
  server of the same name. A server the user renames gives the name it had
  as `renamedFrom`, which keeps its values and is not kept itself. A
  variable left out loses its value with it.
- A `put` hands the values to the plugin's `edit`; the plugin's `read`
  reports them back, so Core can tell whether the agent holds the library's
  server and can import the agent's.
- No answer but `parseServers`, no refusal and no log carries a value; a
  payload that does not decode is refused (`agents.invalidPayload`) without
  the decoder's text, which could quote one.

What a `put` writes depends on what the agent's plugin declares in
`configuration.mcpServers` (`mcpServerSupport` in `read`):

- A server whose transport the agent does not connect with is never written
  (`agentLibrary.transportUnsupported`).
- A server with environment variables or headers is written only into an
  agent that keeps them, since without them it would not start or not
  authenticate (`agentLibrary.fieldUnsupported`), and only when each has a
  value (`agentLibrary.valueMissing`).
- A server switched off is written with `enabled: false` into an agent that
  keeps `enabled`, and into no other (`agentLibrary.serverOff`): the host
  takes it out of such an agent with `remove` and notes the agent in
  `pausedAgents`.
- `enabled` goes to every agent that keeps it, so a `put` also switches a
  server back on there. `disabledTools` and the timeouts go to an agent that
  keeps them and are left out otherwise.

A server's state for an agent compares what a `put` would write with the
agent's servers of that name: the same transport, `command`, `args`, `url`,
variables and values (header names ignoring ASCII case), and the same of
each further field the agent keeps (`disabledTools` in any order); a field
the agent does not keep is not compared.

| State | When |
| --- | --- |
| `on` | The agent has a server of that name that is what a `put` writes. |
| `conflict` | The agent has a server of that name that differs. |
| `unsupported` | The agent has none, and its plugin names no file for servers (`agentLibrary.noTarget`) or a `put` is refused as above. |
| `off` | The agent has none and a `put` would write it. |

`import` takes the agent's server `name` into the library: of the agent's
servers of that name, the first whose every value the plugin reported and
that is the user's own, else the first whose every value it reported, else
the first of the user's own, else the first. It takes the server's
transport, command, arguments, URL, variables with their values, switch,
tools left out and timeouts. It is refused when the agent has no server of
that name (`agentLibrary.notInAgent`), the library is no longer at
`revision` (`agentLibrary.revisionChanged`), already has a server of that
name (`agentLibrary.serverExists`) or holds 256 (`agentLibrary.libraryFull`),
or the server breaks a rule of the library (`agentLibrary.invalidLibrary`,
such as a timeout of 0). A variable whose value the plugin did not report is
imported without one; the user gives it before a `put`. A missing `name` or
`revision` is `agentLibrary.invalidChange`.

#### Hooks

A library hook names its event in one of two ways:

- A portable event, the same moment in every CLI under a name of its own.
  Core knows the portable events and the matchers that narrow each; an
  agent's plugin declares in `configuration.hooks` what its CLI calls those
  it runs (`hookSupport` in `read`).
- An event as one CLI names it, such as `PreToolUse`, with that CLI's own
  matcher. Core writes it as it is into any agent whose `read` lists the
  event in `hookEvents`, or lists none.

A portable event holds a `-` and a CLI's event name never does, so the two
never mix up.

| Event | When it runs | Matchers |
| --- | --- | --- |
| `turn-end` | The agent has finished its answer to a turn. | none |
| `after-tool` | A tool call has finished. | `shell` (the agent's tool that runs commands), `edit` (its tools that change files) |
| `before-tool` | A tool call is about to run. | `shell`, `edit` |
| `prompt-submit` | The user has sent a prompt, before the agent reads it. | none |
| `session-start` | A session starts. | `startup` (a new session), `resume` (one resumed), `clear` (one after the conversation was cleared), `compact` (one after its context was compacted), `fork` (one forked from another) |

A portable hook without a matcher runs for every tool or start. A `put`
writes a portable hook with the CLI's event and, for its matcher, the CLI's
matcher, both as `configuration.hooks` declares them; its command and
timeout go as they are. `name` and `description` stay in `library.json`: no
plugin and no agent is given them.

Each agent's hooks read back the same way. An agent's hook whose event is
one a portable event is declared as, and whose matcher is none or one
declared for that event, is that portable event and matcher: `read` gives it
as `portable` in the agent's entry, and [Found items](#found-items) groups
it under them. Any other hook stays in its CLI's terms.

A `put` of a hook, and its state, are refused or `unsupported` for the first
of these that applies:

| Reason | When |
| --- | --- |
| `agentLibrary.noTarget` | The agent's `read` names no file for hooks. |
| `agentLibrary.hooksNotDeclared` | The hook names a portable event and the agent's plugin declares no `configuration.hooks`. |
| `agentLibrary.unsupportedEvent` | The plugin's `configuration.hooks` does not declare the portable event, or the event the hook is written under is not in the `hookEvents` the agent's `read` lists (an empty list allows every event). |
| `agentLibrary.unsupportedMatcher` | The hook narrows a portable event by a matcher the plugin does not declare for it. Written without one, the hook would run where the user said it must not. |

A hook already `on` has no reason.

#### Subagents, commands and rules

A subagent, a slash command and a rule are each a document the user keeps
once in the library and that goes into an agent as one file in the CLI's
own format, in the directory the agent's plugin declares for the category
(`configuration.subagents`, `commands` or `rules`). Core reads no CLI's
format: it lists the directory, the plugin's `read` says what each listed
file holds, and its `edit` writes one document into a staged copy of one
file.

A library document is `{name, description?, body, fields?}`:

| Category | `description` | `fields` |
| --- | --- | --- |
| `subagents` | required: a CLI picks a subagent by it | `model`, `effort` (text); `tools`, `skills`, `mcpServers` (lists) |
| `commands` | optional | `argumentHint`, `model` (text) |
| `rules` | none | `paths` (list) |

- `name` is 1–64 bytes of lowercase ASCII letters, digits, `-` and `_`,
  starting and ending with a letter or digit, and not a Windows device name
  such as `con`, so it names the same file on every host. It is unique in
  its category.
- `description` is at most 8192 characters, `body` (the subagent's prompt,
  the command's text, the rule) at most 128 KiB; neither is blank or holds
  NUL.
- A text field is 1–512 characters without leading or trailing whitespace
  or control characters; a list holds 1–64 distinct such entries. Core
  checks only that, and hands the values to the plugin as they are: what a
  model name, a tool, a skill, a server or a path pattern means is the
  CLI's.

A `put` writes the document as the agent can keep it:

- An agent whose plugin declares no directory for the category, or whose
  directory does not resolve, takes none (`agentLibrary.noTarget`).
- `tools` and `paths` narrow what a document does: the tools a subagent may
  use, the files a rule applies to. A document with one goes only into an
  agent that keeps it (`agentLibrary.fieldUnsupported`); written without it,
  it would do more than the user said.
- Any other field the agent does not keep is left out of what `edit`
  receives, and listed in `unsupportedFields`.
- The document replaces the agent's own document of the name in the file
  that holds it. When the agent holds none, it goes into
  `<name>.<extension>`, where nothing may be yet (`agentLibrary.fileTaken`:
  something is there that the plugin does not read as a document of the
  name).

Core tells a document it wrote by what it recorded when it wrote it: in
`state.json`, per agent and document, the file, the SHA-256 of the bytes
written there and that of the document as `edit` received it. A file
changed since, by hand or by the CLI, or a library document changed since,
no longer matches, even if it holds the same text again.

| State | When |
| --- | --- |
| `on` | Core wrote the library's document as it is now into a file of the agent that still holds those bytes. |
| `conflict` | The agent holds a document of the name that is not that; `reason` says why a `put` cannot replace it, when it cannot. |
| `unsupported` | The agent holds none and a `put` is refused: `agentLibrary.noTarget`, `agentLibrary.fieldUnsupported` or `agentLibrary.fileTaken`. |
| `off` | The agent holds none and a `put` would write it. |

- `put` copies the file, or nothing when there is none, into `staging/`,
  calls `edit` on the copy, and calls `read` with the copy in place of the
  file and `content: true`. The copy must give the document back: the same
  name, description and body, each compared without surrounding
  whitespace, and the same value or none of each field the agent keeps, a
  list in any order (`agentLibrary.editNotApplied`). Core then replaces the
  file as for a server (steps 4 and 5 of [Library commands](#library-commands))
  and records it. A `put` that finds the file already holding what it would
  write answers `changed: false` and records the file once `read` gives the
  document back from it.
- `remove` removes each of the user's own files that hold a document of the
  name, each backed up first; a link is removed, not the file it leads to.
  A file whose bytes changed since Core listed it is
  `agentLibrary.fileChanged`; an agent whose own files hold none is
  `agentLibrary.notInAgent`. A document the CLI installed itself is never
  removed.
- `import` reads the agent's own file that holds a document of the name
  with `content: true`, adds what `read` gives to the library at
  `revision`, and records the file as the library's document, so it reads
  as `on` while neither changes; the file stays as it is. It is refused when
  no file of the user's own holds one (`agentLibrary.notInAgent`), the
  library is no longer at `revision` (`agentLibrary.revisionChanged`),
  already has a document of the category and name
  (`agentLibrary.itemExists`) or holds 256 (`agentLibrary.libraryFull`), or
  the document breaks a rule above (`agentLibrary.invalidLibrary`, such as
  a name the library does not take or a subagent without a description).
  A missing `name` or `revision` is `agentLibrary.invalidChange`.

Core lists a declared directory itself: each entry whose UTF-8 name ends in
`.<extension>` after at least one character, does not start with `.`, has
no control character, is at most 255 bytes and is a regular file or a link
to one; at most 256, the first by name. A directory that does not exist
lists none. Core reads at most 1 MiB of a document file, to compare it with
its record or back it up; a larger file never reads as `on`, and removing
it is `agentLibrary.fileTooLarge`.

#### Environment variables

The library's `environment` holds variables the user keeps once and puts
into the agents whose CLI gives them to the processes it starts, such as a
settings file's block of variables. The plugin's `read` names the declared
file that holds them in `targets.environment` and reports them; its `edit`
puts or removes one in a staged copy of that file, as for a server (see
[Library commands](#library-commands)).

A library variable is `{name, value?, note?}`: `name` is 1–128 ASCII
letters, digits and `_`, not starting with a digit; `value` at most 32 KiB
without NUL; `note`, the user's own word on it, at most 1024 characters
without NUL, never written into an agent.

Values are secrets, kept as a server's variables are (see
[MCP servers](#mcp-servers)):

- `library.json` keeps them, and Core writes it owner-only.
- `read` gives a library variable as `{name, valueSet, note?}` and an
  agent's as `{name, valueSet, origin, provider?, inLibrary}`, never a
  value.
- In a `save`, a variable with `value` takes that value; one without keeps
  the value the library has for its name, or for the name it gives as
  `renamedFrom` when the user renamed it, which is not kept itself.
- A `put` hands the value to the plugin's `edit`; the plugin's `read`
  reports values back, so Core can tell whether the agent holds the
  library's variable and can import one.
- No answer, refusal or log carries a value, and no log a variable's name.

| State | When |
| --- | --- |
| `on` | The agent holds the variable with the library's value. |
| `conflict` | The agent holds the name with another value, or with one its plugin does not report; `reason` is `agentLibrary.valueMissing` when the library has no value to put there. |
| `unsupported` | The agent holds none and a `put` is refused: its plugin names no file for variables (`agentLibrary.noTarget`), or the library has no value (`agentLibrary.valueMissing`). |
| `off` | The agent holds none and a `put` would write it. |

`remove` takes the user's own variable out; one the CLI holds from
elsewhere is `agentLibrary.notInAgent`. `import` takes the agent's variable
`name` into the library: of its copies, the first whose value the plugin
reported and that is the user's own, else the first whose value it
reported, else the first of the user's own, else the first. A value the
plugin did not report is imported as none, which the user gives before a
`put`. It is refused as a document's import is: `agentLibrary.notInAgent`,
`agentLibrary.revisionChanged`, `agentLibrary.itemExists`,
`agentLibrary.libraryFull` or `agentLibrary.invalidLibrary`.

#### Server checks and processes

The host checks a library server, lists the processes that run library
servers and ends one, each only when the user asks; Core never checks or
lists on its own. Core knows no server, agent or CLI by name.

`agentLibrary.checkServer {server, environment?, stderr?}` checks the
library server named `server` (`agentLibrary.unknownItem`) the way an agent
connects to it: MCP `initialize`, `notifications/initialized`, then the
pages of `tools/list`; nothing else is called. It uses the server as the
library keeps it, every environment variable and header with its value
(`agentLibrary.valueMissing`). `startupTimeoutSeconds` bounds everything up
to the `initialize` answer, starting the process or connecting included, and
`callTimeoutSeconds` all pages of `tools/list` together; each is 30 seconds
when the server has none and at most 120 seconds. One check of a server
runs at a time, and at most four checks together
(`agentLibrary.checkBusy`).

- A `stdio` server is started on this machine, never on a remote workspace
  host, in the user's home (`userHome` of `agentLibrary.configure`; `PWD`
  is set to it on macOS and Linux). Its environment is the one Core
  inherited, then the host's `environment` (such as the login shell's
  `PATH`; at most 256 variables, names 1–256 bytes without `=` or NUL,
  values at most 32 KiB without NUL, `agentLibrary.invalidServerEnvironment`),
  then the server's own variables. Its `command` is looked up as a process
  start looks it up: a command with a path separator is a path from the home,
  any other is looked for in each directory of `PATH`, on Windows with each
  `PATHEXT` extension. The server and every process it starts form one
  process tree (a process group on macOS and Linux, a Job Object on
  Windows, without a console window), which Core always ends when the check
  ends, also when it failed or timed out: it closes the server's input,
  gives it one second to exit, then ends the tree and waits at most five
  seconds. Lines of its output that are not JSON are passed over.
- An `http` (Streamable HTTP) or `sse` server is reached only at a loopback
  address: `localhost`, `127.0.0.0/8` or `::1`; `localhost` is not looked
  up, Core tries `127.0.0.1`, then `::1`. Any other host answers
  `unsupported` with `reason: "remoteAddress"` and an `https` URL at a
  loopback address `reason: "secureConnection"`, both without a byte sent.
  Requests carry the server's headers, except those Core sets itself
  (`Host`, `Accept`, `Content-Type`, `Content-Length`, `Connection`,
  `Transfer-Encoding`, `Mcp-Session-Id`, `MCP-Protocol-Version`). An `http`
  server's session is ended with `DELETE` when the check ends; an `sse`
  server's stream must name its endpoint on the same scheme, host and port.

The answer:

| Field | Meaning |
| --- | --- |
| `server`, `transport` | The server checked. |
| `result` | `ok`, `startFailed`, `exited`, `unreachable`, `timedOut`, `handshakeFailed`, `protocolError` or `unsupported`. |
| `step` | Where a failure stopped: `start`, `connect`, `endpoint` (an `sse` server's endpoint), `initialize` or `toolsList`. |
| `reason` | For `startFailed`, `notFound` (no such program) or `refused` (the system did not start it); for `unsupported`, `remoteAddress` or `secureConnection`. |
| `exitCode` | For `exited`, the process's exit code when it had one. |
| `httpStatus`, `rpcCode` | For `handshakeFailed` and `protocolError`, the HTTP status or JSON-RPC error code the server answered. |
| `durationMs` | How long the check took, cleanup included. |
| `protocolVersion`, `serverInfo` | What the server answered `initialize` with: `{name?, version?}`, each at most 128 characters without control characters. |
| `toolCount` | Every tool the pages read held. |
| `tools` | At most 500 `{name, description?, disabled?}` in the server's order, each `name` a valid `disabledTools` name; `description` is the first paragraph of the tool's description, or its title, on one line and at most 500 characters; `disabled: true` when the library's `disabledTools` holds the name. |
| `toolsTruncated` | Tools were left out of `tools`: more than 500, a name `disabledTools` cannot hold, more than ten pages, or a later page refused. |
| `unlistedDisabledTools` | Only for `ok` with every tool listed: the names `disabledTools` holds that the server did not list. |
| `cleanupFailed` | `true` when the server's process tree could not all be ended; processes of it may still run. |
| `stderr` | Only for `stderr: true` and a `stdio` server that wrote something: `{text, truncated}`, see below. |

`handshakeFailed` is a JSON-RPC error or HTTP error status for
`initialize`, or an HTTP error status for an `sse` server's stream (step
`connect`); `protocolError` is an answer that is not MCP: no JSON-RPC
message, an `initialize` result without `protocolVersion`, a refused first
page of `tools/list`, an HTTP error status after the handshake, or an `sse`
endpoint elsewhere. A server without `tools/list` (JSON-RPC `-32601`) is
`ok` with no tools. The host edits `disabledTools` from `tools` and saves it
with `agentLibrary.save`; the check changes nothing.

What a server writes to its standard error is its own text and may quote any
value it was given, so the answer carries it only on request, and never a
log. `stderr.text` is the end of it, at most the last 8 KiB the server
wrote, starting at a full line, without terminal escape sequences or other
control characters, with each value of the server's variables and of the
host's `environment` replaced by `[redacted]` (a value shorter than 4 bytes
only where it stands as a whole word), then at most the last 8 lines that
are not blank, each at most 256 characters, 2 KiB in all; `truncated` says
something was left out. Values are replaced before anything is cut, so no
cut leaves part of one; a value the server read from anywhere else, such as
a file, is not known and not replaced.

`agentLibrary.serverProcesses {agentTools?}` lists the processes of this
machine whose command line starts a library `stdio` server, read through
the system's own interfaces (libproc and `sysctl` on macOS, `/proc` on
Linux, Tool Help and `NtQueryInformationProcess` on Windows; no other
program runs); another system is `agentLibrary.processesUnsupported`, and a
table that cannot be read `agentLibrary.processTableUnreadable`. A command
line starts a server when, compared word by word (each argument split at
whitespace, double quotes dropped, so `cmd /c "npx -y pkg"` and
`sh -c "npx -y pkg"` read like `npx -y pkg`), it ends with the server's
`args` and, before them, names the server's program by its file name (on
Windows ignoring case and a `PATHEXT` extension). A server without `args`
matches only a command line whose last word names its program. Of the
processes of one tree that start the same server only the topmost is
listed. The processes of a running check are never listed, nor is Core's
own process; the processes Core's own process started are listed like any
other, since a host that runs Core in its own process starts the agents'
CLIs, which start their servers. At most 256 processes; `truncated` says
there were more.

Each of `processes` is `{processID, startKey, startedAtMs?, servers,
descendants, parent?, agent?}`: `startKey` is the process's start as the
system keeps it, a decimal string that with `processID` names this process
alone; `servers` the names of the library servers it starts; `descendants`
how many processes it started, and they started; `parent` `{processID,
name?}`, `name` the file name of its program. `agent` `{pluginID, agentID,
session?}` names, when it can be told, the agent whose CLI started it: a
running session's CLI among the processes that started it gives that
agent and `session`; otherwise the nearest of them that runs a tool in
`agentTools` (at most 256 `{pluginID, agentID, path}`, the tool paths the
host resolved, each 1–4096 bytes, else `agents.invalidPayload`): its
program is the tool or the file the tool links to, or one of its first two
command-line words is or has the tool's file name.

`agentLibrary.endServerProcess {processID, startKey}` reads the table again
and ends the process with every process it started, after the host asked
the user. The process must still run (`agentLibrary.processGone`) and be one
`serverProcesses` lists or a descendant of one, and not Core's own process
(`agentLibrary.notServerProcess`); a `startKey` that is not a decimal
number is `agents.invalidPayload`. On macOS and Linux each is asked to end
(`SIGTERM`) and those still running after two seconds are killed
(`SIGKILL`); on Windows each is terminated. Core waits at most five seconds
until none runs (`agentLibrary.processEndTimedOut`); a process the system
does not let Core end, such as another account's, is
`agentLibrary.processEndRefused`. A process is signalled only while it is
still the process the ID and start name, so a later process that got the ID
is never ended. `ended` is how many were running when ending began.

#### Found items

`found` in `read` is what agents hold outside the library, so the host shows
each item once, whichever agents hold it: `{mcpServers, hooks, skills,
subagents, commands, rules, environment}`, each a list of groups in the order of their first copy, agents in catalog order
and each agent's items in the order its entry lists them.

| Category | A copy is found when | Grouped by | Two copies are the same when |
| --- | --- | --- | --- |
| `mcpServers` | the library has no server of its name that a `put` writes exactly as the copy is into its agent (`inLibrary: false`) | name | their transport, `command`, `args`, `url`, variables with their values (header names ignoring ASCII case), switch, `disabledTools` in any order and timeouts are |
| `hooks` | no library hook's `put` writes its `event`, `matcher` and `command` into its agent (`inLibrary: false`) | `event`, `matcher` (an empty one is none), `command` and `timeoutSeconds`, the event and matcher in the library's terms: the portable event and matcher a copy is (its `portable`), else its own | always: a group is one hook |
| `skills` | it is an entry of the agent's skills directory that is not a link into the library (`own` or `link`), or a skill the CLI installed itself (`providedSkills`) | name | their `SKILL.md` bytes are; a skill the CLI installed is compared by its description, and is never the same as a directory |
| `subagents`, `commands`, `rules` | it is not a library document Core wrote into its file as it is now (`inLibrary: false`) | name, each category apart | their files' bytes are; a document the CLI installed is compared by its description, and is never the same as a file |
| `environment` | the library holds no variable of its name with its value (`inLibrary: false`) | name | the plugin reported a value for both and the values are |

- A server group is `{name, copies, variants, inLibrary, importable,
  importFrom?, valuesMissing?, reason?}`, each copy `{agent, index, variant,
  differsFromLibrary?}`.
- A hook group is `{event, matcher?, command, timeoutSeconds?, copies,
  importable, reason?}`, each copy `{agent, index}`. The same hook in two
  CLIs that name its event differently is one group under the portable
  event, which the host saves into the library as it is.
- A skill group is `{name, copies, variants, inLibrary, importable,
  importFrom?, reason?}`, each copy `{agent, source, index, variant,
  differsFromLibrary?}`. The directory entries come before the skills CLIs
  installed.
- A document group is `{name, copies, variants, inLibrary, importable,
  importFrom?, reason?}`, each copy `{agent, index, variant}`; `index` is
  the copy's place in its agent's `items` of the category.
- A variable group is `{name, copies, variants, inLibrary, importable,
  importFrom?, valuesMissing?, reason?}`, each copy `{agent, index,
  variant, differsFromLibrary?}`; `index` is the copy's place in its agent's
  `environment`. A copy whose value the plugin did not report is the same
  as no other.
- `index` is the copy's place in its agent's `mcpServers` or `hooks`, or,
  by `source`, in its `skills.items` (`skills`) or `providedSkills`
  (`providedSkills`). `variant` numbers the distinct copies of a group from
  0 in the order they come, and `variants` counts them. Two copies that
  differ only in a value are two variants; no group carries a value.
- `inLibrary` says the library has an item of the group's name. Then every
  copy of a server, skill or variable has `differsFromLibrary`: always
  `true` for a server or a variable, since a copy the same as the library's
  is not found, and for a skill whether its `SKILL.md` differs from the
  library skill's. A document's copies have none: Core does not read a
  CLI's format, so the agent's state for the library document says how it
  stands.
- `importable` says whether the library can take the group in, and `reason`
  why not:

  | Category | How | `reason` |
  | --- | --- | --- |
  | `mcpServers` | `apply` `import` from the agent `importFrom`, whose copy is the first by the order `import` takes copies in | `agentLibrary.serverExists`, `agentLibrary.libraryFull`, or `agentLibrary.invalidLibrary` when that copy breaks a rule of the library |
  | `hooks` | the host adds the hook to the library in a `save` | `agentLibrary.libraryFull` |
  | `skills` | `importSkill {agent, name}` from `importFrom`, the first agent whose own directory holds it | `agentLibrary.skillExists` or `agentLibrary.skillNameTaken` (the library holds a skill, or another entry, of the name, ignoring ASCII case; see [Library skills](#library-skills)), `agentLibrary.notOwnSkill` when no copy is an agent's own directory, `agentLibrary.invalidSkillName` for a name a skill entering the library cannot have, or `agentLibrary.libraryFull` |
  | `subagents`, `commands`, `rules` | `apply` `import` from the agent `importFrom`, the first whose own file holds it | `agentLibrary.itemExists` (the library has a document of the category and name), `agentLibrary.notInAgent` when every copy is one a CLI installed, `agentLibrary.invalidLibrary` for a name a library document cannot have, or `agentLibrary.libraryFull` |
  | `environment` | `apply` `import` from the agent `importFrom`, whose copy is the first by the order `import` takes copies in | `agentLibrary.itemExists` (the library has a variable of the name) or `agentLibrary.libraryFull` |

  `valuesMissing: true` says the server or variable copy an import takes
  lacks a value.

#### Pasted servers

`parseServers` reads the MCP servers a text the user pasted describes and
saves nothing. `text` is at most 256 KiB (`agentLibrary.textTooLarge`). It
answers `{servers, problems}`: `servers` in the shape `save` takes, values
included, without `name` when the text gives none, and `problems`, what it
could not read.

The text is JSON, which may hold `//` and `/* */` comments and trailing
commas. A text that is not JSON is read once more between `{` and `}`, so a
pasted `"name": {…}` member reads too. Servers are found in the first of
these the text holds:

1. an object whose `mcpServers`, `servers`, `context_servers` or `mcp`
   member is an object of servers by name, or whose `mcp.servers` is;
2. one server: an object with `command`, `url`, `serverUrl`, `httpUrl` or
   `uri`, named by its `name` member when it has one;
3. an array some item of which is a server, each item named by its `name`;
4. an object some member of which is a server, each member a server by
   name.

| Field | Read from |
| --- | --- |
| `command`, `args` | `command` as a string, as an array of the command and its first arguments, or as `{path, args?, env?}`; then `args` |
| `url` | `url`, `serverUrl`, `httpUrl` or `uri` |
| `transport` | `type` or `transport`: `stdio` or `local`; `http`, `streamable-http`, `streamableHttp` or `streamable_http`; `sse`. Otherwise a command is `stdio`, a URL whose path ends in `/sse` is `sse` unless it came from `httpUrl`, and any other URL `http`. |
| `environment` | `env` or `environment`: an object of names and values |
| `headers` | `headers` or `http_headers` |
| `enabled` | `enabled`, or the opposite of `disabled` |
| `disabledTools` | `disabledTools`, `excludeTools` or `disabled_tools` |
| `startupTimeoutSeconds` | `startupTimeoutSeconds` or `startup_timeout_sec` |
| `callTimeoutSeconds` | `callTimeoutSeconds` or `tool_timeout_sec` |
| `note` | `note` or `description` |

A number or boolean where text belongs reads as its text; other members are
ignored. Each server is checked as `save` checks it. A problem is
`{reason, path?, field?, line?, column?}`, `path` being the JSON pointer of
the entry:

| `reason` | Meaning |
| --- | --- |
| `syntax`, `end` | The text is not JSON (`end`: it ends too early). `line` and `column`, from 1 and counting characters, say where in the text as pasted. Nothing else is read. |
| `noServers` | The text holds none of the shapes above. |
| `noCommandOrUrl` | The entry is not an object with a command or a URL. |
| `invalidName` | The entry's name breaks the rule for names. |
| `duplicateName` | An earlier entry has the name. |
| `invalidField` | The entry's `field`, named as the library names it (such as `args[2]`, `url` or `environment`), cannot be read or breaks a rule. |
| `tooMany` | The text holds more than 256 servers; only the first 256 are read. |

#### Instruction files

Lithe writes only its own block in an agent's instruction file; every other
line is the user's:

```markdown
The user's own text, kept as it is.

<!-- lithe:begin (written by Lithe from the agent library) -->
The agent's instructions.
<!-- lithe:end -->
```

- A line that, without its leading and trailing whitespace, starts with
  `<!-- lithe:begin` and ends with `-->` is a begin line, and one that
  starts with `<!-- lithe:end` and ends with `-->` an end line, whatever
  words come between. A block runs from a begin line to the first end line
  after it and holds the lines between them. A marker line in no block, an
  end line no begin line opened or a begin line no end line follows, is a
  stray.
- A write keeps every line outside the blocks byte for byte; only the blank
  lines next to the block become one blank line. The block stays where the
  first block is, and a new block goes after the user's text, one blank
  line apart. Every other block and every stray is removed. When the agent's
  instructions are empty, the block is removed and the user's text stays,
  an empty file when there is none.
- The block holds the agent's instructions with `\n` line breaks, or `\r\n`
  when the file has any `\r\n`. Each `<!-- lithe:` in them is written
  `<!-- lithe :`, so no line of the library's text begins or ends a block.
  Writing the same instructions again changes nothing.
- Core keeps in `state.json` the SHA-256 of the text it last put in each
  agent's block. A block that holds neither that text nor the agent's
  instructions was edited outside Lithe.
- A Core that predates blocks wrote the whole file and kept its digest. A
  file without a marker line whose bytes have that digest is Lithe's
  throughout, and the next write leaves only the block. Any other file
  without a block is the user's text, and the block goes after it without
  `replace`.
- Core reads at most 1 MiB of the file, and refuses a write or import that
  would make it larger with `agentLibrary.fileTooLarge`. A file that is not
  UTF-8 is never written (`agentLibrary.unreadable`).

`instructions.state` in `agentLibrary.read` says what the file holds:

| `state` | The file |
| --- | --- |
| `absent` | Nothing is at the path. |
| `noBlock` | Holds no block, and the agent's instructions are not empty or the file holds a stray. |
| `current` | Holds one block, with the agent's instructions, and no stray; or, while the agent's instructions are empty, neither a block nor a stray. |
| `stale` | Is not `current`, and each block holds what Lithe last wrote there or the agent's instructions: the library changed since, or the file holds a second block or a stray. Also a file of a Core that predates blocks that is Lithe's throughout. |
| `edited` | Holds a block with text Lithe did not write there. |
| `tooLarge` | Is larger than 1 MiB. |
| `unreadable` | Cannot be read, or is not UTF-8. |

The user's own text is the part of the file before the first block and the
part after it, each without the blank lines around it, joined by a blank
line, with `\n` line breaks; `ownLines` counts its lines, and is 0 for a file
that is Lithe's throughout.

Writing:

- `apply` of `{category: "instructions", op: "write", replace?}` writes the
  agent's block while the agent's `enabled` is true
  (`agentLibrary.instructionsOff`), and answers `changed: false` when the
  file already held it. An `edited` block is written over only with
  `replace: true` (`agentLibrary.otherInstructions`); its text then goes,
  kept only in the backup.
- After a `save`, Core writes the block the same way, without `replace`,
  for every agent the catalog has whose `enabled` is true, in catalog order.
  `instructions` is one `{agent, result, reason?}` per such agent, `result`
  being `written` (the file changed), `unchanged`, `skipped` or `failed`.
  `skipped` is a file left alone on purpose, `reason` being
  `agentLibrary.otherInstructions` (an `edited` block, which stays as it is),
  `agentLibrary.notGranted`, `agentLibrary.noInstructions` or
  `agentLibrary.instructionsOff` (a later save stopped the agent following
  first); `failed` is a write that failed, `reason` being its refusal code,
  such as `agentLibrary.unreadable`, `agentLibrary.fileTooLarge`,
  `agentLibrary.brokenLink`, `agentLibrary.writeFailed` or
  `agentLibrary.backupFailed`. One agent's outcome never stops the
  others, and the library stays saved. An agent whose `enabled` is false is
  not written, so turning it off leaves its block as it is.
- Each write follows links in the file's path to the file itself
  (`agentLibrary.brokenLink`), replaces the file the same way as a
  configuration file, and backs it up first like one
  (`agentLibrary.backupFailed`), the write over an `edited` block
  included. An agent without `instructions` is
  `agentLibrary.noInstructions`.

`apply` of `{category: "instructions", op: "import", id, name?, revision,
replace?}` moves the user's own text out of the agent's instruction file
into the library, so the library keeps one copy of it:

- `revision` is the library revision the host last read
  (`agentLibrary.revisionChanged`). With `name`, the text becomes a new set
  `id` named `name`, on, whose `agents` is this agent alone
  (`agentLibrary.setExists` when the library has a set `id`). Without
  `name`, it goes at the end of the set `id` (`agentLibrary.unknownItem`),
  after a blank line, unless the set's text already holds it; the set is
  switched on, and a set that lists agents lists this agent too. Either way
  the agent's `enabled` becomes true.
- An `id` that is missing or not like a hook's, a missing `revision` or a
  `name` that is not a name is `agentLibrary.invalidChange`; a library the
  import would make break a rule above is `agentLibrary.invalidLibrary`.
- The text of an `edited` block is not the user's own text and is not
  moved: the import needs `replace: true` (`agentLibrary.otherInstructions`),
  and that text then goes, kept only in the backup.
- Core backs the file up, makes it hold only the block with the agent's
  instructions from the new library, then saves the library. When the
  library cannot be saved, Core puts the file back and refuses with that
  failure.
- It answers `changed: false`, the same `revision` and empty
  `instructions` when nothing is at the path or the file holds no text of
  the user's. Otherwise it answers `changed: true`, the library's
  `revision` after the import, which stays the same when the set held the
  text already, and `instructions`: this agent, `written`, then every other
  agent that follows the library, as for a `save`, since the set may give
  them the text too.

A restore that puts the instruction file back also turns the agent's
`enabled` off, so the next save does not write the block into the restored
file again; see [Backups and restore](#backups-and-restore).

#### Configuration functions

`read` receives `{agentID, files: [{id, path, exists}], documents?,
content?}`, one item of `files` per declared file whose path resolves.
`path` may be a staged copy standing in for the file, with the same
extension; `exists` says whether anything is at `path`. A plugin that
declares `subagents`, `commands` or `rules` also receives `documents`: one
`{category, file, path}` per file Core listed in those directories, `file`
its name there and `path` where to read it, the file or a staged copy
standing in for it. With `content: true`, given with one document file,
the plugin also gives that file's document whole. It has 10 seconds and
answers exactly:

- `format: "litheAgentConfiguration"` and `version: 0`;
- `mcpServers`: at most 256 `{name, transport, command?, args?, url?,
  environment?, headers?, environmentNames?, headerNames?, enabled?,
  disabledTools?, startupTimeoutSeconds?, callTimeoutSeconds?, origin,
  provider?}`, the servers the files configure. `environment` and `headers`
  are at most 64 `{name, value?}` each, with the value the files hold; a
  plugin that does not report values gives the names alone in
  `environmentNames` and `headerNames` instead, never both lists for one
  kind. Names are ASCII letters, digits, `_` and `-`. A plugin that
  declares `environment` or `headers` in `configuration.mcpServers.fields`
  reports their values, otherwise a server the library put never reads as
  put. `enabled` is `false` for a server the CLI keeps switched off;
  `disabledTools` (at most 256) and the timeouts are as the files hold
  them. `origin` is `user` for the user's own configuration, which `edit`
  changes, or `agent` for what the CLI installed itself, such as through a
  CLI plugin, which `provider` (1–128 characters) names and Lithe only
  shows;
- `hooks`: at most 256 `{event, matcher?, command, timeoutSeconds?, origin,
  provider?}`, events and matchers in the CLI's own terms, never the
  portable ones;
- `hookEvents`: at most 64 distinct events the CLI runs hooks for; empty
  when the plugin does not say, and then every event is allowed;
- `skills`: at most 512 `{name, description?, provider?}`, skills the CLI
  installed itself outside the skills directory, `description` at most 1024
  characters;
- `environment`: at most 256 `{name, value?, origin, provider?}`, the
  variables the files give the processes the CLI starts, names as in the
  library; `value` as the files hold it, which a plugin that does not report
  values leaves out;
- `subagents`, `commands` and `rules`: at most 512 each `{file?, name,
  description?, body?, fields?, origin, provider?}`. Each of the user's own
  (`origin: user`) names the listed `file` that holds it; a file the plugin
  does not read as a document of the category is left out. What the CLI
  installed itself (`origin: agent`, named by `provider`) names no file.
  `name` is a name as in the library's rules above for names, `description`
  at most 1024 characters, or 8192 with `content`. With `content`, each of
  the user's own gives `body` (at most 128 KiB) and the `fields` the file
  holds, of its category's fields; without, none gives either;
- `targets`: `{mcpServers?, hooks?, environment?}`, the `id` of the declared
  file a change of each category goes to. A category without one is only
  shown.

Any other answer is `agentLibrary.invalidSnapshot`; a failed call is
`agentLibrary.readFailed`.

`edit` receives `{agentID, file: {id, staging, exists}, change}` for a
declared file, with `change` one of `{category: "mcpServers", op: "put",
server: {name, transport, command?, args?, url?, environment?, headers?,
enabled?, disabledTools?, startupTimeoutSeconds?, callTimeoutSeconds?}}`,
`{category: "mcpServers", op: "remove", name}`, `{category: "hooks", op:
"put", hook: {event, matcher?, command, timeoutSeconds?}}`, `{category:
"hooks", op: "remove", hook}`, `{category: "environment", op: "put",
variable: {name, value}}` and `{category: "environment", op: "remove",
name}`; or `{agentID, document: {category, file, staging, exists}, change}`
for a document file, with `change` `{category, op: "put", subagent |
command | rule: {name, description?, body, fields?}}`, the key the
category's singular. A document carries only the fields the agent keeps.
Its `put` makes the file hold exactly that document in the CLI's format,
keeping what else of the file the CLI keeps beside it; Core removes a
document file itself and never asks `edit` to. A hook's event and matcher are the CLI's
own, as `configuration.hooks` declares them for a portable hook; a hook
never carries its library name or description. A server carries only the fields its plugin
declares in `configuration.mcpServers.fields`, `environment` and `headers`
as `{name, value}` with every value, and `enabled` whenever the plugin
declares it. `put` makes the user's configuration hold exactly that server,
replacing a server of the same name, or that hook; `remove` takes the item
out. The backend never logs a value or puts one in an error. The
backend changes only the file at `staging`, empty when `exists` is false, in
the CLI's own format, keeping everything else the file holds, and answers
`{format: "litheAgentConfigurationEdit", version: 0, changed}` within 10
seconds. Any other answer is `agentLibrary.invalidEdit`; a failed call is
`agentLibrary.editFailed`. The backend never learns the file's own path from
`edit`.

#### Models and providers

An agent whose plugin declares `configuration.providers` shows the model
the CLI uses, the model providers it can reach, its profiles and who is
signed in, and lets the user change the operations the plugin declares.
The plugin may also list the models the agent offers, with the reasoning
efforts and speeds each takes; the user then picks among them and chooses
which of them Lithe's pickers show (see [Listed models](#listed-models)).
It may list presets of the providers its CLI can reach, for the user to add
([Provider presets](#provider-presets)), save a provider's request headers
([Request headers](#request-headers)), and, when the user asks, reach a
provider over the network to list the models it serves or test the
connection ([Probes](#probes)).
Core knows no CLI, model, provider, variable or file layout: every name
comes from the plugin, and the host draws the views. Without a list from
the plugin there is none: the host and Core keep no model names, provider
presets or addresses of their own.

| Command | Payload | Result |
| --- | --- | --- |
| `agentProviders.read` | `{agent?}` | `{agents}` |
| `agentProviders.apply` | `{agent, change}` | `{changed, replaced?}` |
| `agentProviders.restore` | `{agent, discardLaterChanges?, skipUnresolved?}` | `{restored, unfollowed, restoredCount?, skippedBackupIds?}` |
| `agentProviders.showModels` | `{agent, show?, hide?}` | `{changed}` |
| `agentProviders.readModelSettings` | `{agent}` | `{settings}` |
| `agentProviders.applyModelSettings` | `{agent, settings}` | `{changed, replaced?}` |
| `agentProviders.fetchModels` | `{agent, provider, key?, headers?}` | `{agent, result, models?}` |
| `agentProviders.testConnection` | `{agent, provider, key?, headers?}` | `{agent, result}` |

`restore` puts back every file of the agent Lithe changed, for any agent
that declares `configuration`, with or without `providers`; see
[Backups and restore](#backups-and-restore).

`read` answers one entry per agent that declares `providers`, in catalog
order, or only the agent `agent` names (`agentLibrary.unknownAgent`,
`agentLibrary.notGranted`, and `agentProviders.notDeclared` for an agent
without `providers`):

```json
{
  "agents": [{
    "agent": "dev.example.agents/alpha",
    "pluginID": "dev.example.agents",
    "agentID": "alpha",
    "displayName": "Alpha",
    "mayConfigure": true,
    "operations": ["addProvider", "updateProvider", "removeProvider", "setModel", "setProvider"],
    "listKeptBy": "cli",
    "editsHeaders": true,
    "probes": ["fetchModels", "testConnection"],
    "files": [{"id": "main", "path": "/home/user/.alpha/config.json", "exists": true}],
    "backup": {"savedAtMs": 1764633600000, "modifiedSince": false},
    "cliVersion": "1.4.0",
    "model": {"id": "model-a", "source": {"layer": "user", "file": "main", "path": "/home/user/.alpha/config.json"}},
    "provider": {"id": "gateway", "name": "Gateway", "source": {"layer": "environment", "variable": "ALPHA_PROVIDER"}},
    "providers": [
      {"id": "builtin", "name": "Built-in", "keySet": false, "builtIn": true, "saved": false, "origin": "configuration"},
      {"id": "gateway", "name": "Gateway", "baseUrl": "https://gateway.example.com/v1", "protocol": "responses",
       "keyVariable": "GATEWAY_KEY", "keySet": true, "headers": [{"name": "X-Team", "valueSet": true}],
       "headerNames": ["X-Team"], "enabled": true, "builtIn": false,
       "source": {"layer": "user", "file": "main", "path": "/home/user/.alpha/config.json"},
       "saved": false, "origin": "configuration"}
    ],
    "presets": [
      {"id": "vendor", "name": "Vendor", "description": "The models' own maker.", "kind": "vendor",
       "baseUrl": "https://api.vendor.example.com/v1", "protocol": "responses", "model": "vendor-large",
       "keyVariable": "VENDOR_API_KEY", "headerNames": ["X-Vendor-Project"], "keysUrl": "https://vendor.example.com/keys"},
      {"id": "on-device", "name": "On-device server", "kind": "local", "baseUrl": "http://127.0.0.1:11434/v1",
       "protocol": "chat", "keyOptional": true}
    ],
    "profiles": [{"name": "fast", "model": "model-b", "provider": "gateway"}],
    "profile": {"name": "fast", "source": {"layer": "user", "file": "main", "path": "/home/user/.alpha/config.json"}},
    "account": {"label": "Team plan"},
    "environmentNames": ["ALPHA_TIMEOUT"],
    "models": [
      {"id": "model-a", "name": "Model A", "provider": "builtin", "efforts": ["low", "medium", "high"],
       "defaultEffort": "medium", "speeds": ["standard", "fast"], "defaultSpeed": "standard",
       "contextWindow": 400000, "description": "The model for long tasks.", "shown": true},
      {"id": "model-b", "name": "Model B", "provider": "gateway", "efforts": ["low", "medium"],
       "speeds": ["standard"], "contextWindow": 128000, "shown": false}
    ],
    "efforts": [{"id": "low", "name": "Low"}, {"id": "medium", "name": "Medium"}, {"id": "high", "name": "High"}],
    "speeds": [{"id": "standard", "name": "Standard"}, {"id": "fast", "name": "Fast"}],
    "effort": {"id": "high", "source": {"layer": "user", "file": "main", "path": "/home/user/.alpha/config.json"}},
    "speed": {"id": "standard", "source": {"layer": "default"}},
    "modelMenu": ["model-a"],
    "targets": {"providers": "main", "model": "main", "provider": "main", "profile": "main", "modelMenu": "main"}
  }]
}
```

- An agent whose plugin is not granted `agents.configuration` gives only
  the fields up to `probes`, and is not read.
- `listKeptBy`, `editsHeaders` and `probes` are the manifest's:
  `editsHeaders` is `false` and `probes` empty when it declares none.
- The rest is what the plugin's `read` reported, after Core's checks: Core
  adds the resolved `path` to each `source` that names a declared `file`,
  and the current provider's `name` from `providers` when the plugin left
  it out. `files` lists the declared files Core resolved.
- `listKeptBy` is the manifest's, `cli` when it leaves it out. Each
  provider gains `saved` and `origin`: `origin: "configuration"` is a
  provider the plugin read from the CLI's configuration, `origin: "lithe"`
  one Lithe saved that the configuration does not use now (only with
  `listKeptBy: "lithe"`); `saved` is whether Lithe keeps it. `keySet` is
  always there. A provider the plugin reports with `headers` also has
  `headerNames`, the same names, so a host finds every provider's header
  names in one field.
- `presets` is always there, empty when the plugin lists none (see
  [Provider presets](#provider-presets)).
- `backup?: {savedAtMs, modifiedSince}` is there while Core keeps a backup
  of the agent's files (see [Backups and restore](#backups-and-restore)),
  whichever command changed them: when it was kept, in milliseconds since
  the epoch, and whether a file now differs from what Lithe last wrote. It
  is the same `backup` that `agentLibrary.read` gives the agent.
- `models` is always there, empty when the plugin lists none. Each listed
  model gains `shown`: whether Lithe's pickers show it (see
  [Listed models](#listed-models)). `efforts`, `speeds`, `effort`, `speed`
  and `modelMenu` are there when the plugin reports them.
- A failed read gives `readError` (`agentLibrary.backendUnavailable`,
  `agentProviders.readFailed` or `agentProviders.invalidSnapshot`) in place
  of the snapshot; the other agents still answer.

`apply` runs only for a request whose origin is the user
(`agentLibrary.userActionRequired`) and makes one `change`:

| `change` | Effect | Target |
| --- | --- | --- |
| `{op: "addProvider", provider, key?, headers?}` | adds a provider of a new `id` (`agentProviders.providerExists`), with the request headers `headers` gives | `providers` |
| `{op: "updateProvider", provider, key?, clearKey?, headers?}` | replaces the provider's `name`, `baseUrl`, `protocol`, `keyVariable` and, when given, `enabled`; a `key` replaces its key, `clearKey: true` removes it, neither keeps it; `headers` replaces its whole list of request headers, none keeps them | `providers` |
| `{op: "removeProvider", id}` | removes the provider | `providers` |
| `{op: "setProviderEnabled", id, enabled}` | turns the provider on or off (`agentProviders.noEnabledState` when its `enabled` was not reported) | `providers` |
| `{op: "setModel", model, effort?, speed?}` | sets the model the CLI uses; `effort` and `speed` set the reasoning effort and speed with it, for an agent that also declares `setEffort` and `setSpeed` (`agentProviders.unsupportedOperation` otherwise) | `model` |
| `{op: "setEffort", effort}` | sets the reasoning effort the CLI uses | `model` |
| `{op: "setSpeed", speed}` | sets the speed the CLI uses, such as a fast mode | `model` |
| `{op: "setProvider", id}` | sets the provider the CLI uses | `provider` |
| `{op: "setProfile", name}` | sets the profile the CLI uses (`agentProviders.unknownProfile`) | `profile` |

A host can include `providerId` on `agentProviders.apply`'s `setModel`.
Core checks both declared operations and sends the plugin separate
`setProvider` and `setModel` edits on one staged file, without the host-only
field. Different target files are refused (`agentProviders.unsupportedOperation`).
Core commits only after a re-read confirms both values.

`setModelMenu` is a change only Core makes, when the models Lithe shows
change (see [Listed models](#listed-models)); `apply` refuses it as
`agentProviders.invalidChange`. So is `setProviderModels`
(`{op: "setProviderModels", id, models}`), which Core makes when the user
activates global models or switches providers with a separate catalog (see
[Global models](#global-models)).

`provider` in a change is `{id, name, baseUrl?, protocol?, keyVariable?,
enabled?, model?}`; the provider's query parameters, and its headers when
the change has no `headers`, stay as the plugin keeps them. `headers` is
only for an agent that declares `editsHeaders` (see
[Request headers](#request-headers)). With `listKeptBy: "lithe"` it is `{id, name,
baseUrl, protocol?, model?}`: `baseUrl` is required, `model` is the model
to use with the provider, and `keyVariable` and `enabled` are refused;
elsewhere `model` is refused.

A `key` is the provider's key value, **write-only**: 1–1024 bytes (well
under the 2560 bytes a Windows Credential Manager item holds) without a
control character or line break. Core hands it in memory to the plugin's
`edit` and nowhere else: no answer, log, event, error message or debug
output of Core carries it, and no answer reads it back; `keySet` says only
whether there is one. Core checks, in this order:

1. The agent declares `providers` (`agentProviders.notDeclared`); `op` is
   one of the operations above (`agentProviders.invalidChange`) and one the
   manifest lists (`agentProviders.unsupportedOperation`).
2. The change has exactly the fields its `op` takes, each following the
   rules of the snapshot below (`agentProviders.invalidChange`); a
   `baseUrl` that is not an allowed endpoint is
   `agentProviders.invalidEndpoint`; a `key` that breaks the rule above is
   `agentProviders.invalidKey`; `key` with `clearKey: true` is
   `agentProviders.invalidChange`. `headers` from an agent that does not
   declare `editsHeaders` is `agentProviders.unsupportedOperation`, and
   headers that break the rules of [Request headers](#request-headers) are
   `agentProviders.invalidHeaders`.
3. Core calls `read`. `updateProvider`, `removeProvider`,
   `setProviderEnabled` and `setProvider` name a provider the agent has
   (`agentProviders.unknownProvider`); the first three refuse a `builtIn`
   one (`agentProviders.builtInProvider`). `setModel`, `setEffort`,
   `setSpeed`, `setProvider` and `setProfile` refuse a current value whose
   `source.layer` is `environment` (`agentProviders.overridden`): the file
   would change and the CLI would still use the variable. `setModel`,
   `setEffort` and `setSpeed` follow the plugin's list of models (see
   [Listed models](#listed-models)). A header without a value names a
   header the provider has (`agentProviders.unknownHeader`; a new provider
   has none). With `listKeptBy: "lithe"`, the
   provider changes check the saved list instead, as
   [Providers Lithe keeps](#providers-lithe-keeps) describes.
4. The snapshot's `targets` names the file for the change
   (`agentProviders.noTarget`). The file changes through a staged copy
   exactly like a server or hook: Core calls `edit` on the copy, reads the
   copy back with `read` (or, when `edit` reports no change, a fresh copy of
   the file), and the change must show there
   (`agentProviders.editNotApplied`; a `key` shows as `keySet: true`,
   `clearKey` as `keySet: false`, an effort or speed as `effort` or `speed`
   in use, `headers` as the same header names, case ignored, each header
   given a value with `valueSet: true` when the plugin reports `headers`);
   the file is replaced only if it still
   holds the bytes Core copied (`agentLibrary.fileChanged`), with the same
   `agentLibrary.brokenLink`, `agentLibrary.fileTooLarge`,
   `agentLibrary.unreadable` and `agentLibrary.writeFailed` refusals.
5. Before replacing the file, Core backs it up
   ([Backups and restore](#backups-and-restore)); when it cannot, the file
   is not changed (`agentProviders.backupFailed`).

`apply` answers `changed: false` when the file already held the change,
which the read of the file confirms.
When Core replaced an effort or speed along with a model (see
[Listed models](#listed-models)), the answer also has
`replaced: {effort?, speed?}`, each `{from, to}`: the ID in use before and
the new model's default Core wrote in its place, as the CLI writes them
(their names are in `efforts` and `speeds`). Without a replacement there is
no `replaced`. The host tells the user what changed with the model from
it, without working it out itself.

```json
{"changed": true, "replaced": {"effort": {"from": "high", "to": "low"}}}
```

##### Listed models

A plugin lists the models an agent offers in its `read` answer: `models`,
with the `efforts` and `speeds` the CLI offers (see
[Provider functions](#provider-functions)). Core keeps no model list of its
own; an agent whose plugin lists none has an empty `models`, nothing to
show or hide, and Core checks a `setModel` only for its form.

**Picking.** With a list, the model, effort and speed a change sets must be
listed: a `setModel` model the plugin does not list is
`agentProviders.unknownModel`, and an effort or speed the agent does not
offer in `efforts` or `speeds` is `agentProviders.unknownEffort` or
`agentProviders.unknownSpeed`. When the plugin lists the model in use after
the change, the effort and speed the change sets must be ones that model
takes; a model that lists no efforts (or speeds) takes none, and Core
refuses a `setEffort` (or `setSpeed`) for it. A `setModel` must also leave
an effort and speed the new model takes, so Core checks the ones it keeps
against the new model too:

- **Replaced with the new model's default.** When the change leaves out
  `effort` (or `speed`) and the one in use is not among those the new
  model lists, Core puts the new model's `defaultEffort` (or
  `defaultSpeed`) in its place, in the same change: the plugin's `edit`
  receives `{op: "setModel", model, effort}` exactly as if the host had
  sent the effort, the re-read copy must show it, and the answer lists it
  in `replaced` (see above). Core does so only when the agent declares
  `setEffort` (or `setSpeed`), the plugin lists the new model with levels
  of that kind and a default among them, and the value in use comes from
  neither the `default` nor the `environment` layer.
- **Not checked.** A value whose `source.layer` is `default` follows the
  model: Core writes nothing for it, and the CLI uses the new model's own
  default. Nor is a kind the new model lists none of: the model takes
  none, and the value in use stays as it is.
- **Refused.** A kept value the new model does not take and Core cannot
  replace: one an environment variable sets (writing the file would not
  change what the CLI uses), one of a kind whose change (`setEffort` or
  `setSpeed`) the agent does not declare, or one the new model names no
  default for.
- **As given.** An `effort` or `speed` the change gives is used as given
  and never replaced; one the new model does not take is refused.

Every refusal of a combination, above and in these points, is
`agentProviders.unsupportedCombination` and happens before the plugin is
called.

**Showing.** Core keeps, for each agent, the listed models the user hid in
Lithe's pickers, in `models.json` in the library directory (owner-only,
no secrets): the IDs in the order they were hidden. `read` gives each
listed model `shown`. A listed model the user has not hidden is shown, so
every model is shown at first and a model the plugin adds later is shown.
A hidden model the plugin stops listing is no longer in `models`, but its
record is kept, and the model is hidden again when the plugin lists it
again. An agent keeps at most 1024 records; a change that would keep more
drops the oldest records of models the plugin no longer lists.

`agentProviders.showModels {agent, show?, hide?, hideBuiltin?}` runs only
for a request whose origin is the user (`agentLibrary.userActionRequired`).
`show` and `hide` are each at most 512 distinct model IDs, no ID in both
(`agentProviders.invalidChange`), each a model the plugin lists
(`agentProviders.unknownModel`); with `hideBuiltin`, which hides (`true`)
or shows (`false`) the agent's listed models as a whole and gives `read`
`hideBuiltinModels: true` while they are hidden, they may both be empty,
and otherwise at least one is given. The models activated from Lithe's
global list (see [Global models](#global-models)) are not switched here. Core checks them against the models
the plugin listed when Core last read the agent, and reads the agent when
it has not yet. It answers `{changed}`, `false` when every model already
was as asked.

The switches change Lithe's pickers. A plugin that declares
`setModelMenu` also has the CLI's own model menu follow them: Core reads
the agent, saves the switches, and when the shown models differ from the
snapshot's `modelMenu`, calls `edit` with `{op: "setModelMenu", models}`,
the shown models in the order the plugin lists them (possibly none), on a
staged copy of the file `targets.modelMenu` names
(`agentProviders.noTarget` without one), backed up first like any change.
The re-read copy must report exactly those models as `modelMenu`
(`agentProviders.editNotApplied`). When the edit fails, Core puts the
switches back and answers the edit's refusal. A plugin without
`setModelMenu` leaves the CLI's menu as it is.

**Settings as one group.** `agentProviders.readModelSettings {agent}`
answers `{settings: {hidden, model?, effort?, speed?}}`: every record of
the agent's hidden models, including models the plugin no longer lists,
and the model, effort and speed in use, as the plugin read them now.
`agentProviders.applyModelSettings {agent, settings}`, only for a request
whose origin is the user, takes the same shape back: `hidden` is required
(at most 1024 distinct model IDs, which need not be listed now), the
others optional. Core reads the agent and turns each of `model`, `effort`
and `speed` that differs from the one in use into changes: one `setModel`
carrying the effort and speed that change with it, or else a `setEffort`
and a `setSpeed`. An `effort` or `speed` the settings give is the user's
even when it is the one in use and so no change carries it: Core never
replaces it with the new model's default, and refuses a new model that
does not take it. One the settings leave out stays as it is, except that a
`setModel` replaces it with the new model's default as `apply` does. Core
checks every change as `apply` would before making the first, so a refused
one changes nothing; then it makes them, replaces the hidden records with
`hidden` and has the CLI's menu follow as above. It answers
`{changed, replaced?}`, `replaced` as `apply` gives it. A malformed
`settings` is `agentProviders.invalidChange`, and a payload without
`hidden` is `agents.invalidPayload`.

```json
{
  "agent": "dev.example.agents/alpha",
  "settings": {"hidden": ["model-b"], "model": "model-a", "effort": "high", "speed": "standard"}
}
```

##### Providers Lithe keeps

Some CLIs keep one custom endpoint in their configuration, not a list. A
plugin for such a CLI declares `listKeptBy: "lithe"`, and Core keeps the
providers the user saved for each agent: `{id, name, baseUrl, protocol?,
model?}` and whether the plugin keeps a key for it, in
`saved-providers.json` in the library directory, owner-only (`0600`), never
with a key. The plugin keeps each key in its own credentials, with
[`lithe/host/credentials/set|get|delete`](#host-services) under the
`credentials.store` permission, by a key name it derives from the provider
ID.

- `read` lists the providers the configuration holds, as the plugin read
  them; the custom provider in use takes the `id` and `name` of the saved
  provider with the same `baseUrl`, and `provider` names that saved
  provider. The saved providers not in use follow with
  `origin: "lithe"`, their `keySet` being what Core recorded. What is in
  use is always what the plugin read back from the configuration.
- `addProvider` refuses an `id` the agent or the saved list already has
  (`agentProviders.providerExists`) and a `baseUrl` another saved provider
  has (`agentProviders.endpointExists`). `updateProvider` and
  `removeProvider` name a saved provider (`agentProviders.unknownProvider`,
  or `agentProviders.builtInProvider` for a built-in one), `updateProvider`
  refuses another saved provider's `baseUrl`
  (`agentProviders.endpointExists`), and `removeProvider` refuses the
  provider in use (`agentProviders.activeProvider`); switch first.
- Core stages the list and calls the plugin's `edit` for `addProvider`
  with a `key`, `updateProvider` with a `key`, `clearKey` or of the provider
  in use, `removeProvider`, and `setProvider`. Core commits the list only after
  the command and its read-back checks succeed. A change with nothing for the plugin changes only
  the list, and `apply` answers `changed: true`.
- `edit`'s `change` then carries more than the host gave: `updateProvider`
  has `active`, whether the provider is in use (the plugin then writes it
  into the configuration too); `setProvider` of a saved provider has
  `provider: {id, name, baseUrl, protocol?, model?, models?}`, which the plugin
  writes with the key it keeps, or without a key when it keeps none (then
  `read` says `keySet: false`; this is not an error). `setProvider` of a
  built-in provider has no `provider`: the plugin removes the endpoint and
  key it wrote, and nothing else. `removeProvider` deletes the key the
  plugin keeps. A plugin that stores a key and changes no file answers
  `changed: false`; for a provider not in use the configuration has nothing
  to show, so Core looks for no change there.

##### Provider presets

A plugin may list `presets` in its `read` answer: the providers its CLI can
reach that the plugin knows, for the host to offer when the user adds a
provider. Core keeps no preset and no address of its own: without a list
from the plugin, `presets` is empty and the host offers only a provider the
user describes.

A preset is `{id, name, description?, kind?, baseUrl?, protocol?, wire?, model?,
keyVariable?, keyOptional?, headerNames?, keysUrl?}`; at most 128, IDs
unique:

- `id` follows the provider ID rule; the host offers it as the new
  provider's `id`, which the user may change. `name` follows the display
  name rule and `description`, one line about the provider, is at most 1024
  characters without NUL.
- `kind` is `vendor` (the models' own maker), `relay` (a service that
  resells the models of many makers) or `local` (a server on the user's
  machine); the host may group presets by it.
- `baseUrl` follows the endpoint rule; a preset without one is a provider
  reached at the user's own address, which the host asks for.
- `protocol` is the wire protocol as the CLI names it, `wire` is the optional
  Lithe base wire protocol (`chatCompletions`, `responses`,
  `anthropicMessages`, or `geminiGenerateContent`) that maps the preset to
  Lithe's global provider list (`aiProviders.*`), and `model` is the model to
  use with the provider.
- `keyVariable` is where the CLI reads the key from, by the environment
  variable name rule. With `listKeptBy: "lithe"` a provider names none, so
  a preset that names one is refused.
- `keyOptional: true` marks a provider that takes no key or an optional
  one, such as a local server.
- `headerNames` are at most 16 optional request headers the vendor
  documents, by the rules of [Request headers](#request-headers), unique
  ignoring ASCII case; the user types their values.
- `keysUrl` is the page where the user makes a key, by the endpoint rule;
  the host opens it in the browser only on the user's click.

A preset that breaks a rule makes the answer `agentProviders.invalidSnapshot`.

##### Agent-specific settings

A plugin may declare up to 32 agent-specific `settings` in its `read` answer
so the host can render CLI-specific controls on the Agents page without
branching on agent IDs. Each entry is
`{id, label, description?, kind, value?, options?, source?, editable?}`:

- `id` follows the provider ID rule and is unique within `settings`. `label`
  follows the display name rule; `description` is at most 1024 characters
  without NUL.
- `kind` is `toggle` (`value` is `"true"` or `"false"`, no `options`),
  `select` (1–64 `options` `{id, name?}` with unique token IDs; `value` is
  empty or one of `options[].id`), or `text` (`value` is at most 256
  characters without control characters, no `options`). Settings never carry
  secrets.
- `source` uses the same layer/file/profile/variable rules as `model`; an
  `environment` source is read-only (`agentProviders.overridden` on edit).
- `editable` defaults to `true`. When the manifest lists `"setSetting"` in
  `operations`, `agentProviders.apply` accepts `{op: "setSetting", id, value}`,
  validates it against the declared setting, and sends it to `edit` on
  `targets.settings` (falling back to `targets.model`). Unknown IDs are
  refused with `agentProviders.unknownSetting`.

The host adds a provider from a preset with an ordinary `addProvider`: the
preset's `id`, `name`, `baseUrl`, `protocol` and `keyVariable` (with
`listKeptBy: "lithe"`, `model` too) as the user confirmed them, the `key`
the user typed and, for an agent that declares `editsHeaders`, the headers
the user filled in. Core records no link between a provider and a preset;
the change follows every rule of `apply`. Elsewhere the host may set the
preset's `model` with `setModel` once the provider is in use.

##### Global models

Lithe keeps one list of custom providers for every agent
(`aiProviders.*`). An agent offers none of their models until the user
activates them for it; its model picker then lists the agent's own models
and the global models activated for it. Added within `agents` 0.

A global provider reaches an agent over a wire protocol the agent has a
preset for: a preset whose `wire` is one the provider serves (see
[Provider presets](#provider-presets)). A model pinned to one protocol is
reached only over it; any other over the provider's primary protocol, then
those of its other endpoints, in that order.

Core keeps the activated models of each agent in its `models.json` in the
library directory (owner-only, no secrets), as `"<providerId>/<modelId>"`
in the order they were activated; `read` gives them as
`activeGlobalModels`, always there and empty at first. An agent keeps at
most 1024. A global provider or model the list no longer has stays
activated until the user deactivates it; the host shows only those the
list still has. An old `hiddenGlobal` exclusion list is ignored, not activated.
A plan requires a live, enabled provider that still lists the model and
that matches the captured provider or its retained entry.

`agentProviders.activateGlobalModels {agent, providerId, activate?,
deactivate?, key?}` runs only for a request whose origin is the user
(`agentLibrary.userActionRequired`). `activate` and `deactivate` are each
at most 512 distinct model IDs of the global provider `providerId`,
together at least one and no ID in both (`agentProviders.invalidChange`).
Activating needs a provider the list has, enabled
(`agentProviders.invalidChange`), and models it lists
(`agentProviders.unknownModel`); deactivating works also once the provider
or model is gone. `key` is the global provider's key, write-only like any
`key`, for the CLI's entry of the provider. It answers `{changed}`, `false`
when every model already was as asked.

Where the CLI keeps the list of providers and the plugin declares
`setProviderModels`, the CLI's own entry of the global provider, under the
global provider's `id`, follows the activated models, so the CLI's own
model switch offers them too. Core reads the agent and:

- picks the protocol: the entry's own when the provider still serves it
  and the agent has a preset for it, else the first the provider serves
  that the agent has a preset for (`agentProviders.incompatibleProtocol`
  when there is none and a model is activated);
- with at least one activated model the protocol reaches, adds the entry
  with `addProvider`, or updates it with `updateProvider` when its name,
  endpoint, protocol or key variable differ, it is turned off or a `key` is
  given, from the preset's `protocol` and `keyVariable` and the provider's
  endpoint for the protocol;
- calls `edit` with `{op: "setProviderModels", id, models}`, the activated
  models the protocol reaches in the order they were activated, each
  `{id, name?, contextWindow?}` as the global list has it, and the model
  the CLI uses with the entry when the entry lists it. The re-read copy
  must report exactly those IDs as the entry's `models`
  (`agentProviders.editNotApplied`).

A model pinned to another protocol stays activated in Lithe only. Clearing
activation keeps the entry and writes an empty list unless retaining the
listed current model. Without `setProviderModels`, activation is local to Lithe.

**Separate CLI catalog.** A CLI-kept list may use `targets.modelCatalog`
for `setProviderModels` instead of `targets.providers`. When explicitly
set and different from `targets.provider`, each edit still changes only its
own staged file. After writing a nonempty list for the selected provider,
Core repeats `setProvider` to bind the catalog. After switching to a custom
entry with listed models (including a combined provider/model switch),
Core calls `setProviderModels` to refresh the selected view. Preserve other
entries' caches. A plain switch rebuilds stale lists from matching activations
when possible; unmanaged lists keep their IDs. Follow-ups do not recurse.
Both operations must be declared or Core refuses the required follow-up
with `agentProviders.unsupportedOperation`.

**Lithe-kept list.** With `listKeptBy: "lithe"`, declaring `setProviderModels`
opts into a projection, not a separate edit operation. For a matching saved
global entry Core derives `models` from activations for its wire on read
(inactive entries) and switch. It ignores legacy lists in `saved-providers.json`
and drops them on rewrite. Only plugin-bound changes may carry
`provider.models` (up to 512 IDs, not model objects); omission leaves the
list alone, `[]` clears it. Inactive activation does not edit the CLI.
When the active list differs, Core sends `updateProvider` with `active: true`,
preserving the live model rather than replaying a saved default. A listed
current model still available on that wire can remain without reactivation.
On switch or active update, report the exact ID set on the current provider
in `read`, or Core refuses with `agentProviders.editNotApplied`.

Core commits saved definitions and activation last. On failure it attempts
to reverse this command's file writes and backup records in reverse order;
it does not overwrite an intervening edit (`agentLibrary.fileChanged`).
This does not undo external plugin side effects. Older Core versions may
reject `targets.modelCatalog` as `agentProviders.invalidSnapshot` or refuse
this Lithe declaration; omit these opt-ins when targeting those hosts.

`agentProviders.useGlobalModel {agent, providerId, modelId, key?}`, only
for a request whose origin is the user, has the agent use one model of an
enabled global provider. Core reads the agent, picks the first protocol
the model is reached over that the agent has a preset for
(`agentProviders.incompatibleProtocol` with none), and through `edit`:

- adds the provider with `addProvider`, or updates it with
  `updateProvider` when it differs or a `key` is given; with
  `listKeptBy: "lithe"`, `model` is the model;
- where the CLI keeps the list of providers and the plugin declares
  `setProviderModels`, writes the entry's models as above, with this one
  among them;
- sets the provider with `setProvider` when the plugin declares it and the
  provider is not in use, and the model with `setModel` when the plugin
  declares it, a model the plugin need not list.

The agent's entry of the provider is the one under the global provider's
ID unless `aiProviders.save` with `previousId` migrated its activations.
`read` then gives `globalEntries`, mapping renamed global IDs to retained
agent IDs. Equal endpoints do not establish identity: distinct IDs stay
separate, or are refused before writing (`agentProviders.endpointExists`
for a conflicting saved provider). The entry keeps the ID it has and the
key the agent's plugin keeps for it; `providerId` in the answer is always
the global provider's.

Activation and selection serialize per agent. Both refuse overflow before
writing (`agentProviders.invalidChange`): 1024 activations per agent and
512 models per CLI entry, including the current model retained in it.

Core checks every change the selection makes against the agent's read
before it makes the first: the model or provider an environment variable
sets (`agentProviders.overridden`), a change the plugin does not declare
(`agentProviders.unsupportedOperation`) and every change the snapshot
rules out refuse the request with the configuration as it was. It
answers success only once the agent reports the entry in use with the
model (`agentProviders.editNotApplied`), which a plugin may reach with
one change or several.

It activates the model for the agent and answers `{changed, replaced?,
providerId, modelId, wire, baseUrl, protocol?}`: `wire` is the protocol
picked, `baseUrl` the endpoint and `protocol` the CLI's name for it.

##### Request headers

Some providers take request headers besides the key, such as an
organization or a project. A plugin reports a provider's headers in its
`read` answer either as `headerNames`, names only, or as `headers`: at most
64 `{name, valueSet?, variable?}`, where `valueSet` (default `false`) is
whether the configuration holds a value for the header and `variable`
names the environment variable the CLI reads the value from. A provider
has one of the two fields, never both. A header value is never reported:
like a key it is write-only.

A plugin whose `edit` saves headers declares `editsHeaders: true` (only
with `listKeptBy: "cli"`: Lithe keeps no header values for a provider it
saves). Then `addProvider` and `updateProvider` may carry `headers`, the
provider's whole list of headers after the change, each `{name, value?}`,
the shape the library takes for an MCP server's variables:

- a header with `value` takes it;
- a header without `value` keeps the value the provider has for that name,
  ASCII case ignored (`agentProviders.unknownHeader` when it has none; a new
  provider has none);
- a header left out is removed, and `headers: []` removes them all; a
  change without `headers` keeps them all.

A `valueSet` in a header is accepted and ignored, so the host can send back
what it read. Headers are at most 64, each name follows the header name
rule, is unique ignoring ASCII case and is none of the headers an HTTP
client sets itself (`Host`, `Connection`, `Content-Length`,
`Transfer-Encoding`, `Proxy-Authorization`, `Proxy-Connection`, `Upgrade`,
`Trailer`, `TE`), and each value is 1–8192 bytes without a control
character or line break; other headers are `agentProviders.invalidHeaders`.
The same names, case ignored, are refused in a snapshot's `headers`,
`headerNames` and a preset's `headerNames`.

Core hands header values in memory to the plugin's `edit` and `probe` and
nowhere else: no answer, refusal, log, event or debug output carries one.
The re-read copy must show the headers: the same names, case ignored, and,
from a plugin that reports `headers`, `valueSet: true` for each header the
change gave a value (`agentProviders.editNotApplied`).

##### Probes

When the user asks, Lithe reaches a provider over the network through the
agent's plugin: it lists the models the provider serves
(`agentProviders.fetchModels`) or sends it the smallest request of its
protocol to test the endpoint, key and model
(`agentProviders.testConnection`). The plugin's `probe` function makes the
request, not Core: the key is in the CLI's configuration or the plugin's
own credentials and Core never reads it back, and only the plugin knows the
wire protocol, its paths, how the key is sent and what the answer looks
like. Nothing probes in the background, on a timer or when a view opens:
each probe is one request the user started, and a probe changes nothing.

Both commands take `{agent, provider, key?, headers?}`:

- `provider` is `{id?, baseUrl?, protocol?, keyVariable?, model?}`: a
  provider the agent has, by `id`, with any field the user changed, or a
  provider the user is adding, by its fields and the `id` it will have.
  Core fills each field left out from the provider the agent has: with
  `listKeptBy: "lithe"` a saved provider of that `id` first, then one the
  configuration holds. `model` is the model a connection test asks for.
- `key` is a key the user typed, by the rule of a change's `key`; without
  it the plugin uses the key it finds for the provider.
- `headers` replace the provider's headers for this request, by the rules
  of [Request headers](#request-headers): a header without a value takes
  the provider's value. Without `headers` the plugin sends the provider's
  own.

Core checks, in this order, and calls the plugin only when every check
passes:

1. The request's origin is the user (`agentLibrary.userActionRequired`);
   the payload has exactly these fields (`agents.invalidPayload`, whose
   message quotes nothing of the payload); the agent declares
   `configuration` and its plugin is granted (`agentLibrary.unknownAgent`,
   `agentLibrary.notGranted`).
2. The agent declares `providers` (`agentProviders.notDeclared`), a `probe`
   function and this probe in `probes` (`agentProviders.unsupportedProbe`).
3. Each field follows the snapshot rules (`agentProviders.invalidProbe`);
   a `baseUrl` that is not an allowed endpoint is
   `agentProviders.invalidEndpoint`, a bad `key`
   `agentProviders.invalidKey`, bad headers `agentProviders.invalidHeaders`.
4. Core reads the agent, with that read's own refusals. An `id` the agent
   does not have, without a `baseUrl`, is `agentProviders.unknownProvider`;
   a provider left without an endpoint is `agentProviders.noEndpoint`; a
   header without a value the provider does not have is
   `agentProviders.unknownHeader`.
5. Core calls `probe` and waits at most 30 seconds. A failed call is
   `agentProviders.probeFailed`, and an answer that breaks the rules of
   [Provider functions](#provider-functions) is
   `agentProviders.invalidProbeAnswer`.

The answer is the plugin's `result` and, for `fetchModels` that went `ok`,
its `models`:

```json
{
  "agent": "dev.example.agents/alpha",
  "result": {"category": "ok", "status": 200, "durationMs": 182},
  "models": [{"id": "model-a", "name": "Model A", "contextWindow": 400000}, {"id": "model-b"}]
}
```

```json
{
  "agent": "dev.example.agents/alpha",
  "result": {"category": "unauthorized", "status": 401, "code": "invalid_api_key", "durationMs": 95, "model": "model-b"}
}
```

A failed connection is a `result`, not a refusal. `result` carries no text:
the host shows a message of its own for each `category`, with `status`,
`code` and `durationMs`, so no server message, which may quote a key,
reaches the host. Core keeps no fetched model; they are not the agent's
listed `models`, and where the plugin lists models, a `setModel` takes only
those it lists (see [Listed models](#listed-models)).

Core logs `agent.providers.probe_finished` with the plugin, agent, probe,
category, status, number of models, whether the request carried fields of
its own, and the duration, and `agent.providers.probe_failed` with the
refusal code and the call's failure code; never an endpoint, model, header
or key.

##### Provider functions

`providers.read` receives `{agentID, files: [{id, path, exists}]}`, like the
configuration `read`, and answers within 10 seconds exactly:

- `format: "litheAgentProviders"` and `version: 0`;
- `cliVersion?`, the CLI's version as it names it;
- `model?`: `{id, source?}`, the model in use;
- `provider?`: `{id, name?, source?}`, the provider in use;
- `providers`: at most 64 `{id, name, baseUrl?, protocol?, keyVariable?,
  keySet?, model?, headerNames?, headers?, queryParameterNames?, enabled?,
  builtIn?, source?}`, IDs unique. `keyVariable` is the environment variable the key
  is read from; `keySet` (default `false`) is whether the configuration
  holds a key value for the provider, the value itself never reported;
  `model` is the model the configuration pairs with the provider;
  `headerNames` and `queryParameterNames` are at most 64 names each;
  `headers` is at most 64 `{name, valueSet?, variable?}` in place of
  `headerNames` (see [Request headers](#request-headers)).
  `enabled` is left out when the CLI has no on/off switch; `builtIn` marks a
  provider built into the CLI, which is shown and never changed;
  `models?` (added within `agents` 0) is at most 512 model IDs the
  provider's entry lists, reported by a plugin that declares
  `setProviderModels`;
- `profiles`: at most 64 `{name, model?, provider?, source?}`, names unique;
- `profile?`: `{name, source?}`, the profile in use;
- `account?`: `{label}`, who is signed in as the plugin labels it;
- `environmentNames`: at most 64 names of other environment variables the
  CLI reads;
- `models`: at most 512 `{id, name?, provider?, efforts?, defaultEffort?,
  speeds?, defaultSpeed?, contextWindow?, description?}`, the models the
  agent offers, IDs unique; empty when the plugin lists none. `id` is the
  model as the CLI names it. `provider` is the `id` of an entry of
  `providers` that serves it. `efforts` and `speeds` are the IDs of the
  agent's `efforts` and `speeds` the model takes, each once, and none when
  it takes no such setting; `defaultEffort` and `defaultSpeed` are among
  them, the ones the CLI uses with the model when none is set.
  `contextWindow` is how many tokens a prompt may hold, 1–1000000000.
  `description` is at most 1024 characters without NUL. List the CLI's
  normal speed among a model's `speeds` when the model runs at it;
- `efforts`: at most 16 `{id, name?}`, the reasoning efforts the CLI
  offers, lowest first, IDs unique;
- `speeds`: at most 16 `{id, name?}`, the speeds the CLI offers, such as
  a normal speed and a fast mode, IDs unique;
- `effort?` and `speed?`: `{id, source?}`, the effort and speed in use;
- `presets?`: at most 128 providers the user can add (see
  [Provider presets](#provider-presets));
- `modelMenu?`: the IDs of the listed models the CLI's own model menu
  shows now, each once. A plugin that declares `setModelMenu` reports it,
  every listed model when the CLI's configuration keeps no menu of its
  own;
- `targets`: `{providers?, model?, provider?, profile?, modelMenu?, settings?, modelCatalog?}`, the
  declared file `id` each kind of change goes to: `setModel`, `setEffort`
  and `setSpeed` go to `model`; `setProviderModels` goes to `modelCatalog`
  if present, otherwise `providers`.

A `source` is `{layer, file?, path?, variable?, profile?}`: `layer` is
`user`, `profile`, `default` or `environment`; `file` is a declared file's
`id` and `path` an absolute path of at most 4096 bytes the plugin found
itself, never both; `variable` names the variable of the `environment`
layer and `profile` the profile of the `profile` layer, each required there
and refused elsewhere.

Every answer follows these rules, and any other answer, including one with
an unknown field, is `agentProviders.invalidSnapshot`; a failed call is
`agentProviders.readFailed`:

- **Keys are write-only; no secret value is read.** A key goes one way,
  from the host's change to the plugin's `edit`; a read reports only
  `keySet`. A key variable, header or query parameter is reported by name
  only, and no field of an answer can hold a value. When the CLI keeps a
  provider's endpoint in an environment block of its settings, the plugin
  reports it as that provider's `baseUrl`; every other variable of the
  block is reported by name only, in `environmentNames`.
- **Endpoints carry no credentials.** A `baseUrl` is `http://` or
  `https://` with a host, and has no user or password, no query, no
  fragment, no space or control character, and at most 2048 bytes.
- **Names have limits.** A provider ID, header or query parameter name is
  1–128 bytes of ASCII letters, digits, `-`, `_` and `.`; an environment
  variable name is an ASCII letter or `_` followed by ASCII letters, digits
  and `_`, at most 128 bytes; `protocol`, `cliVersion` and an effort or
  speed `id` are 1–64 bytes of ASCII letters, digits, `-`, `_`, `.` and
  `+`; a display name, model, profile name or account label is 1–128
  characters without leading or trailing spaces or control characters.
- **Plugins do not read credentials.** `read` and `edit` never open a CLI's
  credential files (such as `auth.json` or `.credentials.json`) or the
  system keychain, and never put a token, key or password in any field of
  an answer or a log. `account.label` comes from what the CLI's settings or
  a CLI command report without credentials, and is left out otherwise. The
  credentials a plugin keeps through
  [`lithe/host/credentials`](#host-services) are its own, not the CLI's.

`providers.edit` receives `{agentID, file: {id, staging, exists}, change}`
with `change` as the host gave it, except that a `setModel` may also carry
the new model's default effort or speed, which Core put in place of one
the new model does not take (see [Listed models](#listed-models)). It
changes only the file at `staging` in the CLI's own format, keeping
everything else it holds, and answers
`{format: "litheAgentProvidersEdit", version: 0, changed}` within 10
seconds. Any other answer is `agentProviders.invalidEdit`; a failed call is
`agentProviders.editFailed`. A provider `edit` adds is enabled unless
`enabled` is `false`; `keyVariable` names where the key is read from. A
`key` in `change` is written into the provider's entry in the CLI's own
field for it, or, with `listKeptBy: "lithe"`, stored in the plugin's
credentials and written when the provider is in use; `clearKey: true`
removes it. With `listKeptBy: "lithe"`, `change` carries the extra fields
[Providers Lithe keeps](#providers-lithe-keeps) lists. A plugin never puts
a key in its answer, an error message or a log. `setModel` writes the
`effort` and `speed` it carries with the model; `setModelMenu` makes the
CLI's own model menu show exactly `models`, which the plugin may write as
the CLI's allow list, as a list of hidden models, or by removing the CLI's
restriction when `models` holds every listed model. With CLI-kept entries, `setProviderModels`
makes the provider `id` list exactly `models`, in the CLI's own field for
a provider's models, with the `name` and `contextWindow` each gives, and
keeps everything else of the entry; `addProvider` and `updateProvider`
keep the models an entry lists. With `editsHeaders`,
`headers` in `change` is the provider's whole list of headers: the plugin
writes each header with a `value`, keeps the value it has for a header
without one (matching the name with ASCII case ignored), and removes the
headers left out; a change without `headers` keeps them all.

The `probe` function receives `{agentID, files, probe, provider, existing,
timeoutMilliseconds, maximumResponseBytes, key?, headers?}`:

- `probe` is `fetchModels` or `testConnection`;
- `provider` is `{id?, baseUrl, protocol?, keyVariable?, model?}`, the
  host's request with the fields Core filled in, and `existing` whether the
  agent has a provider of that `id`;
- `key` and `headers` are as the user gave them. Without `key` the plugin
  finds the key as the CLI would: the provider's key in the configuration,
  its `keyVariable` in the environment the CLI runs with, or, with
  `listKeptBy: "lithe"`, the key it keeps in its credentials for `id`.
  Without `headers` it sends the provider's own; a header without a value
  takes the provider's value;
- `timeoutMilliseconds` (20000) is its budget for the whole exchange:
  resolving the name, connecting, TLS, sending and reading the answer;
  `maximumResponseBytes` (8 MiB for `fetchModels`, 64 KiB for
  `testConnection`) is the most of an answer body it reads.

The plugin makes the requests the probe needs with its own HTTP client, as
the CLI would make them, and:

- reaches only the scheme, host and port of `baseUrl`, and follows no
  redirect: a 3xx answer is `redirected`;
- uses the proxy and certificates the CLI would use;
- sends the key and headers as the CLI does, and nothing else of the
  user's;
- for `testConnection`, sends the smallest request the protocol takes to
  `model`, or to the provider's model without one, such as a single output
  token; a request that costs nothing is better where the protocol has one;
- sends nothing when the provider needs a key and there is none (`noKey`)
  or the protocol has no such request (`unsupported`);
- never puts a key, a header value or a server's message in its answer, an
  error message or a log.

It answers within 30 seconds exactly `{format: "litheAgentProvidersProbe",
version: 0, result, models?}`:

- `result` is `{category, status?, code?, durationMs, model?}`. `status` is
  the HTTP status of the provider's answer, which the category requires or
  refuses as the table below says; `code` is the provider's own error code
  from its answer, such as `invalid_api_key`, by the `protocol` rule and
  only with a `status` of 400 or more; `durationMs` is the milliseconds from
  sending the request to the answer or the failure, 0 when nothing was
  sent, at most 30000; `model` is the model a `testConnection` asked for,
  by the model rule, and refused for `fetchModels`.
- `models` is there exactly when a `fetchModels` went `ok`: at most 2048
  `{id, name?, contextWindow?}`, IDs unique; `id` is the model as the
  provider names it in a request and `name` a display name, both by the
  model rule; `contextWindow` is 1–1000000000.

| `category` | `status` | Meaning |
| --- | --- | --- |
| `ok` | 2xx | The provider answered as its protocol does. |
| `unauthorized` | 401 or 403 | The key was refused or has no access. |
| `notFound` | 404 | Nothing at that address, usually a wrong endpoint. |
| `rateLimited` | 429 | The provider asks to wait. |
| `requestRejected` | another 4xx | The provider refused the request, such as a model it does not serve. |
| `serverError` | 5xx | The provider failed. |
| `redirected` | 3xx | The endpoint redirects, which the plugin does not follow. |
| `invalidResponse` | 2xx | The answer is not what the protocol answers. |
| `responseTooLarge` | any, or none | The answer was larger than `maximumResponseBytes`. |
| `timeout` | none | No whole answer within `timeoutMilliseconds`. |
| `dnsFailed` | none | The endpoint's host name did not resolve. |
| `connectFailed` | none | No connection could be made, directly or through a proxy. |
| `tlsFailed` | none | The TLS handshake or the certificate check failed. |
| `noKey` | none | The provider needs a key and there is none; nothing was sent. |
| `unsupported` | none | The plugin cannot make this probe for this provider; nothing was sent. |

Any other answer, including one with an unknown field, is
`agentProviders.invalidProbeAnswer`; a failed call is
`agentProviders.probeFailed`.

#### Backups and restore

Before Core replaces a file of an agent's configuration, it backs the file
up under `<library directory>/backups/<digest of the agent key>/`:
directories `0700`, files `0600`. Every replacement is backed up, whichever
command makes it:

- a declared file `agentProviders.apply` changes;
- a declared file `agentLibrary.apply` changes for an MCP server, hook or
  environment variable;
- a document file an `agentLibrary.apply` `put` writes or a `remove`
  removes: its backup ID is the category and the file's name, so a restore
  puts a removed file back, creating its directory again if it is gone,
  and removes a file a `put` created;
- a declared file `agentPlans.apply` changes, through the same changes;
- the instruction file an `agentLibrary.apply` write or import, or the
  writes after an `agentLibrary.save`, change, the write over an `edited`
  block that `replace: true` allows included.

Linking or unlinking a skill replaces and removes nothing of the agent's
own, so it keeps nothing. When the backup cannot be kept, the file is not
changed, and the command refuses in its own domain: an `agentLibrary.*`
command with `agentLibrary.backupFailed`, an `agentProviders.*` command
with `agentProviders.backupFailed`.

A library skill's `SKILL.md` that `agentLibrary.writeSkill` replaces is
backed up the same way, under the digest of the skill's own key, which no
agent key can have: one baseline and the newest 20 earlier contents. The
directory an `agentLibrary.reinstallSkill` replaces moves to `replaced/`
there, in place of the one an earlier reinstall left. No restore command
reads them; they stay in the library directory for the user, and go when
`agentLibrary.removeSkill` removes the skill.

For each file Core keeps one baseline: the file as it was before Lithe's
first change since the last restore, or that it did not exist. A file has
one baseline whichever command reaches it first; a later change by either
command, such as the providers change to a file that also holds the CLI's
MCP servers, never replaces it. A file is known by the first declared file
whose path resolves to it; an instruction file that no declared file names
has an entry of its own. Core also keeps the SHA-256 of the bytes
Lithe last wrote to each file, and the newest 20 earlier contents of the
agent's files. A backup is a byte-for-byte copy of the CLI's configuration
and instructions, so it **may hold keys and other secrets**; it stays in
the local Lithe library directory, and Core never logs it, sends it to a
plugin or the host, or names it in an error.

While Core keeps a backup of an agent's files, `agentLibrary.read` and,
for an agent that declares `providers`, `agentProviders.read` give the
agent the same `backup: {savedAtMs, modifiedSince, canSkipUnresolved?}`: when the oldest
baseline was kept, in milliseconds since the epoch, and whether a
backed-up file now differs from what Lithe last wrote (a file that is gone
or cannot be read counts as changed). Without a backup, neither gives
`backup`.

`agentProviders.restore {agent, discardLaterChanges?, skipUnresolved?}` runs only for a
request whose origin is the user (`agentLibrary.userActionRequired`), for an
agent that declares `configuration` (`agentLibrary.unknownAgent`) and whose
plugin is granted (`agentLibrary.notGranted`), whether or not it declares
`providers`. It puts each backed-up file back as its baseline, removing a
file that did not exist, and forgets the baselines; what it replaces goes
into the history.

- With no backup, Core returns `agentProviders.noBackup`. If the batch check finds a
  file changed after Lithe's last write, Core returns `agentProviders.changedSinceApply`
  unless `discardLaterChanges` is `true`. Both refusals leave all targets untouched.
- A read advertises extended restore support through `backup.canSkipUnresolved: true`.
  An unresolved ID alone does not set `modifiedSince`. A host using an older Core omits
  `skipUnresolved` when the capability is absent. An older Core rejects the unknown request
  field before writing. Without the opt-in a missing target refuses the batch before writing
  and the success shape remains `{restored: true, unfollowed}`.
- With `skipUnresolved: true`, Core restores resolvable targets and moves the unresolved
  baselines (including absence markers) into the agent's local history, under the same
  20-entry limit. Only after these entries are archived does it retire them from the active
  backup. The answer additionally gives `restoredCount` and `skippedBackupIds` ordered by ID.
  `restored` is false when all were skipped. An unresolved instruction ID leaves following on.
  The answer never contains paths or configuration bytes.
- File access, history, archive or record commit failures give `agentProviders.restoreFailed`.
  If a target changes after the batch check, Core leaves it untouched. Before any target
  has been committed this is `agentProviders.changedSinceApply`. After an earlier target
  has been committed it is `agentProviders.restoreFailed` (log stage `targetChanged`).
  The host rereads the backup and asks for overwrite confirmation for the remaining files.
  Completed files stay restored. After the cause is removed, a retry resumes from the on-disk
  record and protects subsequent external changes. A retry reuses its history entry if the
  agent's history still contains it. Otherwise Core saves the current bytes in a fresh
  entry before overwriting the target. Returning an originally absent file to absence also
  removes empty parent directories identifiable as created by this backup cycle.
  Older records lack directory receipts and retain the directories.
- Before it puts the instruction file back, Core forgets what it last wrote
  there and turns the agent's `enabled` off in the library, so the next
  save does not write the block into the restored file again.
  `unfollowed` is `true` when the agent followed the library until then,
  and `false` when it did not, when the restore put back no instruction
  file, or when `library.json` cannot be read as a library, which no save
  can then replace. `instructions.state` then follows what the restored
  file holds. Once the user turns following on again, the block goes after
  the restored text, and a block in it that Lithe did not write is
  `edited`.
- The MCP servers and hooks the plugin reads from the restored files follow
  them. Nothing else of the library changes, nor the list of providers
  Lithe keeps or the keys a plugin keeps; skill links stay as they are.

The backups of `agentLibrary.apply`, `backup` in `agentLibrary.read` and
restoring an agent without `providers` were added within `agents` 0, after
the backups of `agentProviders.apply`. A Core that predates them backs up
only what `agentProviders.apply` replaces, gives `agentLibrary.read` no
`backup`, and refuses `agentProviders.restore` for an agent without
`providers` with `agentProviders.notDeclared`; a host that sees no `backup`
in `agentLibrary.read` offers no restore there.

#### Plans

A plan keeps, under a name, each agent's model and its library switches,
and applies them back in one step. Plans are Lithe's own data: no plugin
declares, reads or changes them, and an agent is in a plan through its
`configuration` alone. There is no plan until the user captures one.

| Command | Payload | Result |
| --- | --- | --- |
| `agentPlans.list` | `{}` | `{revision, plans}` |
| `agentPlans.capture` | `{revision, name, icon?}` or `{revision, plan}` | `{revision, plan, skipped}` |
| `agentPlans.update` | `{revision, plan, name, icon?}` | `{revision, plans}` |
| `agentPlans.delete` | `{revision, plan}` | `{revision, plans}` |
| `agentPlans.preview` | `{plan}` | `{plan, token, inUse, agents, library}` |
| `agentPlans.apply` | `{plan, token}` | `{plan, agents, library, instructions}` |
| `agentPlans.current` | `{}` | `{revision, inUse, unread}` |

- Plans are kept in `plans.json` in the library directory, owner-only, for
  as long as the directory. `revision` is the SHA-256 of the file in
  lowercase hex, or `empty` before the first capture. `capture`, `update`
  and `delete` change the plans only while the file is still at `revision`
  (`agentPlans.revisionChanged`). A `plans.json` Core cannot read as plans
  is `agentPlans.invalidPlansFile`; Core never rewrites it on its own.
  Plans that would make the file larger than the 8 MiB Core reads are
  refused unwritten (`agentLibrary.fileTooLarge`).
- `capture`, `update`, `delete` and `apply` run only for a request whose
  origin is the user (`agentLibrary.userActionRequired`).
- `plan` is a plan's `id`, `plan-` and 16 lowercase hex digits Core chose
  (`agentPlans.unknownPlan`). `name` is 1–128 characters without leading or
  trailing spaces or control characters (`agentPlans.invalidName`), unique
  among the plans (`agentPlans.nameExists`); `icon` is 1–64 such characters
  the host chose to draw the plan with, opaque to Core
  (`agentPlans.invalidIcon`). A `name` or `icon` that follows these rules
  but looks like a key is refused with a code of its own
  (`agentPlans.secretLikeName`, `agentPlans.secretLikeIcon`). Core keeps at
  most 64 plans (`agentPlans.tooManyPlans`).

A plan is `{id, name, icon?, createdAtMs, capturedAtMs, agents,
instructionSets?, withheld?}`. `agents` maps each agent key to what the plan keeps of
that agent; `instructionSets` maps an instruction set's `id` to `{on,
agents?}`, its switch as `library.instructions.sets` holds it. **A field the
plan leaves out, or an empty map, is something applying the plan leaves as
it is.** `hiddenModels: []` is a value: Lithe's pickers hide no model.

| Field | Kept when |
| --- | --- |
| `profile`, `provider`, `model`, `effort`, `speed` | The plugin declares `setProfile`, `setProvider`, `setModel`, `setEffort` or `setSpeed`, and the value in use has no `source` or comes from the `user` layer. A value of the `default` or `profile` layer follows the CLI's default or the profile and is not kept: no change removes a setting, so applying could not put it back. One of the `environment` layer is not kept, and is reported (`agentProviders.overridden`). `provider` is the ID `setProvider` takes: with `listKeptBy: "lithe"`, the saved provider in use. |
| `hiddenModels` | The plugin lists models: every record of the agent's hidden models, as `readModelSettings` gives `hidden`. |
| `mcpServers`, `hooks` | The plugin declares `read` and `edit` and names a file for servers or hooks: each library server by name and each library hook by `id`, `true` when it is `on` and `false` when it is `off`. A hook for an event the agent does not run is left out; a server in `conflict` is left out and reported (`agentPlans.ownItem`). |
| `skills` | The agent declares `skills`: each library skill by name, `true` when `on` and `false` when `off`; one in `conflict` is left out and reported (`agentPlans.ownItem`). |
| `instructions` | The agent declares `instructions`: whether it follows the library. |

`instructionSets` is kept when an agent of the plan has `instructions`. A
plan keeps no text: no set's text, agent's extra text, server command or
hook command. Before it keeps a value, Core runs it through the shared
redaction rules; a value they would change, such as `sk-…`, is left out and
reported by its kind alone (`agentPlans.secretLike`).

A `plans.json` that follows the rules above but holds such a value, put
there outside Lithe or kept before the redaction rules changed, is still
read. Core sets each such value aside in memory, as if the plan did not keep
it; the rest of the plan and the other plans stay usable:

- What was set aside is never previewed, applied or compared by `current`.
- The plan answers it in `withheld`: `{agent?, item, key?, reason}` for each,
  `reason` being `agentPlans.secretLike`. `item` is `name`, `icon`, `agent`
  (an agent key that looks like a key), or one of the items `preview`
  names other than `instructions`. `agent` and `key` are left out where
  they would look like a key themselves. The host asks the user to capture
  the plan again.
- `hiddenModels` with one such ID is set aside whole, since without that ID
  the list would show the model; so is an instruction set's switch with one
  such agent, since without it the set could reach every agent. A name set
  aside becomes the plan's `id`, unique among the names, since a plan
  always has one.
- `list`, `preview`, `apply` and `current` never write `plans.json`, so
  setting values aside changes no file. The next `capture`, `update` or
  `delete` writes the
  file without what was set aside, and keeps the `withheld` records: a
  `capture` into the plan drops all but those of `name` and `icon`, and an
  `update` drops those two.

`capture` reads every agent that declares `configuration`, as
`agentLibrary.read` and `agentProviders.read` do, and keeps each agent it
has something of. `{revision, name, icon?}` makes a new plan;
`{revision, plan}` captures into an existing one, keeping its `name`,
`icon` and `createdAtMs`; any other payload is `agents.invalidPayload`.
`skipped` lists what was left out: `{agent, reason}` for an agent whose
plugin is not granted (`agentLibrary.notGranted`) or whose read failed (the
read's refusal code), and `{agent?, item, key?, reason}` for an item. A
capture with nothing to keep is `agentPlans.nothingToCapture`. A plan
covers at most 256 agents and, for each, no more servers, hooks, skills
or hidden models than the library and the model settings keep; a capture
past one of these limits is `agentPlans.planTooLarge`, its message naming
the field, and writes nothing. `update` replaces `name` and `icon`, no
`icon` removing it, and keeps what the plan holds.

`preview` reads each agent of the plan once and compares. `agents` has one
entry per agent of the plan, in key order: `{agent, displayName?, icon?,
state, reason?, changes?, skipped?}`.

- `state` is `changes` or `unchanged`; `skipped`, with `reason`, for an
  agent that is not installed (`agentLibrary.unknownAgent`) or whose plugin
  is not granted (`agentLibrary.notGranted`); `unreadable`, with the read's
  refusal code, when reading it failed.
- `changes`: `{item, key?, from, to}` for each item applying would change.
  `item` is `profile`, `provider`, `model`, `effort`, `speed`, `modelShown`
  (`key` a model ID; `from` and `to` whether pickers show it), `mcpServer`,
  `hook`, `skill` (`key` the name or `id`; `from` and `to` on or off) or
  `instructions` (whether the agent follows the library). `from` is `null`
  when nothing is in use.
- `skipped`: `{item, key?, reason}` for what the plan keeps but applying
  leaves alone: an item the library no longer has
  (`agentLibrary.unknownItem`), one in `conflict` (`agentPlans.ownItem`), a
  value an environment variable sets (`agentProviders.overridden`), a
  change the plugin no longer declares (`agentProviders.unsupportedOperation`,
  `agentProviders.notDeclared`), or a kind of item the agent no longer
  keeps (`agentLibrary.notEditable`, `agentLibrary.noTarget`,
  `agentLibrary.unsupportedEvent`, `agentLibrary.noSkills`,
  `agentLibrary.noInstructions`).

`library` is `{changes, skipped}` for `instructionSets`, with `item`
`instructionSet`, `key` the set's `id`, and `from` and `to` its `{on,
agents?}`. A library item added after the capture is in no plan and is
never touched. `inUse` is what `current` says of the plan. `token` is the
SHA-256 of the plan's `id`, `capturedAtMs`, `agents` and `library`.

`apply` reads and compares again and refuses, changing nothing, when the
`token` differs (`agentPlans.stateChanged`); the host then previews again.
Otherwise it makes the changes through the commands that already make
them, one agent after another, one failure never stopping the others:

1. `setProfile`, then `setProvider`, as `agentProviders.apply` makes them;
2. `model`, `effort` and `speed` as one `applyModelSettings` group without
   `hidden`: every change is checked before the first is made, and a value
   the plan gives is never replaced with the new model's default; a model
   of an `aiProviders.*` provider the agent has activated, which the
   plugin does not list, goes as `agentProviders.useGlobalModel` writes it,
   the provider the plan keeps beside it naming the one when several have
   the model;
3. `hiddenModels` as an `applyModelSettings` group of `hidden` alone;
4. MCP servers, hooks and skills as `agentLibrary.apply` `put`, `remove`,
   `link` and `unlink` make them: through the plugin's staged copy, backed
   up first (see [Backups and restore](#backups-and-restore)), never over an
   item of the agent's own;
5. last, in one library save, whether each agent follows the library and
   each set's switch; the rest of the library stays as it is now. Core then
   brings the instruction block of every agent that follows the library up
   to date, as after a `save`.

`agents` has one entry per agent of the plan: `{agent, result, reason?,
items?}`. `result` is `applied` (something changed and nothing failed),
`partial` (something changed and something failed), `failed` (nothing
changed and something failed, or the agent could not be read, with
`reason`), `unchanged`, or `skipped` with `reason` as in `preview`. `items`
has `{item, key?, result, reason?, replaced?}` for each change and each
skipped item: `result` is `changed`, `unchanged`, `failed` with the refusal
code, or `skipped` with the reason `preview` gave; `replaced`, on `model`,
is what `applyModelSettings` replaced. `library` has the same for each
`instructionSet`, and `instructions` is the sync's `{agent, result,
reason?}` as `save` answers it.

`current` compares every plan, reading each agent once. `inUse` has the
`id` of each plan in use: at least one item of an agent compared, nothing
to change, and every agent of the plan read, an agent that is not
installed or not granted aside. Skipped items are not compared. `unread` lists `{agent,
reason}` for each agent whose read failed; no plan that covers it is in
use.

```json
{
  "id": "plan-3f1c0a9e5b7d2c4a",
  "name": "Focus",
  "icon": "bolt",
  "createdAtMs": 1764806400000,
  "capturedAtMs": 1764810000000,
  "agents": {
    "dev.example.agents/alpha": {
      "profile": "work", "model": "model-a", "effort": "low",
      "hiddenModels": ["model-b"],
      "mcpServers": {"docs": true}, "hooks": {"check-on-stop": false},
      "skills": {"review": true}, "instructions": true
    }
  },
  "instructionSets": {"default": {"on": true}}
}
```

Plans were added within `agents` 0. No manifest field, backend function,
host method or notification is new, and a plugin changes nothing for its
agents to be in a plan.

#### Limits, refusals and logging

- Core reads at most 8 MiB of `library.json` or `plans.json`, 16 MiB of a
  configuration file and 1 MiB of an instruction file or a document file
  (`agentLibrary.fileTooLarge`), and 64 KiB of a `SKILL.md`; a larger
  `SKILL.md` is a skill without a description.
  A file Core cannot read is `agentLibrary.unreadable`, one it cannot write
  `agentLibrary.writeFailed`.
- A request before `agentLibrary.configure` is `agentLibrary.notConfigured`.
  A `save` whose library breaks a rule above, or an `import` that would make
  the library break one, is `agentLibrary.invalidLibrary`, its message
  naming the field, never a value. A `save` or `import` that would make
  `library.json` larger than Core reads is `agentLibrary.libraryTooLarge`.
  A backend that is not running is `agentLibrary.backendUnavailable`.
- Changes never interleave: Core checks and replaces one file at a time,
  never while waiting for a backend.
- Core logs plugin and agent IDs, categories, operations, counts, durations
  and refusal codes, never names, commands, paths or text. A library change
  logs `agent.library.change_applied` or `agent.library.change_failed`
  (refusal code), an import with the operation `import`; each agent a save
  writes logs `agent.library.change_applied` with the operation `write`,
  and each it skips or fails to write `agent.library.change_failed`; the
  category is a token such as `subagents` or `environment`, never a
  document's or variable's name, a file name, a body or a value. A save
  logs `agent.library.updated` with how many servers, hooks, instruction
  sets, subagents, commands, rules and environment variables the library
  keeps. A file
  the library no longer needs and cannot remove (a write's temporary file,
  a staged copy, a partly imported skill, a backup baseline or history
  entry), or a backup record it cannot put back after a failure, stays
  where it is and logs `agent.library.cleanup_failed` with what it is and
  the filesystem error category, never its path; for skills that is a
  skill copied or made in `staging/` that did not go into the library, a
  removed skill's backups or source record, or the version a reinstall
  replaced and could not put back. Skill commands log
  `agent.library.skill_create_finished` and
  `agent.library.skill_write_finished` with byte counts,
  `agent.library.skill_import_finished` and
  `agent.library.skill_reinstall_finished` with file counts,
  `agent.library.skill_sources_inspected` with counts and the duration,
  `agent.library.skill_removed`, and `agent.library.skill_change_failed`
  with the command and the refusal code; none carries a skill's name,
  path or text. Models and providers log `agent.providers.read_finished`,
  `agent.providers.read_failed`, `agent.providers.change_applied` and
  `agent.providers.change_failed` with the `op` only. A restore, of any
  agent, logs `agent.providers.restore_applied` (file count, whether
  later changes were discarded and whether the agent stopped following the
  library) or `agent.providers.restore_failed`
  (refusal code). Plans log `agent.plans.updated` (`capture`, `update` or
  `delete`, with the number of plans and of agents the plan covers),
  `agent.plans.change_failed` (the command and refusal code),
  `agent.plans.inspected` (plans compared, agents read and reads failed)
  and `agent.plans.applied` (agents changed, failed and skipped); each
  change `apply` makes logs as the command it reuses, `applyModelSettings`
  for a group. None of them carries a model, provider, plan name, URL,
  variable name, label, key or backup content, nor the value of a server's
  environment variable or header.
- A server check logs `agent.library.server_check_finished` (`ok` or
  `unsupported`, with the tool count) or `agent.library.server_check_failed`
  (result and step), and `agent.library.server_check_cleanup_failed` when
  its process tree could not all be ended; the list of server processes logs
  `agent.library.server_process_scan_finished` (count), and ending one
  `agent.library.server_process_end_finished` (servers and processes) or
  `agent.library.server_process_end_failed` (refusal code). They name the
  server by its index in the library's `mcpServers` and carry the
  transport, result, step, counts and durations, never a name, command,
  argument, URL, header, process ID, path or value, nor what a server wrote.

### Privacy and logging

- Core and the host log only session IDs, plugin and agent IDs, counts,
  durations and outcomes. Prompts, messages, tool arguments and output, CLI
  output, titles, accounts and credentials are never logged.
- No part of the contract reads a CLI's credential files. A backend that
  reads them is outside the contract; the review lists every directory a
  source reads.
- A plugin never learns another plugin's sessions. `usage` gives a plugin
  without agents of its own numbers and model names only.

### Limits of version 0

- `acp` is validated, listed in the review and in the catalog's `modes`, but
  version 0 of Core runs no Agent Client Protocol client: `agents.start` of
  an agent without `native` is `agents.noNativeMode`. An agent that offers
  only ACP today should also declare `terminal`.
- Sessions run only in trusted local workspaces.

## Project generators

`projectGenerators` (requires `projectGenerators: 0` in `requires` and the
`project.generate` permission) adds entries to the host's New Project window. The host owns the
window: the entry list and its search, the project name and location, the
"create Git repository" option, the empty project, and the Create button. A
generator declares only its own fields, the languages and build systems the
result needs, and the steps that produce it. No host code branches on a
generator ID.

```json
"projectGenerators": [{
  "id": "spring-boot",
  "displayName": "Spring Boot",
  "section": "generator",
  "icon": {"path": "icons/spring-boot.svg", "mode": "original"},
  "fields": [
    {"id": "groupId", "type": "text", "title": "Group", "default": "com.example", "pattern": "[a-z][a-z0-9.]*"},
    {"id": "packageName", "type": "text", "title": "Package name",
     "default": "${field.groupId}.${project.name|package}", "pattern": "[a-z][a-z0-9.]*"},
    {"id": "jdk", "type": "tool", "title": "JDK", "tool": "java", "minimumVersion": "17"}
  ],
  "requirements": [{"languageID": "java"}, {"buildSystemID": "maven"}],
  "steps": [{"kind": "archive", "url": "https://start.spring.io/starter.zip",
             "query": [{"name": "packageName", "value": "${field.packageName}"}]}]
}]
```

| Field | Meaning |
| --- | --- |
| `id` | Lowercase letters, digits, and hyphens; unique in the plugin. |
| `section` | `project` lists the entry under "New Project" (a plain project of a language); `generator` lists it under "Generators" (a framework or scaffolding tool). |
| `order` | 0–1000, default 100. Entries are sorted by section, `order`, then name. |
| `fields` | The generator's inputs, drawn and evaluated in order. A field may read only fields declared before it. |
| `requirements` | `languageID` or `buildSystemID` (optionally `when`) the created project needs. The catalog lists the installed plugins that provide each, with their enabled state, so the host can offer to enable one or open the marketplace. A requirement never blocks creation. |
| `steps` | Run in order in a staging directory that becomes the project root. |
| `openFiles` | Project-relative files the host opens after creating the project, optionally with `when`. |

### Fields

| `type` | Value | Properties |
| --- | --- | --- |
| `text` | A string | `default` (a template over `${project.name}` and earlier fields, re-evaluated until the user edits the field), `pattern` (matched as a whole), `maxLength` (default 256, at most 1024), `placeholder`, `optional`, `maximumVersion` |
| `enum` | One option | `options` (1–16 `{value, title}`), `default` (the first option otherwise), `presentation` (`segmented` or `menu`), `maximumVersion` |
| `boolean` | `true` or `false` | `default` |
| `multiSelect` | A list of options, kept in declaration order | `options` (1–128, each with an optional `group` heading), `default` |
| `tool` | An installation of a [tool definition](toolchains/README.md), by home directory | `tool` (a tool definition ID), `minimumVersion`, `pinAs`, `optional`. See [Tool fields](#tool-fields). |

Options may also have a `description` of up to 480 characters. The host
shows this as a hint for the corresponding choice.

A field type is `text`, `enum`, `boolean`, `multiSelect`, or `tool`; any other
type is `plugin.manifest.invalid`. `minimumVersion` is allowed only on a `tool`
field, and `optional` only on a `text` or `tool` field.

**Service option lists (API-33).** A generator with one unconditional `archive`
step may declare `optionSource` and a packaged backend. [Example manifest](fixtures/project-generators/project-generator-options.plugin.json).
The source names an earlier required, always visible text field `urlField`
whose value starts the archive URL template (`${field.server}/` for `server`).
The last two fields, `selector` (text) and `items` (multiSelect without a
default), are visible outside advanced settings. Their declarations supply
the editable fallback. A host can offer the packaged options without loading
the service. No network access is needed to list generators or edit a form.

When the user enters the options page, the host can GET the `optionURL`
returned by `project.generatorForm`, the server root with a trailing slash.
It observes the archive URL rules, sends `accept` as the Accept header
(one media type, up to 128 ASCII characters), and sends no credentials,
project values or query. No redirects. The body must be a JSON object no
larger than 512 KiB. The host calls the selected plugin version's `function`
with `{metadata: object}` and no workspace. The result is data only, at most
512 KiB, with the following shape.

```json
{
  "default": "2",
  "selectors": [{"value": "2", "title": "Current"}, {"value": "1", "title": "Previous"}],
  "items": [
    {"value": "base", "title": "Basic", "group": "General", "description": "For both releases"},
    {"value": "extra", "title": "Extra", "group": "General"}
  ],
  "availableFor": {"extra": ["2"]}
}
```

`selectors` contains 1–16 options matching the selector field, including
`default`. `items` contains 1–512 options. Values are unique in each list
and use the static option alphabet. Titles and optional groups are single-line
labels. Descriptions cannot contain control characters. `availableFor` may
restrict an item to a nonempty list of distinct selector values. Omitted
items work with any selector. Unknown fields and references are rejected.

The host supplies `form.choices = {url: optionURL, catalog: result}` to both
form and plan commands. Core checks its URL and content each time. The
selector is now an enum. `choiceLists` maps both field IDs to display
options, filtering the item list by that selector. On changes, keep valid
selections, show the user which selections disappeared and evaluate again.
Stale choices prevent generation. Discard the response on a server change.
If loading or validation fails, allow retry and keep the last valid list for
this server or use the original form without `choices`. This fallback
does not remove the archive step's network requirement.

`maximumVersion` is a template over earlier fields naming the highest version
the value may be, compared numerically by dotted components. It reads
`${field.<id>.major}` of a `tool` field: a target language level that must not
exceed the selected compiler declares `"maximumVersion": "${field.compiler.major}"`.
While the bound expands to an empty string (no tool chosen yet) nothing is
checked.

Every field takes `id` (lowerCamelCase), `title`, `description` (shown behind
an info tip), `advanced` (listed under the collapsed "Advanced Settings"
group), and `visibleWhen`. A hidden field is not validated, and templates and
conditions read it as absent.

Text values never start with `-` and never contain control characters, so a
value cannot become an option or split a line. A project name is one
directory name: not empty, at most 128 characters, no `/`, `\`, `:`, or
control characters, not `.` or `..`, no leading `-`, and no surrounding
spaces.

### Tool fields

A `tool` field lets the user pick one
installation of any tool that a plugin declares in
[`toolDefinitions`](toolchains/README.md), such as a Python interpreter, a Node.js
runtime, or a JDK. The generator names no host feature and no language: the
host lists installations through its generic tool discovery and the user's
tool settings, exactly as the tool's own settings page does.

```json
{"id": "sdk", "type": "tool", "title": "Python", "tool": "python",
 "minimumVersion": "3.11", "pinAs": "project"}
```

| Property | Meaning |
| --- | --- |
| `tool` | Required. A tool definition ID: a short ID such as `compiler` defined by exactly one enabled plugin, or `<pluginID>:<id>`. There is no closed list; a tool nobody declares has no installations, and neither has a short ID several enabled plugins define, because it belongs to none of them. |
| `minimumVersion` | Optional, one to three dotted numbers. An installation below it is not selectable. |
| `pinAs` | Optional. `project` saves the selection as the created project's own tool choice (the same per-directory pin the tool's settings page edits), so the project builds and runs with the installation picked here. Without it the selection only feeds the steps. |
| `optional` | Optional. Without a usable installation an optional field stays empty and leaves no pin; otherwise the form reports `required`. An installation below `minimumVersion` is not usable. |

A tool field has no `default`; the host chooses the initial value. Core picks,
among the installations the host listed, the user's choice if it is still
listed and otherwise the newest version (the host's first among equal
versions). Versions compare as releases, so trailing zeros do not count:
`3.11`, `3.11.0`, and `3.11.0.0` are equal. An installation below
`minimumVersion` is marked in the field's `installations`, so the host can
show it disabled. When the selection is below `minimumVersion` the form
reports `toolTooOld`, except that an optional field the user has not set
stays empty rather than picking an installation that is too old.

### Conditions

`when` and `visibleWhen` take one condition or a list that must all hold:
`{"field": "<id>", "equals" | "notEquals": <value>}` or `{"field": "<id>",
"oneOf": [<value>, …]}`. Values are option values for `enum`, `true`/`false`
for `boolean`, and strings for `text` and `tool` (`notEquals: ""`
tests that an optional field is filled; a tool field compares as its home
directory). A condition on a hidden field is false.

### Templates

Strings in the manifest use `${…}`: `${project.name}`, `${field.<id>}` (a
text or option value, `true`/`false`, a comma-separated list, or the home
directory of a tool), `${field.<id>.version}` and `${field.<id>.major}` (tool
fields only: the version of the chosen installation as its definition's
`version.pattern` captured it, and that version's first numeric component,
`21` for `21.0.4`; a definition whose tool uses another numbering, such as a
legacy `1.` prefix, normalizes it in the pattern), and `${field.<id>.executable}`
(tool fields only: the path of the tool's executable in the chosen
installation). The three suffixed variables are rejected when the manifest is
validated if the field is not a `tool` field. Modifiers follow `|` and apply
in order: `path` turns dots into `/`, `package` makes a valid package name
(`com.Example.my-app` → `com.example.myapp`), and `lower` lowercases.

Template files use `{{ … }}` with the same variables, because POMs, Gradle
scripts, and properties files already contain `${…}` that must reach the
project unchanged. Only `{{` followed by `project.` or `field.` is a
variable. In template file contents, a region enclosed by
`{{#field.libraries=charts}}` and `{{/field.libraries}}` is included when the
declared `multiSelect` field `libraries` contains the declared option `charts`.
For an `enum` field, use the same syntax to match a single declared value,
for example `{{#field.edition=current}}6.0{{/field.edition}}`.
An unselected or hidden field omits its region. Regions cannot nest. Unknown
options, mismatched delimiters and invalid variables even inside an omitted
region reject the plan. Values inserted into files are never parsed again.
For example, a build file can include optional dependencies in its native syntax.

```text
{{#field.libraries=charts}}dependency "example:charts:1.0"
{{/field.libraries}}
```

Other `{{` sequences are copied as text. A file name may also contain
`${…}` variables, although a step's `target` is the portable place for them.
A path segment that starts with `dot-` becomes a dotfile (`dot-gitignore` →
`.gitignore`), because packages keep no hidden files. Hidden files in a
template directory are skipped; symbolic links are refused.

### Steps

| `kind` | Properties | The host… |
| --- | --- | --- |
| `files` | `source` (package-relative directory), `target` (project-relative directory template), `when` | writes the files of the plan, setting the executable bit where the template file has one. |
| `command` | `command` (a bare executable name), `arguments` (strings or `{value, when}`), `environment`, `collect`, `mayUseNetwork`, `timeoutSeconds` (default 600, at most 1800), `when` | resolves the executable like a build tool, runs it with the staging directory as the working directory, and, with `collect`, moves the contents of that subdirectory up into the project root. Arguments that expand to an empty string are left out. |
| `archive` | `url` (no query or fragment), `query` (`{name, value, when, omitEmpty}`), `when` | downloads the zip and calls `project.extractArchive` into the staging directory. |

Archive addresses must expand to HTTPS URLs (HTTP only for `localhost`,
`127.0.0.1`, or `[::1]`) without credentials. The URL may come from a field,
such as a configurable Spring Initializr server; the host shows the server
before creating. Template directories are limited to 1024 files, 1 MiB per
file, and 8 MiB in total; archives to 20,000 entries and 512 MiB extracted.

### Commands

| Command | Payload | Result |
| --- | --- | --- |
| `project.generatorCatalog` | `{plugins: [{manifest, enabled, localizations?}], hostCapabilities?, language?}` | `catalog: {generators: [{pluginID, pluginName, pluginEnabled, generator, requirements: [{languageID or buildSystemID, providers: [{pluginID, pluginName, enabled}]}], tools: [{fieldID, tool, providers: [{pluginID, pluginName, enabled}]}], usesNetwork}], issues: [{pluginID, error}], localizations?}` |
| `project.generatorForm` | `{manifest, generatorID, form}` | `form: {projectName: {problem}, fields: [{id, visible, value, problem?, installations?}], activeRequirements, valid, optionURL?, choiceLists?}` |
| `project.generationPlan` | `{manifest, generatorID, packagePath, form}` | `plan: {projectName, steps, openFiles, toolPins: [{field, tool, pinAs, home, executable}], usesNetwork}` |
| `project.checkName` | `{projectName}` | `name: {problem}` |
| `project.extractArchive` | `{archivePath, destination}` | `extracted: {files}` |

For a localized generator catalog send `language`. The `localizations` reports
name the plugin index, ID and packaged translation candidates using the
same two-pass lookup as `plugins.installed.contributions`. Read candidates
for the generators only, then pass each plugin its `localizations` map from
package-relative path to JSON text. Core returns localized labels only in the
catalog. Forms and plans always take the original manifest.

`form` is `{projectName, values, edited, tools, choices?}`. `values` maps field
IDs to values; a text value counts only when its ID is in `edited`, so derived
defaults keep following the fields they read. `tools` maps tool field IDs
to the installations the host found for the field's tool, in the order the
host prefers them, as `[{home, executable, version}]`; the field's `values`
entry is the `home` of the user's choice. A tool field in the result carries
`installations: [{home, executable, version, meetsMinimum}]`, so the host
draws its picker from Core's answer, and its `value` is the installation Core
selected. A field `problem` is one of `required`, `tooLong`, `invalidFormat`,
`unsupportedValue`, `toolTooOld`, and `versionTooHigh`; hosts
localize by code. Plan steps are `{kind:
"writeFiles", files: [{path, contents, executable}]}`, `{kind: "command",
command, arguments, environment, collect, mayUseNetwork, timeoutSeconds}`, and
`{kind: "archive", url, host, format: "zip"}`. `toolPins` lists, for each
visible tool field with `pinAs` and an installation, the tool and the chosen
`home` and `executable` that the host saves as the project's pin.

The catalog entry's `tools` lists, for each tool field, the plugins that
declare the field's tool and whether they are enabled, in the same way as
`requirements`: the host can offer to enable one, or open the marketplace,
when the field has no installation. Core only names declarations; whether a
definition is trusted, and whether the tool is installed, is decided by the
host's tool registry and discovery.

After the steps, the host moves the staging directory to its final location
(refusing an existing one), saves the `toolPins` as the project's tool
choices through the same store the tool settings page edits, creates the Git
repository when asked, and opens the project. A failure or cancellation
removes the staging directory and leaves nothing behind
(`plugin.project.generationFailed`).

## Plugin functions

A plugin backend (a language server, build provider, or
[plugin backend](#plugin-backend) process the plugin starts) can offer
**plugin functions**: actions with
serializable params and results. A function is private to its plugin unless
the manifest exports it: the host invokes a private function on behalf of the
same plugin, for example from that plugin's own window, and another plugin
can call only an [exported function](#cross-plugin-calls).
Functions complement the
typed domain protocols; they never replace them. The protocol is implemented in
Rust Core (`rust/crates/plugin-rpc/src/` and
`rust/crates/plugin-function-relay/src/lib.rs`).
A host starts every build provider process as a session of the plugin that
owns it and invokes its functions from that plugin's web pages (the
`functions.*` bridge methods below). A provider served by a shared language
server is started by the host for every plugin of its language, so it serves
no plugin's functions. The
[official SDKs](#official-backend-sdk) implement the backend side.

### Capability ownership

Every capability has one owner, who defines its contract, and one direction:

| Direction | Contract owner | Implemented by | Travels as | Examples |
| --- | --- | --- | --- | --- |
| Plugin provides a domain capability | Lithe: the typed domain contract | The plugin, declaratively or by its backend | A manifest `source`, Core plans and decodes, a typed `lithe/build/*` request | Build model, dependency tree; later task execution |
| Plugin provides a plugin function | The plugin: its own params and results | The plugin's backend | `lithe/function/invoke` | Refresh a private snapshot, a step behind a button of the plugin's own UI |
| Plugin calls a host capability | The host | The host | `lithe/host/*` requests, offered by the protocol | Run a process through the host's runner, write output, store state |
| Plugin calls another plugin's exported function | The exporting plugin: its own params and results, under an exported version | The exporting plugin's backend | `lithe/host/functions/invoke`, relayed by Core as `lithe/function/invoke` | A language plugin asks a build plugin for the options it contributes |

Two rules keep these directions from forming a loop:

- A backend never asks the host to dispatch a domain operation or a function.
  The host could route that request to the same backend, whose handler would
  then wait for itself. A backend request for `lithe/function/invoke` or any
  `lithe/build/*` method is refused with `plugin.function.recursiveCall`.
  A handler that needs, say, a Maven run asks for the host's process
  capability, never for the task that its own plugin implements. The
  [relay methods](#cross-plugin-calls) are a different
  request: they name another plugin's exported function, Core refuses a call
  that would come back to a plugin already waiting on the call chain, and
  the old refusals above stay in force.
- Host capabilities are primitive host services, never another entry into a
  domain registry. Each is defined together with its params, permission, and
  the operation it must belong to. A request for a service the host does not
  offer is refused with `plugin.host.unavailable`; the services are listed
  under [Host services](#host-services).

### Declarative or backend implementation

- A domain operation has exactly one implementation, chosen in the manifest
  (`source`: `static`, `command`, or `provider`). Core plans
  only that one. There is no runtime fallback from a backend to a template or
  back: the two may differ in meaning, and a fallback would hide the failure.
- A backend implements a domain operation through its typed method and Core's
  plan and decode commands, never through a plugin function, so IDE
  workflows, presentation, and other hosts keep a single contract.
- A plugin-private function needs no manifest field. What a running process
  can answer is negotiated, as for [build providers](#build-providers); so
  declaring, adding, or removing private functions changes neither
  `pluginAPIVersion` nor any `requires` version. Only a function that
  another plugin may call, and a call to such a function, are declared, in
  [`pluginFunctions`](#cross-plugin-calls).
- A new kind of domain implementation follows [Versioning](#versioning); it
  does not automatically require a new capability version. Prefer compatible
  typed declarations and discovery, and define how an unsupported host refuses
  or degrades the new path.

### Negotiation

For a session owned by a plugin (`lsp.startServer.pluginId`), the host offers
`capabilities.experimental.litheFunctions: { "versions": [0] }` in
`initialize`, next to and independent of `litheBuild`. Standard LSP
`initialize.locale` carries the host's startup UI language tag (omitted when
unset) and requires no capability or protocol version bump. The protocol has no
version of its own: it is the version of `backend`. Host-owned sessions do
not offer or accept this protocol, retain no plugin-function registry, and
reject register/unregister with `-32601`. A plugin backend that offers
functions answers:

```json
"experimental": { "litheFunctions": { "version": 0, "functions": [{ "id": "snapshot.refresh" }] } }
```

`functions` is optional and defaults to none. An answer with a version the
host did not offer, or a malformed or duplicate function ID, does not
negotiate the protocol at all, so a session never starts with half a
registry. Unknown fields of the answer and of descriptors are ignored.
After a plugin-owned session successfully negotiates the protocol in
`initialize`, Core publishes its initial
registry as `functionsChanged { functions: [<sorted IDs>], removed: [] }`,
including when the negotiated registry is empty. Hosts can discover the
functions from events without issuing an invocation first.

### References and IDs

A function reference is `{ "pluginID", "functionID" }`. The host routes by
plugin first: only a session the plugin started (`lsp.startServer` with
`pluginId`) serves its functions, and a reference to another plugin is
`plugin.function.wrongPlugin`. Host-owned servers serve none.

A function ID is dot-separated lowerCamelCase segments
(`snapshot.refresh`), at most 128 bytes, unique within the session. A
session holds at most 256 functions.

### Registration and withdrawal

After `initialize` a backend may send:

| Request | Params | Effect |
| --- | --- | --- |
| `lithe/function/register` | `{ "functions": [{ "id" }] }`, nonempty | Adds the functions. |
| `lithe/function/unregister` | `{ "ids": ["…"] }`, nonempty | Removes them and revokes their running calls. |

Each request is all or nothing: a malformed ID, a function listed twice, an
already registered ID, an unregistered ID, or exceeding the limit refuses the
whole request with JSON-RPC error `-32602` and
`data.code: "plugin.function.invalidRegistration"`. A successful change
answers `null` and publishes `functionsChanged` with the sorted IDs. A
backend that did not negotiate the protocol gets `-32601` for both.

### Invocation

`lsp.functionRequest { sessionId, operationId?, function, params?,
timeoutMilliseconds?, context? }` (`context` is described under
[workspace contexts](#workspace-contexts-and-capability-discovery)) returns `{ operationId }` and sends:

```json
{ "method": "lithe/function/invoke", "params": { "functionID": "snapshot.refresh", "operationID": "…", "params": { … } } }
```

`params` must be a JSON object and defaults to `{}`. Core assigns every
backend invocation a unique, opaque `operationID`. The backend must echo it
unchanged in progress notifications; it must not derive it from the host's
`operationId`. The host continues to cancel and receive events using its own
`operationId`, which can be reused after a call ends. Core translates progress
back to that host ID, including `requestProgress.result.operationID`. This
prevents a late report for an earlier call from being attributed to a new call.
Core checks, in this order, and refuses without writing anything:

| Check | Core error | `details` |
| --- | --- | --- |
| Plugin or function ID malformed | `invalid_request` | `plugin.function.invalidReference` |
| `params` not an object | `invalid_request` | `plugin.function.invalidParams` |
| Session belongs to no plugin | `not_supported` | `plugin.function.unavailable` |
| Session belongs to another plugin | `permission_denied` | `plugin.function.wrongPlugin` |
| Protocol not negotiated | `not_supported` | `plugin.function.unavailable` |
| Function not registered | `not_supported` | `plugin.function.unknown` |

The call ends with exactly one `requestCompleted` event:

| Outcome | Event |
| --- | --- |
| Result | `result: { "value": <result> }`; `null` is a result. |
| Backend error | `error.code: "plugin.function.failed"`, the backend's `message` (at most 1024 bytes), and `error.pluginErrorCode` from `error.data.code` when it is an identifier of at most 64 bytes. The plugin code is for the plugin's own UI; Lithe never branches on it. |
| No `result`, or a result over 1 MiB serialized | `plugin.function.invalidResult` |
| Function withdrawn while running | `plugin.function.revoked`; the host also sends `$/cancelRequest` |
| Cancelled through `lsp.cancelOperation` | `requestCancelled`; the host sends `$/cancelRequest` |
| Deadline passed | `requestTimeout`; the host sends `$/cancelRequest`. `timeoutMilliseconds` is capped at one hour and defaults to the session's request timeout. |
| Process exited or the transport failed | The session's terminal error, as for every pending request |

After a call has ended, its late reply is ignored, and so is any progress
report for it. Every terminal path removes its function/request association;
withdrawing that function later cannot cancel a new operation reusing the
host ID, including a build request. A backend should stop work on
`$/cancelRequest`, but the host does not rely on it.

### Progress

A backend reports progress of a running call with the notification
`lithe/function/progress { operationID, message?, percentage? }`, where
`message` is cut to 1024 bytes and `percentage` is a whole number from 0 to
100. Core publishes it as `requestProgress` with the operation ID and the
normalized report. A malformed report, or one for an operation that is not
running on that session, is dropped.

### Host services

A backend may send these requests to the host.
Each service is granted by one manifest permission; Core receives the
granted services as `lsp.startServer.hostServices` (from the launch plan's
`backend.hostServices`, less the method grants the host does not serve) and
checks every request before the host sees it.

| Request | Params | Result | Permission |
| --- | --- | --- | --- |
| `lithe/host/credentials/get` | `{ key }` | `{ secret }`, `null` when nothing is stored | `credentials.store` |
| `lithe/host/credentials/set` | `{ key, secret }` | `null` | `credentials.store` |
| `lithe/host/credentials/delete` | `{ key }` | `null`, also when nothing was stored | `credentials.store` |

- A `key` is 1–128 ASCII letters, digits, `.`, `_`, `:`, or `-`; a `secret`
  is a string of at most 16 KiB.
- Credentials are private to the plugin ID: the host stores them in the
  platform's secret store (the Keychain on macOS) in a namespace of that ID,
  never in `${stateDir}` or the package. They survive disabling and updating
  the plugin and are deleted when it is uninstalled.
- Core refuses, without involving the host, in this order: a method the
  protocol does not define (`-32601`, `plugin.host.unavailable`), a service the
  plugin is not granted (`-32010`, `plugin.host.permissionDenied`), and
  malformed params (`-32602`, `plugin.host.invalidParams`; a field the method
  does not define is `-32018`, `plugin.host.unsupportedOption`, see
  [Extending the host services](#extending-the-host-services)). The code is in
  `error.data.code`.
- An accepted request becomes the runtime event `hostRequest` with `method`
  and `result: { hostRequestID, service, params }`. The host answers it with
  `lsp.hostResponse { sessionId, hostRequestID, result? | error: { message } }`;
  Core sends `result` (or `null`) to the backend, or `-32603` with
  `plugin.host.failed` and the host's message cut to 1024 bytes. An unknown
  `hostRequestID`, including one already answered, is `invalid_request`.
- A session holds at most 16 unanswered host requests; a further one is
  refused with `plugin.host.failed`. Unanswered requests end with the session.
  [Channel](#plugin-channels) requests other than `peers` do not count.
- `hostServices` needs `pluginId` and names only services this Core defines
  (`credentials`, `workspace`, or registered method-grant names); otherwise `lsp.startServer` is
  `invalid_request`.

### Build configuration host service

This service is available for local workspace contexts when advertised by
`getCapabilities`. Each request carries `context: { contextID, generation }`.

| Request | Additional params | Result | Permission |
| --- | --- | --- | --- |
| `lithe/host/build/getOptions` | `{ buildSystemID, root }` | `{ options: { <optionID>: <value> } }` | `build.options.read` |
| `lithe/host/build/watchConfiguration` | `{ files: [<path>] }` | `{ subscriptionID }` | `build.configuration.watch` |

- `root` is a slash-separated workspace-relative build root (`.` for the
  workspace folder). Only a build system declared by the caller may be queried.
  Core applies local preferences over team preferences, resolves the instance
  and declaration defaults, and checks the values against the manifest. No
  build model is loaded and no process is run. A foreign build-system ID
  returns `plugin.host.foreignContribution`.
- The watch covers the workspace's build preferences and up to four named
  configuration files. The supplied paths are absolute on the local host,
  normalized, at most 4096 UTF-8 bytes each, and may name files outside the
  workspace. They may be absent when the watch starts. Directories and globs
  cannot be watched. A change sends an existing `subscriptions/notify` event
  `{ type: "changed" }`, without paths, source contents, or values. Read
  the effective configuration again after subscribing and on invalidation.
- File creation, replacement and removal invalidate the snapshot. A terminal
  `{ type: "watchFailed" }` event ends a watch the host could not restore.
  The host releases watches on disposal, context expiration or session end.
  At most 16 build configuration subscriptions may be held per backend.
- Malformed requests get `plugin.host.invalidParams`, unknown request members
  get `plugin.host.unsupportedOption`, an expired context gets
  `plugin.host.contextExpired`, and an exhausted subscription budget gets
  `plugin.host.limitExceeded`. A local read or observation failure gets
  `plugin.host.failure`.

### Workspace contexts and capability discovery

The requests below give a backend capability discovery, subscription
disposal, and workspace contexts. A context is named on each call, host
failures carry typed details, and the host can cancel requests and send host
notifications.

| Request | Params | Result | Granted by |
| --- | --- | --- | --- |
| `lithe/host/getCapabilities` | none or `{}` | `{ protocolVersion, backendAuthority, services, limits }` | every plugin-owned session |
| `lithe/host/subscriptions/dispose` | `{ subscriptionID }` | `null`, also for an unknown or already disposed ID | every plugin-owned session |
| `lithe/host/workspace/listContexts` | none or `{}` | `{ revision, contexts: [<context>] }` | `workspace.metadata` |
| `lithe/host/workspace/getContext` | `{ context: { contextID, generation } }` | `<context>` | `workspace.metadata` |
| `lithe/host/workspace/getFolders` | `{ context: { contextID, generation } }` | `{ folders: [<folder>] }` | `workspace.metadata` |
| `lithe/host/workspace/getHostPaths` | `{ context: { contextID, generation }, rootIDs?: [<rootID>] }` | `{ folders: [{ rootID, hostPath }] }` | `workspace.metadata`, as a method grant of its own |
| `lithe/host/workspace/retain` | `{ context: { contextID, generation } }` | `{ subscriptionID }` | `workspace.metadata`, as a method grant of its own |
| `lithe/host/tools/resolve` | `{ tool, context?: { contextID, generation } }` | `{ executable, home?, version?, environment }` | `requiresTools` in the manifest; see [Resolving a tool](#resolving-a-tool) |
| `lithe/host/workspace/recentProjects.list` | none or `{}` | `{ capacity, defaultCapacity, entries: [<entry>] }` | `workspace.recentProjects.read`, as a method grant of its own |
| `lithe/host/workspace/recentProjects.edit` | `{ operations: [<op>], dryRun? }` | `{ added: [<path>], removed: [<path>] }` | `workspace.recentProjects.write`, as a method grant of its own |
| `lithe/host/workspace/recentProjects.setCapacity` | `{ capacity, dryRun? }` | `{ capacity, removed: [<path>] }` | `workspace.recentProjects.write`, as a method grant of its own |

- Core answers `getCapabilities` itself; `protocolVersion` is the negotiated `litheFunctions` version. `services` maps each service the
  session may use (the implicit `host`, `subscriptions`, and `commands`, and
  the granted ones) to `{ methods, notifications }`: the requests it may
  send and the [host notifications](#host-notifications)
  it may receive. It lists nothing the session may not use, and a host
  grants only the services it has handlers for, so a listed method never
  fails for want of one. `backendAuthority` is `"local"`: the backend runs on
  the machine that runs Lithe. `limits` gives `pendingHostRequests`,
  `functionResultBytes`, `hostRequestBytes` (the bound of one request's serialized
  params, except `lithe/host/agents/write` and `lithe/host/channels/send`, which
  have [their](#native-sessions) [own](#plugin-channels)), `hostResultBytes`, `errorMessageBytes` (the cut of a host failure's
  message), `errorDetailsBytes`, and `notificationBytes`. A backend must
  check `services` before it calls a method.
- A service entry may also carry `options`: what the host declared for that
  service. When `editor/registerActions` is granted, `services.editor.options`
  has `actionIcons` (the icon tokens the host draws) and `limits` gains
  `editorActionSourceBytes` (the largest document the host sends a
  collector). When `editor/registerProviders` is granted,
  `services.editor.options.providerTypes` lists the provider types the host
  routes.
- A context is one open workspace in one window:

  ```json
  {
    "contextID": "w-3f2a9c",
    "generation": 2,
    "name": "orders",
    "authority": { "kind": "local" },
    "folders": [{ "rootID": "r0c1d2e3f4a5b6c7d", "name": "orders", "path": "/Users/me/orders" }],
    "trusted": true,
    "stateDirectory": "/Users/me/Library/Application Support/Lithe/PluginState/<plugin>/backend/workspaces/<digest>"
  }
  ```

  `contextID` uses the key alphabet and lives as long as the window shows
  that workspace: a window that switches to another workspace closes the
  context and opens one with a new `contextID`, so state a backend keyed by
  the ID never carries over to a different workspace. `generation` starts at
  1 and grows every time the same workspace's folders or authority change; a
  request naming an older generation, or a closed context, is
  `plugin.host.contextExpired`, and the backend asks again. `revision` of
  `listContexts` grows whenever a context opens, closes, or changes.
- `trusted` says whether the user trusts the workspace (see
  [Workspace trust](#workspace-trust)). Absent means `false`. When the user
  changes the decision, `revision` grows and `didChangeContexts` follows, but
  `generation` stays: the workspace is the same, and a request in flight for it
  remains valid.
- `rootID` identifies one root folder stably for the same location, across
  restarts, without revealing the path. It is keyed per plugin with a host
  secret, so two plugins see different IDs for the same folder and an ID
  cannot be computed from a guessed path. `path` is present only for a
  `local` authority.
- `authority.kind` is `local` or `remote` (a remote workspace, which also
  has `authority.id`, an opaque connection ID). For a `remote` context the
  folders carry no `path`: the local directory the host keeps for a remote
  workspace is an empty placeholder, not the workspace. File, search, and
  process services answer a request for a context whose authority they do
  not implement with `plugin.host.authorityUnsupported`; they never read the
  placeholder or run the operation locally instead.
- A `remote` authority also has `platform: { os, arch }`, the remote host's
  operating system and CPU architecture, with the values of
  [managed runtimes](#managed-runtimes): `os` is `linux` and `arch` is
  `arm64` or `x86_64`. A backend uses it to choose the package or runtime a
  process on the host needs. A `local` authority has no `platform`; the
  backend runs on that machine. A backend ignores an `os` or `arch` it does
  not know, as a later host may connect to other systems.

  ```json
  "authority": { "kind": "remote", "id": "c-7d41", "platform": { "os": "linux", "arch": "x86_64" } }
  ```
- `getHostPaths` gives the paths of a `remote` context's root folders on the
  remote host. They are not part of the context, so a backend that does not
  need them never sees the remote user name or directory layout, and a
  backend written before remote workspaces cannot take one for a local path.
  - It is granted by `workspace.metadata` as a method grant of its own, not
    with the `workspace` service: a host that does not serve it leaves it
    out of `getCapabilities`, and the service grant alone is
    `plugin.host.permissionDenied`.
  - `rootIDs`, when present, names 1 to 256 distinct root IDs of the
    context, in the key alphabet; `folders` then holds those roots in that
    order. Without it, `folders` holds every root in `getFolders` order. A
    root ID the context does not have is `plugin.host.notFound`.
  - A `local` context is `plugin.host.authorityUnsupported`: its folders
    already carry `path`. A closed context, or one whose generation changed,
    is `plugin.host.contextExpired`, and earlier answers are void.
  - `hostPath` is an absolute POSIX path on the remote host. A backend uses
    it only in what runs on that host: process arguments and working
    directories, a debug configuration's `program` and `cwd`, a language
    server's `initializationOptions`. It never names a file on the machine
    that runs Lithe, so a backend never reads or writes it locally; files of
    the workspace are read through the file services by `{ rootID, path }`.
  - The official SDKs give `path` and `hostPath` distinct types, and their
    helper that picks the path a process uses returns `path` for a `local`
    context without asking the host.
- `workspace/retain` acquires a keepalive lease bound to one open workspace
  context so the host does not stop the backend process for idleness while
  the backend serves a user-enabled background listener, bridge, or tunnel
  for that workspace.
  - It is granted by `workspace.metadata` as a method grant of its own, not
    with the `workspace` service: a host that does not serve it leaves it out
    of `getCapabilities`, and the service grant alone is
    `plugin.host.permissionDenied`. No protocol or capability version
    changes; a host without a handler returns `plugin.host.unavailable`.
  - Params are strictly `{ context: { contextID, generation } }`. Malformed
    or missing `context` is `plugin.host.invalidParams`, any extra field is
    `plugin.host.unsupportedOption`, a closed or stale context is
    `plugin.host.contextExpired`, and exceeding the host's per-session lease
    budget (hosts may cap active leases, for example one active lease per
    `(session, contextID)`) is `plugin.host.limitExceeded`.
  - It returns `{ subscriptionID }` and emits no `subscriptions/notify`
    events. The backend releases the lease with
    `lithe/host/subscriptions/dispose` once background work is disabled; the
    host also releases it automatically when the named workspace context
    closes or when the backend session ends (such as when the plugin is
    disabled or uninstalled).
- `stateDirectory` is private to the plugin and the workspace, outside the
  plugin package and the application bundle. Only `getContext` returns it,
  and creates it then; `listContexts` entries carry every other field and
  create nothing, so listing many windows leaves no directories behind.
  `${stateDir}` is the plugin-wide state. Both survive disabling and
  updating the plugin and are deleted when it is uninstalled.
- The `recentProjects` methods let a plugin read and manage the welcome
  screen's recent projects list. The host owns the list, its ordering,
  deduplication, capacity and persistence; the plugin never reads or writes
  the host's history store. All three are grants of their own, not part of the
  `workspace` service: a host that does not serve one leaves it out of
  `getCapabilities`, and the service grant alone is
  `plugin.host.permissionDenied`. Both permissions require a `backend`
  declaration. Reading exposes the user's whole list, so read and write are
  separate permissions the install confirmation shows apart. No version
  changes: the methods are discovered through `getCapabilities`; a host
  without a handler answers `plugin.host.unavailable`, and a Core that does
  not know a permission refuses the manifest at install with
  `plugin.permission.unknown`.
  - `recentProjects.list` takes no options and answers `{ capacity,
    defaultCapacity, entries }`. `capacity` is the current unpinned retention
    limit and `defaultCapacity` the value that restores the default (20).
    `entries` are in welcome-screen order, pinned first. Each entry carries
    `path`, `lastOpenedAt`, `pinned` and `tags`; a remote project carries
    `remote: { name }` only — its display name, never the connection ID, SSH
    fingerprint, WSL or container route.
  - `recentProjects.edit` applies `{ operations, dryRun? }`. `operations` is a
    non-empty array of `upsert` (`entries: [{ path, lastOpenedAt }]`, local
    absolute paths only), `remove` (`paths`, local paths or remote
    identities), `setPinned` (`path, pinned`) and `setTags` (`path, tags`, at
    most 16 labels of at most 64 bytes). The whole batch is atomic: every
    operation runs in order on the latest list, then ordering and capacity
    apply once, so an early operation is never trimmed before a later
    `setPinned` names it. A path already listed keeps the newer time and its
    pin and tags on `upsert`; `remove`, `setPinned` and `setTags` ignore a path
    the list does not hold. A plugin cannot create a remote project: `upsert`
    refuses a `remote:` identity, and an existing remote project only accepts
    `remove`, `setPinned` and `setTags`. The total paths across all operations
    is at most 1024, and the request obeys `hostRequestBytes`. `dryRun: true`
    computes the same `{ added, removed }` without saving or publishing.
  - `recentProjects.setCapacity` takes `{ capacity, dryRun? }` with `capacity`
    1-200; pass `defaultCapacity` from `list` to restore the default. It
    answers `{ capacity, removed }`. Lowering the limit trims the unpinned
    projects beyond it at once (pinned projects are unaffected) and the host
    discards their metadata, so a plugin should preview with `dryRun` and let
    the user confirm the `removed` paths first. The host persists the value
    and uses it for every recent-projects reduction; the change reaches every
    window. `dryRun: true` computes without saving or publishing.
  - The list is global to the application, not per workspace: the requests
    name no context, and a save reaches every window through the host's own
    history publication. A storage failure is `plugin.host.failed`; the host
    writes atomically, so a failure leaves the previous list. An unknown
    top-level option is `plugin.host.unsupportedOption` naming the option; a
    malformed request is `plugin.host.invalidParams`.
- A page call may name its context: `lsp.functionRequest.context`
  (`{ contextID, generation }`) reaches the backend as
  `params.context` of `lithe/function/invoke`. A malformed reference is
  `plugin.function.invalidParams`. The host fills it from the page's window.
- A host failure may carry a code and details:
  `lsp.hostResponse.error: { message, code?, details? }`. Core passes these
  codes to the backend, each with its own JSON-RPC error code so a backend
  can branch on the number alone; any other code, or no code, gives
  `plugin.host.failed`. `details` is an object of at most 4 KiB serialized
  (for example `{ currentVersion }` with `versionConflict`, or
  `{ retryAfterMilliseconds }` with `rateLimited`); it reaches the backend as
  `error.data.details`. Details that are not an object, or larger, are
  dropped; the failure itself still reaches the backend.
  `fixtures/backend/function-protocol.json` (`hostFailures`) lists the
  mapping.

  | Code | JSON-RPC | Meaning |
  | --- | --- | --- |
  | `plugin.host.unavailable` | `-32601` | The host offers no such service or method |
  | `plugin.host.invalidParams` | `-32602` | Params malformed or out of range |
  | `plugin.host.failed` | `-32603` | Any other failure |
  | `plugin.host.cancelled` | `-32800` | The request was cancelled |
  | `plugin.host.permissionDenied` | `-32010` | Permission not declared, or the user withheld consent |
  | `plugin.host.contextExpired` | `-32011` | The context is closed or its generation replaced |
  | `plugin.host.authorityUnsupported` | `-32012` | The service does not support the workspace authority |
  | `plugin.host.versionConflict` | `-32013` | A document or resource version differs from the expected one |
  | `plugin.host.limitExceeded` | `-32014` | A host limit was exceeded |
  | `plugin.host.timeout` | `-32015` | The host's deadline passed |
  | `plugin.host.notFound` | `-32016` | The named resource does not exist |
  | `plugin.host.readOnly` | `-32017` | The resource or workspace cannot be written |
  | `plugin.host.unsupportedOption` | `-32018` | The host does not implement a requested option; `details.option` names the field |
  | `plugin.host.preconditionFailed` | `-32019` | A state the request requires does not hold, such as a missing user confirmation |
  | `plugin.host.busy` | `-32020` | The resource is in use; retry later |
  | `plugin.host.rateLimited` | `-32021` | Too many requests in a period; retry after `details.retryAfterMilliseconds` when given |
  | `plugin.host.languageServerUnavailable` | `-32022` | The plugin's language server is not running for the context, or stopped while the request was in flight |
  | `plugin.host.languageServerError` | `-32023` | The language server answered with a JSON-RPC error; `details` is `{code, message}` |
  | `plugin.host.methodNotDeclared` | `-32024` | The method, or the `workspace/executeCommand` command, is not in the server's declared session |
  | `plugin.host.toolUnresolved` | `-32025` | A tool definition the request names resolves to no executable for this workspace; `details` is `{ tool, reason }`, `reason` being `notFound` (no candidate of the four layers meets the definition and its minimum version) or `unusable` (a chosen executable cannot be used) |
  | `plugin.host.foreignContribution` | `-32026` | The named server or contribution belongs to another plugin |
  | `plugin.host.remoteDisconnected` | `-32078` | The connection to the remote host was lost while the operation ran; whether it took effect on the host is unknown, and the backend asks again once the context is current |
  | `plugin.host.platformUnavailable` | `-32079` | The plugin has no package or managed runtime for the remote host's `platform`, so the process the request needs cannot run there |
  | `plugin.host.alreadyExists` | `-32080` | The target of a create, copy, rename or save-as already exists; the host never overwrites it |
  | `plugin.host.diskChanged` | `-32081` | The file changed or was deleted on disk after the document read it; nothing was written, and the user chooses which version to keep |

  JSON-RPC reserves `-32768` to `-32000` for the protocol and lets
  implementations define `-32099` to `-32000` as server errors. `-32000`
  to `-32009` stay free for backends' own failures, which many JSON-RPC
  libraries already use from `-32000`, so host codes start at `-32010` and
  grow by one; a code is never reused for another meaning.
- A backend may cancel its own pending host request with `$/cancelRequest`.
  Core answers it at once with `-32800` and `plugin.host.cancelled`, frees
  the slot, and publishes `hostRequestCancelled { hostRequestID }` so the host
  stops the work; a later `lsp.hostResponse` for that ID is
  `invalid_request`. The 17th pending request of a session is
  `plugin.host.limitExceeded`.
- A service that creates a subscription returns a `subscriptionID` of the key
  alphabet; its notifications name it. Ending the session, disabling the
  plugin, or closing the subscription's context disposes it.
- A backend still cannot ask the host to call a function or a domain
  operation (`plugin.function.recursiveCall`), so a page call never waits on
  itself through the host.

### Host notifications

The host tells a backend about changes with JSON-RPC
notifications; the backend answers none of them. The host sends them through
Core with `lsp.hostNotify { sessionId, method, params }`, which returns
`{ delivered }`, `true` for an accepted notification.

| Notification | Params | Granted by |
| --- | --- | --- |
| `lithe/host/workspace/didChangeContexts` | `{ revision }` | `workspace.metadata` |
| `lithe/host/settings/didChange` | `{ context, revision, values }` | `settings.watch`; see [live plugin settings](#workspace-actions-and-live-plugin-settings) |
| `lithe/host/subscriptions/notify` | `{ subscriptionID, sequence, event }` | every plugin-owned session |
| `lithe/host/commands/didRun` | `{ commandID, context? }` | every plugin-owned session |
| `lithe/host/run/didExit` | `{ runID, exitCode?, signal? }` | `run.start` |
| `lithe/host/languageServer/didChangeState` | `{ context, serverID, state, generation }` | `languageServer.request` |
| `lithe/host/languageServer/didReceiveNotification` | `{ context, serverID, generation, method, params?, truncated? }` | `languageServer.request` |

- `didChangeContexts` follows every change `revision` of `listContexts`
  counts; the backend calls `listContexts` for the contexts. A backend that
  starts later reads them itself.
- `subscriptions/notify` carries one `event` object of the named
  subscription. `sequence` starts at 1 and grows by one per subscription, so
  a backend can detect a gap; nothing follows a disposal.
- `commands/didRun` reaches the plugin's backend when the user runs one of
  the plugin's commands. `commandID` is the command's ID; `context`
  (`{ contextID, generation }`) is the window's context when it has one. A
  running backend receives it in order with the other notifications; a
  stopped one is started for it only when it declares
  `onCommand:<commandID>`, and receives it once ready.
- `run/didExit` reports the end of a Run session the backend started with
  [`run/start`](#run-and-debug-sessions). `exitCode` is the
  process's exit status and `signal` (1 to 127) the signal that ended it; both
  are absent when the host lost the process. It is sent once per run, only
  to a session that holds the `run.start` grant.
- `revision` and `sequence` are positive integers, `event` is an object,
  and serialized params are at most `limits.notificationBytes`. Core refuses
  any other method, a service the session is not granted, malformed params,
  a session that is not plugin-owned, or one that is not ready, with
  `invalid_request`. `fixtures/backend/function-protocol.json`
  (`hostNotifications`) holds the cases.

### Extending the host services

Host capabilities are added without a new version, and a backend discovers
them with `getCapabilities` instead of a version number. A later host adds,
without a new version:

- a service with its methods and notifications, granted by a new manifest
  permission, or a method or notification of an existing service;
- an optional field of request params (an *option*) whose absence keeps the
  earlier behavior, or a field of a result, a notification, `details`, or
  `limits`;
- a failure code, which takes the next JSON-RPC number no code of this
  contract uses yet; a number never changes meaning.

A change an existing backend would misread gives `backend` version 1, and the
protocol moves with it: removing or renaming a method, notification, or
field, changing a field's meaning or type, making an option required,
changing a code's number, or weakening an ordering or lifecycle guarantee
above.

So that a backend works with every host:

- It calls a method only when `getCapabilities.services` lists it; another
  is `-32601`, `plugin.host.unavailable`.
- It ignores result, notification, `details`, and `limits` fields it does
  not know, and any `lithe/host/*` notification it does not know.
- Core refuses a field the method does not define with `-32018`,
  `plugin.host.unsupportedOption`, and `details: { option }` naming it, before
  the host sees the request; the backend may retry without that option. A
  service whose params Core does not type answers the same way itself.
- It treats a JSON-RPC number it does not know as a host failure, and
  branches on `error.data.code` when it knows that code.
- A package whose backend needs a new service declares the new permission.
  A host that does not know the permission refuses the package at install
  (`plugin.permission.unknown`), so a permission is never granted or
  ignored silently.

`fixtures/backend/function-protocol.json` (`hostRequests`) holds the
unsupported-option cases.

### Public document, file and window methods

A host that advertises `backend` support implements these methods.
`getCapabilities` lists only the intersection of the plugin's
permission-derived grants and this host's registered method handlers.

Grants in `lsp.startServer.hostServices` for the methods below use **full
method names**, not service names. The `workspace` grant admits only
`listContexts`, `getContext` and `getFolders`; it never grants file reads. The
`credentials` grant admits the three credentials methods. Registering another
handler cannot replace a method already registered.

All methods below require `context: {contextID, generation}`. Resource arguments
use `{rootID, path}` from that plugin's `getFolders` response; paths use `/` and
are relative to the root. A root ID is not a lifetime or an authorization token.
Opening the same folder in two windows creates independent context-owned leases;
closing one does not invalidate the other, and reopening works with generation 1
in its new context. Remote contexts are explicitly refused by these
methods. Unknown options fail before side effects with `unsupportedOption`.

| Methods (prefix `lithe/host/`) | Permission | Params in addition to `context` | Result |
| --- | --- | --- | --- |
| `documents/list` | `documents.read` | none | `{documents:[<summary>]}` |
| `documents/getSnapshot` | `documents.read` | `documentID,offset?,expectedVersion?` | `{document:<summary>, text}` from the dirty live buffer; with `offset` also `nextOffset,byteCount`, see [Reading a long document](#reading-a-long-document) |
| `documents/watch` | `documents.read` | `documentID` | `{subscriptionID}`; events contain `{document:<summary>}`, or `{closed:true}` as the last one; see [Custom editors](#custom-editors) |
| `documents/save` | `documents.save` | `documentID,expectedVersion?` | `{document:<summary>}` after the write, `isDirty:false`; see [Saving documents and changing files](#saving-documents-and-changing-files) |
| `documents/saveAs` | `documents.save` | `documentID,target` (a `{rootID,path}` that does not exist) | `{document:<summary>}` of the new file, opened and selected |
| `documents/close` | `documents.save` | `documentID` | `null` after saving the document and closing its tab |
| `editor/registerActions` | `editor.actions` (+ `documents.read`) | `id,function,selector` | `{subscriptionID}`; independent editor actions, see below |
| `editor/registerProviders` | `editor.providers` (+ `documents.read`) | `id,selector,providers` | `{subscriptionID}`; editor language-feature providers, see below |
| `editor/getActive` | `documents.read` | none | summary of the foreground text tab, or `null` |
| `editor/getSelections` | `documents.read` | `documentID` | `{documentID,version,selections:[{anchor,active}],primaryIndex,supportsEditSelections?}` |
| `editor/applyEdits` | `editor.edit` | `documentID,expectedVersion,edits:[{range,text}],selectionBefore?,selectionAfter?` | `{documentID,version,applied}` |
| `editor/replaceSelections` | `editor.edit` | `documentID,expectedVersion,selections:[{anchor,active}],replacements:[string]` | same; one replacement for all selections or one per selection |
| `editor/insertText` | `editor.edit` | `documentID,expectedVersion,at,text` | same |
| `workspace/readDirectory` | `workspace.files.read` | `resource,cursor?,limit?` | `{entries:[{name,resource,kind}],nextCursor}` |
| `workspace/stat` | `workspace.files.read` | `resource` | `{resource,kind,size,modifiedMilliseconds}` |
| `workspace/readFile` | `workspace.files.read` | `resource,maximumBytes?` | `{resource,source:"disk",byteCount,isTruncated,identity,text?,encoding?,base64?}` |
| `workspace/watch` | `workspace.files.watch` | `resource,recursive?` (default false) | `{subscriptionID}`; events contain `{rootID,changedPaths,requiresRescan}` |
| `workspace/findFiles` | `workspace.search` | `resource` naming the root (`path:""`), `query,fileMask?,cursor?,limit?` | `{matches:[<resource>],nextCursor,isTruncated,source:"disk"}` |
| `workspace/create` | `workspace.files.write` | `resource,kind` (`file`, `directory` or `symlink`), `text?` (files only), `linkTarget` (symlinks only) | `{resource,kind}`; never overwrites |
| `workspace/rename` | `workspace.files.write` | `resource,target` | `{resource}` of the target; open documents follow |
| `workspace/copy` | `workspace.files.write` | `resource,target` | `{resource}` of the copy; never overwrites |
| `workspace/trash` | `workspace.files.write` | `resource` | `null` after moving it to the system trash |
| `workspace/findText` | `workspace.search` | root `resource,pattern,fileMask?,caseSensitive?,wholeWords?,regularExpression?,cursor?,limit?` | same envelope, matches `{resource,line,preview,range:null}`; the upstream search owner currently reports lines, not exact match spans |
| `workspace/registerSearchProvider` | `workspace.searchProviders` | `id,title,function,icon?,includeInAll?` | `{subscriptionID}`; registers a custom Search Everywhere provider for the workspace context (local only; see below) |
| `editor/open`, `editor/reveal` | `editor.open` | `resource,activation?` (`select` or `background`), `range?,tab?` (`regular` only) | document identity/version and state, `wasAlreadyOpen,windowIsForeground,appliedSelection` |
| `editor/openView` | `editor.open` | `viewID` of a tool window this plugin declares, `title?`, `key?` | `{opened:true}`; see [Workflow host methods](#workflow-host-methods) |
| `window/showView` | `window.show` | `viewID` of a tool window this plugin declares, or, without `context`, of a window in `ui.windows` | `{shown:true}`; see [Showing a window](#showing-a-window) |
| `preview/openHTML`, `preview/openMarkdown` | `preview.open` | `resource` or inline `id,title,text`; `presentation?`, `range?` | open result plus `usesLiveBuffer:true,presentation`; see [Workflow host methods](#workflow-host-methods) |
| `browser/openExternal` | `browser.open` | exactly one of HTTP(S) `url` or HTML `resource`; `unsaved?` (`openSavedFile` or `requireSaved`) for a resource | `{opened:true,source:"web"|"disk",hasUnsavedChanges?}` |
| `window/showInformation`, `window/showWarning`, `window/showError` | `window.messages` | `text,actions?` | `{selectedIndex}`; zero-based, or `null` on dismissal |

A document summary has `documentID,version,path,languageID,isReadOnly,isDirty,
encoding,lineEnding`. `path` is workspace-relative or null for a document outside
the root; `languageID` may be null. Positions `{line,column}` are one-based UTF-16;
ranges `{start,end}` are half-open and cannot split a surrogate pair. Selections
keep anchor/active direction. Batches are atomic and one editor undo step. Stale
versions, read-only buffers, pending editor synchronization and IME composition
are refused. Background documents without a mounted editor can be listed/read,
but edits/selections may return `busy`; opening a foreground tab does not imply
that its web editor is already ready. Retry reads after readiness, not edits
blindly. `editor.open/reveal` currently applies a range's start as a caret and
reports `{kind:"caret",line,column}`, not a fabricated full selection.

An editor with its own caret may supply [both primary selections](editor-edit-selections.schema.json)
on `editor/applyEdits` when `editor/getSelections` reports `supportsEditSelections: true`.
`selectionBefore` describes the buffer at `expectedVersion` and becomes the undo
selection. `selectionAfter` describes the result of the complete batch after
line-ending normalization and becomes the current selection. Both preserve
anchor/active direction. A missing partner, an empty batch with selections or
an invalid endpoint rejects the entire operation with `plugin.host.invalidParams`.
An unchanged result leaves selection and history alone. Omit both to keep the
host's usual caret placement. Older hosts reject unknown request fields. If
support is absent, omit the fields or disable operations requiring restoration.
After a document notification, read selections for the same document and version
as the new snapshot. A notification alone does not identify an undo or redo.

Limits: snapshots and file reads expose at most 128 KiB of source text/bytes per
call; an oversized snapshot without `offset` returns `limitExceeded`, file reads
report truncation.
This leaves room for worst-case JSON escaping under the 1 MiB serialized host
request/result budget. Batches contain at most 1,000 edits/selections. Directory
pages default to 200 and cap at 1,000; search pages default to 100 and cap at 200,
with the search owner's overall 200-result cap. Explicit file reads use
component-wise `O_NOFOLLOW`; listings omit symlinks. Hidden-file rules affect
listing/search/watch, not authorization for explicit reads. Open/browser paths
retain the existing canonical containment checks and their documented
check-to-open race; native backends are not OS-sandboxed.

Workspace disk reads (API-06) require exactly `{rootID,path}`. `path` is at
most 4096 UTF-8 bytes, uses `/`, and has no empty, `.` or `..` component,
backslash, absolute prefix or NUL. On Windows, reserved device names, alternate
data streams, trailing dots/spaces and other non-storable names are refused.
`path:""` names the root for `readDirectory` and `stat`, but not `readFile`.

#### Reading a long document

`documents/getSnapshot` answers the whole text while it is at most 128 KiB of
UTF-8, and `limitExceeded` otherwise. With `offset` it answers a part instead,
however long the text is:

- `offset` is a position in the text, in UTF-8 bytes. Start with `0`.
- The answer adds `byteCount`, the length of the whole text, and `nextOffset`,
  where the next part starts, or `null` after the last one. A part holds at most
  128 KiB and never ends inside a character. Joined, the parts are the text.
- `expectedVersion` is required with an `offset` above `0`: pass the `version` of
  the first part's `document`. If the text has changed since, the answer is
  `versionConflict`, and the plugin starts again from `0`. Parts of two versions
  are never mixed.
- An `offset` past the end or inside a character is `invalidParams`.

`expectedVersion` also works without `offset`. A host that does not know these
options answers `unsupportedOption` or `invalidParams`; the whole text is then
the only way to read. To support both, ask for the whole text first, and read in
parts after `limitExceeded`.

```json
{"context": {"contextID": "w1", "generation": 1}, "documentID": "d1", "offset": 131072, "expectedVersion": 7}
```

#### Custom search providers (`workspace/registerSearchProvider`, API-08)

A plugin backend with permission `workspace.searchProviders` (requires `backend`)
may register up to 8 custom Search Everywhere providers per workspace context via
`lithe/host/workspace/registerSearchProvider`:

- `context`: workspace context reference (`{contextID,generation}`). Remote
  contexts are currently rejected with `plugin.host.authorityUnsupported` (-32017).
- `id`: registration ID (1–128 ASCII letters, digits, `.`, `_`, `:` or `-`),
  unique per `(plugin, context)`. Duplicate IDs fail with
  `plugin.host.preconditionFailed` (-32012); exceeding 8 registrations fails with
  `plugin.host.limitExceeded` (-32013).
- `title`: non-empty display name of at most 64 UTF-8 bytes without control
  characters, localized by the plugin for the host UI locale.
- `function`: a function ID registered on the calling backend session (otherwise
  `plugin.host.preconditionFailed`).
- `icon` (optional): one of the host icon IDs (`search`, `plugin`, `database`,
  `services`, `terminal`, `run`, `debug`, `settings`, `git`, `problems`,
  `tool-window`); omitted defaults to `search`.
- `includeInAll` (optional boolean, default `true`): whether items also merge into
  the `All` tab of Search Everywhere (toggleable in `All`'s filter).

Registration returns `{subscriptionID}`. Disposing the subscription via
`lithe/host/subscriptions/dispose`, ending the backend session, or closing/replacing
the workspace context removes the provider.

When the user searches in Search Everywhere (on `All` with the provider enabled or
on the provider's tab), the host invokes `function` via `lithe/function/invoke`
with `{query, limit, locale}` under a host-owned timeout (1500 ms) and cancels the
call when the query changes or Search Everywhere closes. The function answers
`{items: [...]}` (at most 100 items), where each item has:

- `id`: non-empty opaque ID (≤ 256 UTF-8 bytes, no control characters; duplicates
  keep the first occurrence).
- `title`: non-empty primary display label (≤ 256 UTF-8 bytes, no control characters).
- `subtitle` (optional): secondary context (≤ 512 UTF-8 bytes, no control characters).
- `badge` (optional): short prefix badge (≤ 24 UTF-8 bytes, no control characters).
- `target`: either
  - `{kind:"file", path, line?, column?}` where `path` is a `/`-separated
    workspace-relative path (≤ 1024 bytes, no leading/trailing `/`, `\`, `:`, `.`,
    `..`, or control characters) and `line`/`column` are 1-based positive integers
    (`column` requires `line`); or
  - `{kind:"function", function, data?}` naming a function on the same plugin
    session with optional opaque JSON `data` (≤ 16 KiB serialized), invoked by the
    host via an opaque key with `{itemID, data}` when the user activates the item.

Core (`plugins.searchProviders.decode`) validates the answer, computes deterministic
matching degrees and UTF-16 `nameMatchRanges` against `query` using the shared
Search Everywhere matcher (keeping provider semantic matches below lexical hits),
and truncates to `limit`. Timeouts, errors, stale answers, and malformed replies
are dropped from the UI and recorded at the host boundary. No new protocol version
or error codes are introduced; backends check `lithe/host/getCapabilities` before
calling, and older hosts return `plugin.host.unavailable` (-32601).
Unknown top-level or resource fields return `unsupportedOption`; malformed
paths, cursors and bounds return `invalidParams`. Missing roots/entries return
`notFound`, filesystem access failures and attempted link traversal return
`permissionDenied`, and other I/O failures return `failed`. Remote contexts
return `authorityUnsupported` before any local I/O.

`readDirectory.limit` is an integer in 1–1000 (default 200). Entries are ordered
by their UTF-8 name bytes, omit symbolic links/reparse points, names that cannot
be represented as a resource, and the workspace's effective hidden rules.
A page may be shorter than `limit` to respect the serialized response budget.
`nextCursor` is an opaque string, or null when exhausted. It is bound to the
root, directory and filters, and resumes strictly after the last returned name;
changing a directory between pages can omit newly inserted earlier names. It
is a live listing, not a retained snapshot. `stat` reports the leaf itself
(`file`, `directory`, `symlink` or `other`), with byte `size` and epoch
`modifiedMilliseconds` (null when unavailable); no ancestor link is followed.

`readFile.maximumBytes` is an integer in 1–131072 (default 131072).
`byteCount` counts the returned raw prefix bytes. `isTruncated` is true when
at least one additional byte was observed. `identity` is
`{sha256,byteCount,isTruncated}`, where `sha256` is lowercase SHA-256 of exactly
the returned bytes, never a claim about an unread suffix or an atomic whole-file
snapshot. Valid UTF-8 containing no control characters other than tab, CR and
LF returns `text` and `encoding:"utf-8"`, preserving any UTF-8 BOM. Every other
prefix returns standard `base64` instead, including UTF-8 cut mid-character.
Exactly one of `text` and `base64` is present. Only regular files can be read;
there is no buffer fallback, encoding guessing or lossy substitution. Unix
opens every plugin-supplied component relative to a held directory descriptor
with `O_NOFOLLOW`; Windows rejects reparse points and holds directory ancestors
without write/delete sharing until the operation finishes.

Workspace search and watches (API-07/08) use the same strict resource paths,
local authority and no-follow policy as disk reads. Unknown fields are
`unsupportedOption`; malformed flags/bounds/queries/cursors and invalid regex
are `invalidParams`. A missing target is `notFound`, access/link traversal is
`permissionDenied`, and other I/O failures are `failed`.

- `findFiles` and `findText` require a root resource (`path:""`). `query` or
  `pattern` must contain 1–4096 UTF-8 bytes; `fileMask` has a 4096-byte maximum
  and is a comma-separated list of basename globs such as `*.md,*.txt`.
  File-name search is case insensitive. Text search defaults all flags to false
  and uses the existing workspace matcher's literal/regex semantics; regex mode
  uses the expression's own word boundaries. Pages default to 100 and accept
  1–200, with at most 200 results across continuations. Results sort by UTF-8
  path bytes then one-based line. Text results contain one hit per line,
  `range:null`, and a trimmed preview capped at 500 characters. Search reads
  disk only, applies effective hidden/indexing/Git-ignore rules, never follows
  links, omits binary/undecodable files, and uses the existing search text
  decoder. A text file is limited to 2 MiB and directory depth to 128. These
  omissions or the overall hit cap set `isTruncated:true`; no exact count is
  claimed. A page may be smaller than requested to fit the response budget.
  `nextCursor` is null on exhaustion; it binds root, query/options and effective
  policy and resumes after the last result without a retained snapshot.
  Page size may change, but changing the query or policy invalidates the cursor.
- `watch` accepts an existing regular file or directory and defaults `recursive`
  to false. File watches observe replacement/removal of that file; directory
  watches observe immediate entries or the subtree when recursive. Events carry
  root-relative, sorted and deduplicated `changedPaths` with the calling
  plugin's `rootID`. Hidden entries and linked descendants are omitted.
  Native streams may coalesce changes, report directories instead of every
  descendant, or lose names; `requiresRescan:true` means reread the watched
  scope. Registration emits an initial rescan event to close the setup gap.
  A batch has at most 1000 paths and 900 KiB; overflow also requests rescan.
  At most 16 limited native subscriptions may be held by a backend session;
  excess registration returns `limitExceeded`. Disposal is idempotent and
  checked against the caller's plugin/session. Context closure, backend exit
  or plugin stop releases the stream; notifications stop before disposal
  returns. If the workspace root is deleted or replaced, the host emits a final
  rescan and releases the old stream; register again after rereading the scope.
  Sequence starts at 1, increments per emitted notification, and never
  transfers to a replacement session/context. Registration and notifications
  use native filesystem events, with no idle polling or filesystem writes.

Machine host requests have a 30-second host deadline. User-choice messages wait
until the user answers, the request is cancelled, or the context/session closes.
Messages retain the per-plugin/window rate and queue limits (5/10 seconds,
3 pending per plugin, 10 per window, 2,000 text characters, 3 actions of 40
characters). Session exit revokes grants and cancels requests/subscriptions;
old session callbacks cannot affect a replacement. Closing a context cancels its
requests with `contextExpired`. Notifications have a 128-entry per-session queue;
context revisions coalesce to the latest, and overflow ends the session instead
of allowing unbounded memory or silently losing commands. Notification/response
writes share the process write watchdog and stop cleanup with function requests.

Cancellation or timeout **does not promise rollback**: an edit or external open
may already have committed. The SDK must not replay a mutation on these failures.
On `versionConflict`, reread and recompute; on `contextExpired`, resolve the
original target again, never substitute the focused window. `busy`/`rateLimited`
may be retried with bounds; `permissionDenied`/`readOnly` need user intervention.

### Workflow host methods

All requests below use `lithe/host/` and a live `context: {contextID,generation}`.
Each permission requires `backend` and grants only its listed methods; aggregate
service names do not grant them. Discover availability with `getCapabilities`.
Unknown fields return `plugin.host.unsupportedOption`; wrong shapes, values,
IDs or budgets return `plugin.host.invalidParams` before native side effects.
Machine requests use the existing 30-second deadline. Quick pick and input box
wait for the user without a machine deadline; cancellation, session end or
context closure removes the queued prompt. Input shares window-message queue
and frequency limits. Native hosts must own all tasks and release their leases.

| Method | Permission | Fields besides `context` | Result |
| --- | --- | --- | --- |
| `window/showQuickPick` | `window.input` | `items`, `title?`, `placeholder?`, `canPickMany?` | `{selectedIDs:[id]}` or `null` when dismissed |
| `window/showInputBox` | `window.input` | `title?`, `prompt?`, `placeholder?`, `value?`, `password?` | `{value:string}` or `null` when dismissed |
| `settings/watch` | `settings.watch` | none | `{revision,values}` and subsequent [`settings/didChange`](#workspace-actions-and-live-plugin-settings) notifications |
| `workspace/requestTrust` | `workspace.requestTrust` | none | `{trusted:boolean}`; only the host can ask the user and change trust |
| `workspace/openFolder` | `workspace.openFolder` | `path?` (absolute local folder; omit for the host picker) | `{opened:boolean}` |
| `window/openSettings` | `window.openSettings` | `target` (`settings`, `plugin` or `marketplace`), `pluginID?` (only for `plugin`, defaults to caller) | `{opened:true}` |
| `editor/showWorkspaceChanges` | `editor.open` | none | `{opened:true}`; show changes across the workspace, not a single diff |
| `window/setViewBadge` | `window.show` | `viewID`, `target` (`toolWindow` or `editorTab`), `key?` (editor tab only), `visible:boolean` | `null` |
| `window/showView` | `window.show` | `viewID`; may omit `context` | `{shown:true}`; see [Showing a window](#showing-a-window) |
| `preview/openMarkdown`, `preview/openHTML` | `preview.open` | exactly one of `resource` or `text`; inline also requires `id,title`; `presentation?`, `range?` | open result plus `usesLiveBuffer:true,presentation` |
| `editor/showDiff` | `editor.open` | `original,modified`, `title?`, `originalTitle?`, `modifiedTitle?` | `{opened:true}` |
| `editor/openView` | `editor.open` | `viewID`, `title?`, `key?` | `{opened:true}`; see [Editor views of a plugin window](#editor-views-of-a-plugin-window) |
| `ai/generate` | `ai.generate` | `prompt`, `system?` | `{text}`; see [One-shot text generation](#one-shot-text-generation) |
| `git/stagedChanges` | `git.staged.read` | `maximumCharacters?` | `{repositories,token}`; see [Staged changes and commit actions](#staged-changes-and-commit-actions) |
| `git/repositories` | `git.repositories.read` | none | `{repositories}`; see [Repositories and worktrees](#repositories-and-worktrees) |
| `views/refresh` | `views.refresh` | `instance` of an open view | `{refreshed:true}` |
| `views/notify` | `views.refresh` | `topic`, optional `payload` (non-null JSON ≤4 KiB); may omit `context` | `{notified:integer}` |
| `output/create` | `output.write` | `name` | `{channelID}` |
| `output/append` | `output.write` | `channelID,text` | `null` |
| `output/clear`, `output/show`, `output/dispose` | `output.write` | `channelID` | `null` |
| `progress/create` | `window.progress` | `title,cancellable?` | `{progressID,subscriptionID}` (the same ID) |
| `progress/report` | `window.progress` | `progressID,message?,percentage?` | `null` |
| `progress/end` | `window.progress` | `progressID` | `null` |
| `statusBar/setItem` | `statusBar.write` | `id,text,tooltip?,commandID?,priority?` | `{id}` |
| `statusBar/removeItem` | `statusBar.write` | `id` | `null` |
| `clipboard/readText` | `clipboard.read` | none | `{text}` |
| `clipboard/writeText` | `clipboard.write` | `text` | `null` |
| `workspace/reveal` | `workspace.reveal` | `resource` | `null` |
| `workspace/setDirectoryTypes` | `workspace.directoryMarks` | `types` (`[{id,name,tag?,icon,color,tintBg?,tintText?,inheritBg?,excludeIndexing?,readOnlyHint?,matchGlob?}]`, max 32; `id` starts with `plugin.`) | `{count}` |
| `workspace/setDirectoryMarks` | `workspace.directoryMarks` | `marks` (`[{path,role,color?}]`, max 500; `role` is a built-in role or `plugin.*` type ID) | `{count}` |
| `network/request` | `network.request` | `url,method?,headers?,body?,timeoutMilliseconds?,maximumResponseBytes?` | `{status,headers,body,encoding}` |
| `network/download` | `network.request` | `url,path,headers?,timeoutMilliseconds?,maximumBytes?,sha256?` | `{subscriptionID}` |
| `themes/register` | `themes.register` | `themes` | `{subscriptionID}`; see [Runtime themes](#runtime-themes) |

Quick-pick `items` contains at most 1000 objects `{id,label,description?,detail?,picked?}`.
IDs are unique credential keys (1–128 ASCII letters, digits, `.`, `_`, `:`, `-`).
Label/description allow 512 UTF-8 bytes, detail 1024; labels are nonempty.
Filtering matches every case-insensitive query word against label/description/detail
and keeps source order and stable IDs. Multiple selection returns IDs in source
order. No selection returns an empty array. The query is at most 1024 bytes.
Input text is at most 16 KiB; password fields are masked and reject nonempty
prefills. Empty accepted text differs from dismissal. Titles/placeholders are
at most 512 bytes, input prompt 2048; all are single-line without control characters.
Secrets and input values never enter logs or host history.

Inline previews and each diff side allow 128 KiB of UTF-8; inline IDs use the
same credential-key alphabet and titles are nonempty, single-line, at most 256
bytes. Diff titles are optional and at most 256 bytes. Inline previews are
read-only, keyed within the requesting session and context, and remain until
the user closes the tab or context. They do not write workspace files or bundle
resources. A new call with the same ID updates its tab. Inline Markdown cannot
resolve local or relative resources; inline HTML serves only its supplied
page and cannot read adjacent local files. Remote web content follows the
existing preview policy. Resource previews use the live editor buffer. Markdown
resources require `.md`, `.markdown` or `.mdown`; HTML resources require `.html`,
`.htm` or `.xhtml` (case-insensitive), otherwise `unsupportedOption` is returned
before opening an editor tab.
`presentation` defaults to `editorAndPreview`, or is `previewOnly`; `range`
uses the normal one-based UTF-16 range and reveals its start as a caret.
A missing native WebView may return `unsupportedOption` for HTML.

Output, progress and status resources are session/context owned. There are at
most 16 active limited registrations per backend session, shared with other
limited registrations; overflow is `limitExceeded`. Foreign, expired or
already removed workflow IDs return `notFound`. Context closure, disable,
update and backend end release their UI resources. Output name and progress
title are nonempty, single-line, at most 256 bytes. Output transfers contain
at most 128 KiB; completed lines and unfinished tails retain at most 16 KiB
per line, 4000 lines and 512 KiB per channel, dropping oldest content at UTF-8
boundaries. `clear` also clears the unfinished line. `show` selects its channel.
Progress `message` is at most 1024 bytes and `percentage` is finite in 0–100;
omitted report fields keep their previous value. User cancellation emits one
`subscriptions/notify` with `{subscriptionID,sequence:1,event:{cancelled:true}}`;
further reports return `cancelled`, and the backend must end or dispose it.
`subscriptions/dispose` also ends progress; SDK `progress.end` releases the
local event route. Status IDs are opaque and namespaced by session/context;
text is nonempty and at most 256 bytes, tooltip 1024, priority an integer in
-1000–1000 (default 0). Higher priority displays first, ties use host-stable IDs.
A `commandID`, if present, names a command declared by the same plugin.

`workspace/setDirectoryTypes` and `workspace/setDirectoryMarks` each replace
the whole list this session registered in this context: a new call overwrites
the previous list and an empty list removes it. Each method holds one of the
16 limited registrations from its first call; context closure, disable, update
and backend end remove what it registered. Nothing is persisted or written to
project files. `count` is the number of entries in the call. A type has a
unique `id`: `plugin.` followed by lowercase ASCII letters, digits, `.`, `_` or
`-`, at most 64 bytes in total. `name` is nonempty after trimming, single-line,
at most 64 bytes; `tag` is at most 24 bytes; `icon` is one of `folder`,
`sources`, `tests`, `resources`, `generated`, `excluded`, `star`, `book`,
`archive`, `database` or `gear`; `color` is `#rrggbb`. `matchGlob` is at most
256 bytes of comma-separated patterns with `*`, `?` and `**`; a pattern with a
`/` matches the workspace-relative path, one without matches the directory name.
A mark has a unique workspace-relative `path`: nonempty, at most 1024 bytes,
`/`-separated, without a leading or trailing `/`, an empty, `.` or `..`
segment, `\`, `:` or a control character. Its `role` is `plain`, `sources`,
`tests`, `resources`, `testResources`, `generated`, `excluded`, `package` or a
`plugin.*` ID, which may name a type another plugin registers; a mark whose type no live
session registered displays as a plain folder. `color` is optional `#rrggbb`.

The host merges every live registration below the user's own marks, colors and
cancelled exclusions and the project's shared directory rules, and above
glob-matched types and `.gitignore`. When two plugins register the same type ID
or mark the same path, the registration of the plugin whose ID sorts first wins.
A directory marked `excluded`, or with a type whose `excludeIndexing` is true,
leaves indexing and project search; so does a directory such a type's
`matchGlob` matches. The permission prompt states this. Users may also assign a
plugin type from the project tree; that assignment is the user's own mark and
remains after the plugin stops.

`views/refresh` only invalidates that plugin/session/context's visible instance;
unknown or closed instances return `notFound`. Refreshes coalesce with in-flight
calls and retain the old view until a valid result arrives.

`views/notify` (API-13) broadcasts a lightweight state-change or invalidation
notification from a plugin's backend to that plugin's own open
[native library views](#native-library-views). It requires the existing
`views.refresh` permission and its own individual method grant
(`lithe/host/views/notify`). `topic` is a credential-key string (1–128 ASCII
letters, digits, `.`, `_`, `:`, `-`, such as `account`, `auth`, or
`preferences`). `payload` is optional: when omitted, views receive an empty
payload; when present, it must be a non-null JSON value whose compact UTF-8
encoding is at most 4096 bytes (`plugin.host.invalidParams` otherwise). Unknown
fields fail with `plugin.host.unsupportedOption`. When `context` is omitted, the
host notifies every open native view of the calling plugin across workspaces and
settings regions; when `context` is provided, the host verifies the workspace
context and notifies only open native views of that plugin scoped to that
workspace. The result `{notified}` is the count of open native views that
accepted the notification (`0` when none are open or none export the optional
notification hook; this is not an error). Hosts coalesce pending notifications
per view by `topic` (keeping the latest payload for up to 32 distinct pending
topics, dropping the oldest topic on overflow) and deliver them on the view's UI
thread before its next draw without waking hidden pages. Notification payloads
never enter host logs. Older hosts that do not register `lithe/host/views/notify`
omit it from `lithe/host/getCapabilities` and return `plugin.host.unavailable`
(`-32601`).

Tree items may set
`hasChildren:true` before their children are available. Expanding/collapsing
sends `{event:"expand",node,item,value:boolean}`. A tree may set an opaque
`cursor` (at most 256 bytes). Near its last eight visible rows, the host sends
`{event:"loadMore",node,cursor}`. The backend returns the entire retained
range or patches it; the host never treats a result as an append-only page.
Automatic loading stops if the cursor repeats or the top-level item count
does not grow. No cursor means exhaustion. Failures retain the tree and require
explicit Retry. Item IDs retain expansion/selection across replacement and
refresh. Refresh invokes the view with `event:"refresh"` and the same instance.
Existing view size, depth and item budgets still apply to the retained range.

Clipboard text is at most 128 KiB; oversized reads return `limitExceeded` rather
than truncate. No clipboard value is logged. `workspace/reveal` and resource
browser/preview calls require a local, contained `{rootID,path}`; they reuse
open-path canonical containment checks and their documented check-to-open race,
not the stronger explicit file-read handle guarantee. Browser resources must
be existing regular HTML files. `unsaved` defaults to `requireSaved`, which
returns `busy` for a dirty/saving document; `openSavedFile` opens disk content
and returns `hasUnsavedChanges`. The browser result uses `source:"disk"`.
Neither choice silently saves. A URL request cannot include `resource` or
`unsaved`, uses `source:"web"`, and accepts only HTTP(S) without userinfo.

`network/request` runs on the desktop machine and uses its proxy configuration
and platform certificate roots. It grants outbound HTTP(S), including local
services; it does not grant file, process, browser-cookie, keychain or identity
access. There is no shared cookie jar and no inherited browser authorization;
plugins explicitly supply any Authorization/Cookie header from their own
credentials. URL limit is 8192 bytes, no userinfo, control characters or fragment.
Methods are GET (default), POST, PUT, PATCH, DELETE, HEAD, OPTIONS.
At most 64 headers have token names up to 128 bytes and values up to 8192;
CR/LF/NUL and Host, Connection, Content-Length, Transfer-Encoding,
Proxy-Authorization, Proxy-Connection, Upgrade, Trailer and TE are refused.
The body is UTF-8, at most 128 KiB. Timeout is an integer 1–30000 ms (default
30000); response headers are bounded to 16 KiB by the transport; response body budget is 1–131072 bytes (default 131072). Redirects are
returned without following, so secrets do not cross origins. HTTP 4xx/5xx are
normal responses. `headers` maps names to arrays of strings; `body` is a string
with `encoding:"utf8"` for valid UTF-8, otherwise standard `base64`.
Oversized responses return `limitExceeded`; transport errors are `failed` with
no URL/query/header/body details. Cancellation and timeout use the existing
`cancelled` and `timeout` codes. Closing context/session cancels in-flight I/O.
Remote backend callers may request desktop HTTP; resource operations still
refuse remote authority. Authentication sessions are not part of this method.

`network/download` writes the body of a GET request to a file, for content
that does not fit in a message. URL and header rules are those of
`network/request`, including what it grants.

- `path` is a portable relative path of at most 1024 bytes below the
  context's `stateDirectory`; missing parent directories are created.
  Names Windows cannot store are refused on every system, and so is a path
  that leaves the directory through a link. A file already there is replaced
  only after the whole download succeeded.
- `timeoutMilliseconds` covers the whole download: 1–3600000, default 600000.
  `maximumBytes` is 1–4294967296, default 536870912. `sha256` is the expected
  digest in 64 lowercase hexadecimal digits.
- The method returns at once. Progress and the one final event arrive through
  `lithe/host/subscriptions/notify`; `subscriptions/dispose` cancels the
  download, and so do closing the context and the session. Nothing is sent
  after disposal or after the final event, which also ends the subscription.
- Redirects are followed, at most 10, never from HTTPS to HTTP. A redirect to
  another origin keeps only the plugin's `Accept`, `Accept-Encoding`,
  `Accept-Language` and `User-Agent` headers, so credentials stay with the origin they were for.

| `state` | Other fields |
| --- | --- |
| `progress` | `receivedBytes`, and `totalBytes` when the server states it; at most about twice a second |
| `finished` | `status`, `headers`, `path` (absolute), `bytes`, `sha256` |
| `failed` | `code` and `message` as of a failed host call, `reason?`, `status?` |

`reason` is `httpStatus` when the final answer is not 2xx (`status` holds it),
`checksumMismatch`, or `network`. A failed, cancelled or timed-out download
leaves no file of its own and keeps an earlier one. One larger than
`maximumBytes` is `limitExceeded`, and so is a fifth download at a time in one
session, which the method itself refuses. The host asks for the content without
a content encoding, so the file, the sizes and the digest are those of the
bytes the server publishes. Errors and logs hold no URL, query or header.

#### Workspace actions and live plugin settings

All actions target the supplied live context, never the focused window. The
host rechecks its generation after user interaction and before acting. Use
`getCapabilities` before calling; a missing method means no action. Older
strict hosts may reject unknown permissions or manifest fields: omit them
when targeting those hosts. No protocol or capability version changes.

- `workspace/requestTrust` never accepts a decision, prompt, path or reason.
  Only the host may identify the caller, present its normal trust UI to the
  user and persist an explicit confirmation for that workspace. Already
  trusted answers true without prompting; refusal or dismissal answers false.
  Never infer trust from making this request. Existing `workspace/didChangeContexts`
  and `workspace/getContext` remain authoritative for subsequent changes.
- `workspace/openFolder` uses the host directory picker or offers the supplied
  absolute host-native path (1–4096 UTF-8 bytes, no control characters) for
  explicit user confirmation. The host validates the directory, applies its
  usual unsaved-work and independent trust checks and chooses the window.
  Cancellation answers false. Neither request may bypass policy or replay a
  prompt; apply input queue, rate and cancellation rules as for quick pick.
- `window/openSettings` opens the settings home, an installed plugin's own
  settings page (a manifest plugin ID of at most 128 bytes), or the marketplace. It does not
  install, enable, edit or return settings. `editor/showWorkspaceChanges`
  opens the host's workspace-wide changes UI and returns no paths or diffs.
- `window/setViewBadge` sets or clears a dot on the calling plugin's declared
  tool-window button or existing editor tab; `key` follows `editor/openView`.
  Never create a tab. Clear on surface, context or session disposal. The
  optional `ui.toolWindows[].header` is `host` by default; `plugin` is allowed
  only with `processView` and suppresses the duplicate docked title row, not
  the host's close/dock controls, editor tab or application window chrome.
- `settings/watch` (permission `settings.watch`, API-19) returns
  `{revision,values}` and opts the running session into
  `lithe/host/settings/didChange` with `{context,revision,values}`. Repeat to
  resync, not to add another watch. The host sends complete effective values
  by declared setting ID for the caller and that live context only, never
  drafts, credentials or other plugins' data. Only send updates for
  committed changes routed by `plugins.settings.delivery`. Set `backendWatching`
  only for an active watch; `notifyBackend: true` requests a snapshot instead
  of a settings-only restart of that backend. Other providers keep their effects.
  Read `rows[].effective` from `plugins.declarative.settingsState` for that owner
  and context, never the raw stored layers. Send only IDs and values; the
  wire accepts up to 32 booleans, signed integers, strings or string lists
  within the notification byte bound. Revisions are positive and increase per
  session/context. Register before watching and ignore stale snapshots. A
  successful watch applies setting-only updates without restarting that backend;
  unrelated launch changes retain their normal lifecycle. Context/session end
  drops the watch. Without a watch keep the existing restart behavior.

Use normal host request diagnostics (method, phase, outcome, stable error and
operation ID); never log paths, settings, prompt data or request bodies.

#### Showing a window

`window/showView` (API-13) brings one of the plugin's own windows to the user,
for example from a button in another window of the plugin.

- `viewID` with a `context` names a `ui.toolWindows[]` entry of the calling
  plugin. The host opens the tool window in that workspace's window, or raises
  it when it is open.
- `viewID` without a `context` names a `ui.windows[]` entry, an
  [application window](#application-windows), which belongs to no workspace.
- Core checks both against the plugin's manifest before the host sees the
  request. An undeclared ID, a window of another plugin, a tool window without a
  `context` and an application window with one are `plugin.host.invalidParams`
  (-32602).
- `{shown:true}` says the window is there, not that its body has been drawn.
- Call it in answer to what the user did. A host may refuse calls that come too
  often with `plugin.host.rateLimited`.
- A host that does not implement the method does not list it in
  `getCapabilities` and answers `plugin.host.unavailable` (-32601).

#### Editor views of a plugin window

`editor/openView` (API-28) opens one of the plugin's own tool window views in an
editor tab of the window that owns the context, so the same view function or
`nativeView` a user reaches from the tool window can be shown beside the code it
describes. A [`processView`](#process-views) opens the same way. No new manifest
field is needed: the view is one of the `ui.toolWindows[]` entries the plugin
already declares, and the permission is the `editor.open` grant of `editor/open`
and `editor/showDiff`.

- `viewID` is the `id` of a tool window the calling plugin's own manifest
  declares. Core checks it before the host sees the request: an undeclared ID, a
  window of another plugin, a manifest without `ui.toolWindows` and a request
  without a manifest are `plugin.host.invalidParams` (-32602).
- `title` is optional. A given title is single-line, at most 256 bytes and free
  of control characters; without one the tab uses the tool window's title.
- `key` is optional and only for a `processView`: the plugin's own name for what
  the tab shows, 1 to 128 ASCII letters, digits, `.`, `_`, `:` and `-`. Every key
  has a tab of its own, so tables, documents or conversations can stand side by
  side. Opening a key that has a tab selects it, and renames it when the call
  has a `title`. Without a key the view has one tab. For another kind of view a
  key is `plugin.host.unsupportedOption`.
- The tab draws the view like its tool window does, with the same events,
  results, patches and budgets, and its own instance ID. Opening a tab is not
  activation: the plugin needs no extra command, and the backend still answers
  the view function.
- A host that does not implement the method does not list it in
  `getCapabilities` and answers `plugin.host.unavailable` (-32601).

#### One-shot text generation

`ai/generate` (API-34) generates text once with the AI provider the user
configured for Lithe's own AI features, such as commit messages. The plugin
sends a prompt and receives text; the provider, model, endpoint and credential
stay with the host.

- `prompt` is required: free text, not blank and at most 32000 UTF-8 bytes.
- `system` is optional, at most 16000 UTF-8 bytes. A blank or omitted
  instruction becomes the host's fixed default.
- The result is `{text}`: the generated text, trimmed, with one Markdown fence
  wrapping the whole answer removed.
- The host plans and decodes the request as it does for commit messages, so the
  same provider protocols, output-token budget and decoding apply. It resolves the credential and performs the HTTPS request with
  its own AI request bounds. Partial text is never returned: a truncated
  generation is `plugin.host.failed` (-32603) instead of a shorter answer.
- No configured provider, a missing credential, a provider failure and an empty
  answer are `plugin.host.failed` (-32603); a request that runs past the host's
  AI deadline is `plugin.host.timeout` (-32015). Failures carry neither the
  prompt, the answer nor a credential, and nothing beyond the plugin, session and
  outcome is logged.
- A host that does not implement the method does not list it in
  `getCapabilities` and answers `plugin.host.unavailable` (-32601).

#### Staged changes and commit actions

A plugin can add buttons beside the commit message and read what is about to be
committed: to start a message from a ticket or a template, to fill in a scope,
to check a convention, or to write a summary (API-42).
`fixtures/ui/commit-actions.plugin.json` is the example.

```json
"ui": { "commitActions": [{ "id": "…", "title": "Fill in the scope",
  "function": "commit.scope", "needsStagedChanges": true }] }
```

- `ui.commitActions` has up to 8 entries with a stable `id` and `title` under
  the rules of `ui.commands`, the [plugin function](#plugin-functions) to call,
  and optionally `order` (default 0) and `icon`. The manifest also needs
  `backend`, `requires.ui: 0` and `ui.contribute`, and no activation event:
  pressing the button starts the backend.
- `needsStagedChanges: true` keeps the button disabled, with the reason, while
  nothing is staged.
- The host shows the buttons where it lets the user write a commit message of
  its built-in Git, in order of plugin ID, then `order`, then ID.

**Pressing a button** calls `function` through `lithe/function/invoke` with the
workspace as its context and the params `{actionID, message, language}`:
`message` is what the field holds, `language` the interface language tag. While
it runs, the button turns into one that cancels the call. One action runs at a
time in a workspace. The function answers `{message?, token?}`, or nothing:

- `message` is the new content of the field, up to 64 KiB of text. Without one
  the field stays as it is, which suits a check that reports in a message of its
  own (`window.messages`). A plugin never writes into the field otherwise.
- `token` is the token of the staged changes the message was written for. The
  host then uses the message only while those changes are still the staged ones,
  and otherwise tells the user to try again.
- The host puts the message into an empty field at once. It asks before it
  replaces what the user wrote, including what they typed while the function
  ran.
- A failed function shows its message to the user. The host reads the answer
  with the Core command `plugins.commitActions.decode`; a refused answer is
  `plugin.ui.invalidCommitResult` and changes nothing. The cases are in
  `fixtures/ui/commit-action-results.json`.

**`git/stagedChanges`** answers what the next commit of the workspace contains:

```json
{
  "repositories": [{ "root": "/work/orders", "branch": "main", "files": [
    { "path": "src/cart.ts", "changeKind": "modified", "diff": "diff --git …",
      "originalCharacters": 812, "truncated": false },
    { "path": ".env", "changeKind": "added", "omitted": "sensitive" }] }],
  "token": "9f2c…"
}
```

- It covers what the commit button would commit, so a host with change lists
  answers for the active one. `repositories` is empty when the workspace has no
  repository, and `files` when nothing is staged.
- `root` is the absolute path of the checkout and `branch` the checked-out
  branch, absent when there is none. A file has its `path` relative to `root`,
  its `changeKind` (`added`, `modified`, `deleted`, `renamed`, `copied`), and
  `originalPath` for a rename or copy.
- `diff` is Git's patch of the file. All diffs together hold at most
  `maximumCharacters`, 1000 to 120000 and 32000 when absent, shared evenly:
  what a short file leaves goes to the later ones. `truncated` says that `diff`
  is only the start and `originalCharacters` how long the whole is.
- `omitted` replaces the last three: `binary`, or `sensitive` for a name that
  commonly holds credentials, such as `.env`, a private key or `auth.json`.
  This guards against accidents and is no scan for secrets: a secret in any
  other file is in its diff.
- `token` stands for the repositories, their branch and HEAD, the whole index
  and the untruncated changes. It has no meaning outside the host that made it.
- More than 1000 files, patches of more than 32 MiB and a repository Git cannot
  read are `plugin.host.failed`; the answer is never cut short without saying
  so. A workspace whose repository the host cannot read this way, such as a
  remote one, is `plugin.host.authorityUnsupported`.
- A host that does not implement the method does not list it in
  `getCapabilities` and answers `plugin.host.unavailable` (-32601).

#### Repositories and worktrees

`git/repositories` answers which Git repository the workspace is in, which
branch it has checked out, and which worktrees belong to it (API-42), so a
plugin does not need Git itself to show a branch or to find what it keeps for
the other checkouts of the same repository:

```json
{
  "repositories": [{ "root": "/work/orders", "branch": "main", "worktrees": [
    { "root": "/work/orders", "branch": "main" },
    { "root": "/work/orders-review", "branch": "fix/cart" },
    { "root": "/work/orders-bisect" }] }]
}
```

- `repositories` is empty when the workspace is in no repository. The repository
  that holds the workspace's first folder comes first.
- `root` is the absolute path of a checkout in the form of the host's system. It
  may lie above the workspace, when a folder inside a repository is open.
- `branch` is the short name of the checked-out branch, also before its first
  commit, and absent when `HEAD` is detached.
- `worktrees` are all checkouts registered with the repository, the main one
  first and this one among them. A registration stays until Git prunes it, so
  the directory of a worktree may be gone. A bare repository is no checkout and
  not listed.
- The answer is what Git says at the time of the call. The host sends no
  notification when it changes, so ask again where a current answer matters.
- An untrusted workspace is `plugin.host.permissionDenied`, because reading a
  repository applies its own Git configuration; `trusted` of the
  [workspace context](#workspace-contexts-and-capability-discovery) tells this beforehand. A remote
  workspace is `plugin.host.authorityUnsupported`, and a repository Git cannot
  read `plugin.host.failed`.
- A host that does not implement the method does not list it in
  `getCapabilities` and answers `plugin.host.unavailable` (-32601).

See [Plugin workflows](../../guides/plugin-workflows.md) for SDK usage.

### Saving documents and changing files

`documents.save` grants `documents/save`, `documents/saveAs` and
`documents/close`. `workspace.files.write` grants `workspace/create`,
`workspace/rename`, `workspace/copy` and `workspace/trash`. Neither grants
any other method, and no other permission grants these; a plugin that only
reads keeps reading. The host makes each change through the same owner as the
user's command, so a saved document keeps its version, undo history and
language session, and an open document follows its file when the file moves.

None of these methods asks the user anything. They have the 30-second machine
deadline, and a change that would need the user's choice is refused instead:

- **Nothing is overwritten.** `saveAs`, `create`, `rename` and `copy` fail with
  `alreadyExists` when the target exists. A rename that changes only the case
  of a name on a case-insensitive file system is not a collision.
- **Nothing is discarded.** `save` writes the document's current text, including
  edits the user made after the plugin asked; a save already running finishes
  first, and the result reports the version that was written. `close` saves
  first and closes only after the save succeeds and the file on disk matches
  the document. `rename` and `trash` save the open documents under the resource
  first; when one of those saves fails, nothing is moved.
- **Nothing is deleted.** `trash` moves the file or directory to the system
  trash, from which the user restores it. Its open documents are saved and
  their tabs close. There is no permanent delete.
- **A disk change is the user's to resolve.** When the file changed or was
  deleted on disk after the document read it, `save` and `close` fail with
  `diskChanged` and write nothing; the editor keeps showing the user its own
  choice between the two versions.

| Method | Errors in addition to `invalidParams`, `contextExpired`, `authorityUnsupported` and `permissionDenied` |
| --- | --- |
| `documents/save` | `notFound` (no such document); `versionConflict` with `details.currentVersion` when `expectedVersion` is given and differs; `busy` (IME composition); `preconditionFailed` (an untitled document, which needs `saveAs`; a document with no file, such as a virtual one; a hard-linked file, whose save the user must choose); `diskChanged`; `failed` (the write failed; the user also sees the host's save-failed notice) |
| `documents/saveAs` | `notFound` (no such document, or the target's parent directory does not exist); `alreadyExists`; `busy` (IME composition, or a save of the document is running); `failed` |
| `documents/close` | the errors of `save`; `preconditionFailed` is not among them, since an untitled or virtual document closes without a write (an untitled document keeps its draft) |
| `workspace/create` | `notFound` (the parent directory does not exist); `alreadyExists`; `limitExceeded` (`text` is over 128 KiB of UTF-8); `failed` (including a system that refuses to create a link, such as Windows without Developer Mode or administrator rights) |
| `workspace/rename` | `notFound` (the resource or the target's parent); `alreadyExists`; `diskChanged`, `busy` or `failed` from saving an open document; `failed` |
| `workspace/copy` | `notFound` (the resource or the target's parent); `alreadyExists`; `failed` |
| `workspace/trash` | `notFound`; `diskChanged`, `busy` or `failed` from saving an open document; `failed` (the system trash refused the item) |

Paths: `resource` and `target` are `{rootID,path}` resources of one root, and
`target` is the full new path, not a directory to move into. A path has one
spelling: `/`-separated components, none empty, `.` or `..`, at most 4,096
bytes, and on Windows none that Windows cannot store as written (a reserved
name such as `CON`, a trailing dot or space, or one of `\ : * ? " < > |`).
The root itself (`path:""`) cannot be created, renamed, copied or trashed, and
a target inside its own source is refused; these are `invalidParams`. The target's parent must
exist; nothing creates missing directories. The host checks that the parent of
each path resolves inside the root, and acts on the last component itself: a
symbolic link is renamed, copied or trashed as a link, never as the file it
points to. A copy keeps symbolic links inside a copied directory as links.

`create` writes `text` as UTF-8, or makes an empty file; a directory takes no
`text`. It does not open the file; call `editor/open` for that. A symbolic link
takes `linkTarget`, 1 to 4,096 bytes without NUL, and no `text`; `linkTarget` on
a file or directory is `invalidParams`. The link stores `linkTarget` verbatim:
an absolute path, or one relative to the directory that holds the link, which
may lead outside the root or to nothing. Creating a link grants nothing:
`workspace/readFile`, listings and `editor/open` keep their own containment
checks, so a link to a file outside the root does not make that file readable,
and no file is ever created through a parent directory that leaves the root.
On Windows each `/` in `linkTarget` is stored as `\`, and the link is a
directory link when `linkTarget` names an existing directory at creation,
otherwise a file link. `saveAs` writes
the document's current text as UTF-8 with its line endings, then opens the new
file and selects it; the original document stays open and unchanged, except
that an untitled document whose text did not change during the write closes,
as it does for the user's Save As. `rename`, `copy` and `trash` refresh the
project tree and version control status as the user's commands do.

On cancellation or timeout, the change may already be on disk; read the target
back with `workspace/stat` before retrying. Watch events report these changes
like any other.

### Plugin-owned native terminals

[`terminal-backend.plugin.json`](fixtures/backend/terminal-backend.plugin.json) is the
minimal manifest. `terminal.create` grants `lithe/host/terminal/create`, `show`, `close`, `reopen`,
`dispose`, and `onExit`. It requires `backend`; discover the individual
methods through `getCapabilities` before using them. A host without this
handler does not advertise its methods. The
plugin's web page calls its backend through `functions.invoke`; the backend
uses these host requests with the invocation's workspace context. There is
no direct web `terminal.*` bridge.

| Method (prefix `lithe/host/terminal/`) | Params, in addition to `context` | Result |
| --- | --- | --- |
| `create` | `executable`, optional `arguments`, `title`, `cwd`, `environment`, `show`, `retainedContextBytes` | `{terminalID,generation:1}` |
| `show` | `terminalID` | `null` |
| `close` | `terminalID`, optional `retainedContextBytes` | `{retainedContextBytes}` after bounded native cleanup |
| `reopen` | `terminalID`, optional `show` | `{terminalID,generation,restoredContextBytes}` |
| `dispose` | `terminalID` | `null` after closing and forgetting the handle |
| `onExit` | `terminalID` | `{subscriptionID}` |

`executable` is an absolute path or a bare command resolved by the native
terminal's PATH lookup; relative paths containing separators are refused.
`arguments` is an argv array, never shell text. `cwd` is a `{rootID,path}`
workspace directory resource (an empty path selects the folder root); without
it, the workspace root is used. The native adapter rejects a canonical cwd
outside that workspace. `environment` maps variable names to string overrides
or `null` removals. Process-ownership scope variables cannot be overridden.
`show` defaults to true; it selects the terminal in its own window without
raising a background window. With `show:false`, creation and reopening preserve
the current terminal selection and do not reveal the terminal panel or request
input focus; the native tab is mounted when the plugin explicitly calls `show`.
Unknown options fail before any side effect.

Creation and reopening ask for execution consent with the program, argv and
working directory, all available in a scrollable, selectable native text view,
then revalidate context and cancellation before launching
through the existing PTY terminal module. The response waits for user choice
without a machine-operation deadline, but cancellation/session/context closure
still ends it. Native launch and process cleanup retain their own bounds.
The host never types a launch into an existing shell or reads other terminals.
There is no `sendText`, user-terminal enumeration, web emulator, or Docker
special case. First release is local authority only; a remote context fails
with `plugin.host.authorityUnsupported` instead of starting anything locally.

Each handle belongs to one plugin backend session and one context generation.
A handle from another plugin, context or replacement backend is `notFound`.
At most eight handles per plugin are retained, including closed handles;
`dispose` releases one. Limits are 256 arguments, 16 KiB per argument or
environment value, 64 environment entries, 64 KiB combined launch data, and
128 UTF-8 bytes in a nonempty single-line title. `busy` refuses concurrent
close/reopen/dispose on the same handle. Reopening a running terminal is
`preconditionFailed`; showing a closed terminal asks the plugin to reopen it.

#### Close, retained context and reopen

`close` ends the process tree and removes the native tab, keeping the handle's
launch configuration and a plain-text suffix of its displayed terminal output.
`retainedContextBytes` is a nonnegative UTF-8 byte budget: default **16384**,
maximum **262144**, and **0** disables history. It can be chosen at create or
changed at close; over-limit values are refused, never silently expanded.
The result reports actual retained bytes, which can be smaller to avoid cutting
a Unicode scalar. The history is a rendering snapshot, not input events, raw
escape sequences, a resumable process image, or shell state. Secrets already
printed or echoed by a program can be part of that display; choose 0 when no
history should be retained.

`reopen` uses the saved executable, argv, cwd and environment in a **new** PTY
process. It feeds retained plain text to the display before spawning, never to
stdin. Shell variables, unsubmitted input, process state and automatic command
replay are not restored. Natural exit and user tab close are also reopenable;
the snapshot is bounded by the same budget. It keeps `terminalID` and increments
`generation`; late exit callbacks of previous generations are ignored. These
handles/history exist only in memory, not across app/backend restart or
workspace close. No state is written to the app bundle or plugin package.

Natural exit and user tab close run the same bounded native cleanup before
retaining the budgeted snapshot and releasing the complete native session and
render buffer. The handle is `busy` during cleanup; its exit notification is
sent after cleanup, so a subscriber can reopen immediately. A zero-byte budget
retains no display text on any close or exit path.

`dispose` closes any live process and permanently forgets the launch settings
and history. Ending the backend session, disabling/updating the plugin or
closing/replacing its workspace does the same for only its owned terminals;
user-created terminals are unaffected. Closing a page alone does not close a
completed terminal creation. Cancellation before launch creates nothing;
cancellation or context loss during launch closes the newly created process.
Cancelled creation/reopen is not safe to retry automatically.

`onExit` supports one live subscription per handle. Its event is
`{type:"exit",terminalID,generation,exitCode,reason}`, with an integer or null
exit code and `reason:"exited"|"closed"`. Each generation publishes one outcome.
Subscribing after exit delivers its recorded outcome once; the subscription
continues across reopen. Disposing it stops notifications and keeps the
terminal open. A disposed terminal has no further events.

The executable and argv remain plugin-owned semantics. A container plugin can
launch the user's Docker CLI with an explicit engine and container ID; another
tool can launch its interactive client through exactly the same service.
Neither requires a fake Build/Run provider.

### Native test sessions

API-29 adds two plugin-owned host methods under `tests.start`. Discover them through
`lithe/host/getCapabilities`. Older Core revisions that do not recognize `tests.start`
reject a manifest declaring it at installation with `plugin.permission.unknown`.
A host that recognizes the permission but does not provide the service omits its methods.
The permission is independent of reading build options and registering editor actions.
The host requires a live context, its current generation and a trusted local workspace.

| Method | Parameters | Result |
| --- | --- | --- |
| `lithe/host/tests/start` | `{context,buildSystemID,root,project?,target?,suite?,case?,onFinish}` | `{runID}` when admitted. Execution continues after this reply. |
| `lithe/host/tests/results` | `{context,runID,offset?}` | `{tests:[{project?,suite,case,status}],nextOffset?}`. Start at zero and follow `nextOffset` until absent. |

The build instance must belong to the caller. `root` is its workspace-relative root
(`.` for the workspace). Project and target are model IDs. Supplying `target` requires
`project`; a target alone returns `plugin.host.invalidParams`. The target must belong
to the selected project. Suite and case selectors are opaque strings, limited to 4096 UTF-8
bytes each. The declared test scopes and filters govern planning and row reruns.
A project running a test or still delivering its preceding plugin callback returns `plugin.host.busy`. This bounds retained reports and preserves completion order. Missing instances and projects
return `plugin.host.notFound`; an incompatible target returns `plugin.host.preconditionFailed`.
An untrusted project returns `plugin.host.permissionDenied`; unsupported authority returns
`plugin.host.authorityUnsupported`. Expired contexts use `plugin.host.contextExpired`.
Unknown fields use `plugin.host.unsupportedOption`, malformed values `plugin.host.invalidParams`.

`onFinish` names a function already registered in the calling backend session. Each run,
including a Tests-panel rerun, gets a fresh ID. Within the same live session the host calls
the function once with `{runID,outcome,total}`. Outcome is a Core test verdict, or `error`
for a planning, launch or decoding failure. The callback may read its case results in
pages of up to 16 rows while it runs. It returns `{documents:[documentID,...]}` (up to
128 open document IDs) after updating its marker state, or `{}` if none changed.
Return the document service's opaque ID unchanged. For a numeric document handle supplied
when collecting editor actions, return its decimal representation as a JSON string.
The host then recollects those documents' editor actions. A page belonging to a different
session or context, or read after the callback returns, yields `plugin.host.notFound`.
Closing the workspace or ending the backend cancels its run and releases pending work.
Ordinary runs started from Build or Tests do not call unrelated backends.
After the originating session ends, a build-backed selection can run again as an ordinary
build test if its instance is available. A standalone selection requires the original
live runner. Start a new run from the plugin after restarting its backend.

#### Standalone test runner

A backend without a build system uses the same `tests/start` method. Supply
`runner` instead of `buildSystemID`, `root` and `target`. It names a function registered
by the calling session. Optional `data` (up to 64 KiB serialized) identifies the original
selection. Optional `filters` lists the distinct row reruns it accepts (`suite`, `case`).
Omitting the list offers whole-run rerun only. The host invokes the runner with
`{runID,data?,project?,suite?,case?}` and its workspace context. Row reruns carry the
reported project and exact suite/case names; the backend resolves these within its
original data. The original selection remains available for whole-run reruns.

A runner with `run.start` may start a host-owned child process by passing
its invocation's `runID` as `testRunID` on `run/start`. This optional field
contains 1–128 printable ASCII bytes excluding spaces. The host verifies that
the runner is live in this backend session, workspace and generation. An
expired or unrelated ID is refused before launch. The process gets its own
ordinary `runID` and `run/didExit` notification. Its output is also delivered
to Tests without moving focus to Run. The host stops any unfinished children
when the runner returns, is cancelled or times out. Wait for process completion
before returning the report. On rerun use that invocation's fresh ID. Omit
`testRunID` for an independent process.

The SDK helpers that bind a start request are `test_process` in Rust,
`TestProcess` in Go, `TestProcess.of` in Java and `testProcess` in Node.
Each accepts the current test run ID followed by the process start request.

The runner reports bounded progress messages through function progress. Stop and the
30-minute deadline cancel that invocation using the existing function protocol. On normal
completion it returns `{exitCode,testResults}` with one inline `litheTestResults` version
0 report. The serialized reply must fit the function-result limit (1 MiB). The host
validates and aggregates the report in Core and publishes the final tree once.
A thrown error, timeout or cancellation has its own terminal outcome without invented
per-case statuses. Permission, ownership, result paging and editor refresh follow the
same rules as build-backed sessions.

### Workspace diagnostics, navigation and executions

These optional backend 0 methods are relative to `lithe/host/`. Probe each
method with `getCapabilities`. Each needs the indicated manifest permission
plus a live, trusted, local single-folder workspace. Discover its
`{contextID,generation}` with `workspace.metadata` and send exactly that
reference as `context` on **every** request. No method accepts a root, raw
language-server request, executable, environment or working directory. They
operate on the user's existing project resources, including contributions of
other plugins. An older host can reject unknown manifest permissions or omit
methods. Never fall back to an unscoped call. The same bounds apply on macOS,
Windows and Linux.

The following table lists **additional** fields. A question mark marks optional
input. IDs are opaque nonblank strings. Strings are at most 4096 UTF-8 bytes
without control characters. Paths are slash-separated files under the root,
without empty, dot or parent components. Positions are one-based lines and
one-based UTF-16 columns. Positive positions and nonnegative offsets fit in a
signed 32-bit integer. `limit` is 1–100 (default 20), `waitMilliseconds` is
0–5000. Token lists have up to 256 nonempty strings.

| Method | Permission | Additional parameters | Result |
| --- | --- | --- | --- |
| `diagnostics/read` | `diagnostics.read` | `operationID?`, `path?`, `severity?` (error by default, warning, information, hint or all), `limit?` | Without `operationID`, returns workspace snapshot `{diagnostics,state,verified:false,truncated}` (`snapshot`, `building`, or `unavailable`; no build is triggered). With `operationID`, reads structured diagnostics captured for that retained execution (including builds or runs that took longer than 5 s) and returns `{operationID,state,exitCode,failureKind?,message?,errorCount,diagnostics,truncated}`, or domain refusal `OPERATION_EXPIRED` / `NOT_FOUND`. |
| `diagnostics/checkDocument` | `diagnostics.check` | `path`, `limit?`, `waitMilliseconds?` (default 2000) | `{scope:"document",state,verified,documentVersion?,diagnostics,truncated}`. See verification below. |
| `symbols/query` | `symbols.read` | `kind`, `limit?`. For definition or references add `path,line,column`. For document add `path`. For workspace add a nonblank `query` up to 128 characters. | `{locations,origin,truncated}` for positions or `{symbols,origin,truncated}` for names. Origin is languageServer or fileLocal (same-file approximation). |
| `build/inspect` | `build.model.read` | `section?` (summary by default, projects, targets, modelTasks, declaredTasks, options), `instanceID?` (required for details), `projectID?` (projects, targets or modelTasks only), `offset?` (default 0), `limit?` | Summary `instances` with identities, loading flags and counts, or detail `items` with corresponding IDs and attributes. Both carry `selected,section,offset,hasMore,nextOffset?,truncated`. |
| `build/reload` | `build.execute` | `instanceID` | `{instanceID,reloading:true}`. May run project code. |
| `build/setOption` | `build.options.write` | `instanceID,optionID,value` (string, boolean, token list or null to reset) | `{instanceID,optionID,value,source,reloading}` read back after persistence. Only declared editable options. |
| `build/execute` | `build.execute` | `instanceID`, one of `taskID` or `modelTaskID`, `projectID?`, `targetID?` (with `taskID` only), `userArguments?`, `waitMilliseconds?` | Starts an existing task: either a declared `taskID` or a loaded `modelTaskID` (never both; `modelTaskID` excludes `targetID`). Arguments are individual tokens. Returns an execution. |
| `run/listConfigurations` | `run.configurations.read` | None | `{loading,configurations:[{configurationID,name,category,ready}]}`. No arguments or environment. |
| `run/startConfiguration` | `run.configurations.execute` | `configurationID,waitMilliseconds?` | Starts an existing user configuration and returns its execution. |
| `run/restartOperation` | `run.configurations.execute` | `operationID,waitMilliseconds?` | Restarts a retained terminal run under a new ID. |
| `operations/list` | `operations.read` | None | `{operations}` with the latest retained execution, if any; terminal failed or cancelled executions may include `failureKind`, `errorCount`, and `message`. |
| `operations/readOutput` | `operations.read` | `operationID` and either `cursor?` or filters `tailLines?` (1–4000), `level?` (error, warning, errorOrWarning), `contains?` (up to 256 characters) | Execution with `output` plus `nextCursor,reset,hasMore` for pages or `truncated` for filters. Filters select recent matching text without inferring a build result. |
| `operations/stop` | `operations.stop` | `operationID` | Requests cancellation of this exact execution and returns its state. |

A location is `{path,line,column}`. A symbol adds `name,kind,depth`. A
diagnostic adds `severity,message?,source?,code?`. Results preserve provider
ordering and omit out-of-root locations. Code results and build pages have a
32 KiB JSON budget. Console pages contain at most 32 KiB of UTF-8 text. A
cursor from another execution or an evicted prefix resets to the retained
start. Output and option values may contain private data. Avoid recording them
in plugin logs. The usual host RPC result bound also applies.

Document checks synchronize a clean, open document with disk and wait for
versioned error diagnostics. They never overwrite unsaved edits. Only
`clean` and `errors` are verified and carry the matched document version.
`checking` includes pending updates and version mismatches. `unavailable`
includes missing evidence, unsupported providers and closed files. Neither
state, an empty snapshot, nor a truncated empty list proves compilation
succeeded. A clean result applies only to one document.

Executions have `operationID,state` and may include `label,configurationID,
exitCode` (null until known). States are preparing, running, stopping,
completed, failed and cancelled. Without a wait, builds return after reserving
an execution and runs wait at most five seconds for launch. An explicit wait
returns `finished`. A completed wait may also return `errorCount`, up to five
`diagnostics`, `truncated` and `failureKind` (diagnostics, execution or
cancelled). When an execution outlives the five-second wait, `operations/list`
still reports its terminal `failureKind`, `errorCount` and `message` summary,
and `diagnostics/read` with that `operationID` returns its captured structured
diagnostics (up to `limit`, 32 KiB JSON budget) without re-running the task.
Missing diagnostics mean the provider supplied no structured evidence. Closing
the project expires all IDs. A new execution replaces the previous one. Inspect
the retained execution after a timeout before retrying any write.

The host uses the standard errors `plugin.host.permissionDenied`,
`plugin.host.invalidParams`, `plugin.host.unsupportedOption`,
`plugin.host.limitExceeded`, `plugin.host.unavailable` and the workspace
context errors above. A domain refusal is `{error:{code,message}}`. Codes
include INVALID_ARGUMENTS, NOT_FOUND, NOT_SUPPORTED, NOT_READY, NOT_AVAILABLE,
BUSY, PERMISSION_DENIED, WORKSPACE_CLOSED, OPERATION_EXPIRED, LAUNCH_FAILED, TIMEOUT and
OPERATION_FAILED. Check the code before consuming fields. A wait timeout
does not cancel or retry an execution.

See the [request examples](fixtures/backend/workspace-services.json) and the
[workspace service guide](../../guides/workspace-services.md).

### Run and debug sessions

A backend can start a session that the host presents as its own: a Run session
in the Run tool window, or a debug session on one of the plugin's own adapters.
The backend decides what to start; the host owns the process, the console, the
Stop button and the end of the session. A Run session adds host presentation
(a Run window entry the user can stop, the console, the exit status) on top of
what `process.run` already allows; it grants no other capability. `run/start`
and `debug/start` take `context: {contextID, generation}` and the permission
shown. `run/stop` takes no `context`, so a run can still be stopped after the
context it started in has closed.

| Method (prefix `lithe/host/`) | Permission | Params | Result |
| --- | --- | --- | --- |
| `run/start` | `run.start` | `context, label, process, temporaryFiles?, debug?, rerun?, testRunID?` | `{runID}` |
| `run/stop` | `run.start` | `{runID}` or `{sessionID}` | `null` |
| `run/ensureConfiguration` | `run.start` | `context, type, buildSystemID?, name?, cwd?, values?, matchFields?, select?, start?` | `{configurationID, created}` |
| `debug/start` | `debug.start` | `context, label, adapter, request, configuration` | `{sessionID}` |

`run/start`:

- `label` is 1 to 256 characters without control characters. It titles the
  Run window entry.
- `process` is `{executable, arguments, workingDirectory, environment,
  outputEncoding?}`, the first four required. `executable` is `{kind: "tool", tool}`, a tool that the
  manifest lists in `requiresTools` (the host resolves it through the
  [tool-definition layers](toolchains/README.md)), or `{kind: "packaged", path}`, a
  normalized relative path of a file inside the plugin package. Arguments, the
  working directory (relative to the workspace root and an existing directory
  inside it) and the environment have the bounds of
  [run preparation](#provider-run-preparation). `outputEncoding` declares the
  encoding the process writes, as in run preparation; a value the host cannot
  decode lines in is refused at `process.outputEncoding`. An unknown
  `process` field is refused.
- `temporaryFiles` is at most four files of up to 4 MiB each. A file is
  `{name, contents}`, text the host writes as UTF-8, or `{name, base64}`,
  bytes in standard base64 the host writes unchanged; a file with both or
  neither is refused at `temporaryFiles[<n>]`. Bytes are for a format whose
  encoding the plugin must choose, such as a launcher that reads its argument
  file in the system code page: the plugin encodes the file and the host never
  transcodes it. The host writes the files into its own temporary directory
  before the process starts, removes them when the run ends, and replaces
  `${temporaryFile:<name>}` in `process.arguments` and `process.environment`
  with the file's path. A name is unique, 1 to 64 letters, digits, `.`, `_` or
  `-`, and starts with a letter or digit. A plugin therefore never needs to
  know where the host keeps temporary files.
- `debug` is `{configurationType, target}` and makes the run a debug session.
  `configurationType` is a public debug adapter alias, as in
  [registry connection debugging](#registry-connection-debugging).
  `target` is `{kind: "connection", port}`: the process listens for a debugger on
  `port` (1 to 65535; the backend puts it into the arguments), the host waits
  for it and attaches the adapter. Or `{kind: "launch"}`: the adapter starts the
  process itself, taking program, arguments, directory and environment from
  `process` through its `targetBindings`.
- `rerun` is `{function, data, alternateData?}`: one of the plugin's registered functions and
  its params, a JSON object of up to 64 KiB. When the user chooses Run again,
  the host invokes the function with `data` as the params and the current
  `context`, and the backend answers with a new `run/start`, so the backend
  prepares the restart. Without `rerun` the entry cannot be rerun.
  Optionally, `alternateData` is a second JSON object (up to 64 KiB) for
  the same target and function in the other mode. A normal start supplies
  debug arguments there. A start with `debug` supplies normal arguments.
  The console always repeats `data`. The desktop offers a paired start as a
  temporary configuration with the given `label`. It keeps at most five per
  project in memory and does not save function parameters to project files.
  Both argument objects are opaque. The backend must revalidate the target
  on each invocation and prepare the new process and debug connection.
  Absence or null preserves single-mode rerun behavior. Unknown fields are
  rejected. Older hosts reject `alternateData` as `plugin.run.invalidStart`
  during validation. Omit it when targeting those hosts. API-23 stays at 0.
- The reply carries an opaque `runID`. The host sends
  [`run/didExit`](#host-notifications) when the process ends.

`run/stop` stops a run by `runID` or a debug session by `sessionID` and answers
`null`, also when it already ended. Cancelling the host request is the same as
stopping. A backend can stop only runs and sessions it started.

`run/ensureConfiguration` (plan API-29, additive under `run.start` with no
capability or protocol version bump) lets a backend reuse or create a persistent
local configuration of one of its own declared
[`runConfigurationTypes`](#run-configuration-types) (such as after an editor
action runs a target) without writing `.lithe/run/plugin/` files directly:

- `context` names a local workspace context; remote contexts return
  `plugin.host.authorityUnsupported`.
- `type` is required and names a `runConfigurationTypes[].id` declared by the
  calling plugin. `buildSystemID` defaults to `"@plugin"` (a top-level
  [workspace application](#workspace-applications)); otherwise it names one of
  the calling plugin's declared `buildSystems[].id`. An undeclared or foreign
  `(buildSystemID, type)` fails with `plugin.host.notFound` before any write.
- `values` is an optional JSON object (default `{}`) keyed by declared field ID
  (without any editor prefix): booleans for `checkbox`, declared choice strings
  for `choice`, string arrays for `arguments`, and strings for `text`, `file`
  and `directory` (`file` and `directory` paths are normalized workspace-relative
  and checked on disk like the editor form). Unknown field IDs, wrong value
  types, missing required visible fields, invalid `name` (optional, 1–256 chars
  without control characters, defaults to the type's `displayName`) or invalid
  `cwd` (optional, defaults to `"."`) fail with `plugin.host.invalidParams`.
- `matchFields` is an optional non-empty array of 1–16 distinct declared field
  IDs. When omitted, matching compares all visible declared fields of `type`.
  Core searches enabled, available configurations of the same `(pluginID,
  buildSystemID, type)`, comparing `file`/`directory` fields with the workspace
  platform's path rules, preferring the currently selected title-bar
  configuration and then user-authored configurations over generated ones.
  Matching reuses the existing configuration (`created: false`) without writing
  to disk or overwriting the user's edited name, arguments, environment,
  working directory or before-launch steps. When none matches, Core creates a
  new local configuration in `.lithe/run/plugin/<pluginID>.local.toml`
  (`created: true`) and the host applies the guarded changes atomically
  (`plugin.host.diskChanged` on concurrent modification).
- `select` (optional boolean, default `false`): when `true`, selects
  `configurationID` in the title bar and exits Current File / temporary mode
  once configurations refresh.
- `start` (optional `"none" | "run" | "debug"`, default `"none"`): when `"run"`
  or `"debug"`, selects and launches `configurationID` through the host's
  configured launcher (honoring user-edited options and before-launch steps).
  `"debug"` on a type with neither `launcher.debugConfigurationType` nor
  `debug`, or launching in an untrusted workspace, fails with
  `plugin.host.preconditionFailed` before creating any file.
- Unknown top-level options fail with `plugin.host.unsupportedOption`. Older
  hosts omit `lithe/host/run/ensureConfiguration` from `getCapabilities` and
  answer `plugin.host.unavailable` (`-32601`).

`debug/start`:

- `label` is as in `run/start`. `adapter` is one of the plugin's own adapters,
  by its local ID or its qualified `<plugin-id>/<local-id>` ID. An adapter of
  another plugin is refused with `plugin.host.notFound`, and one the plugin does
  not declare is `plugin.host.notFound` too.
- `request` is `launch` or `attach`, and the adapter must serve it.
- `configuration` is a JSON object of at most 256 KiB that the host passes to
  the adapter as the DAP launch or attach arguments, on top of the adapter's
  declared defaults. `noDebug` and every key that starts with `__` belong to
  the host and are refused.

Both methods refuse malformed params with `plugin.host.invalidParams`; the
rejection from Core (`plugin.run.invalidStart` or `plugin.debug.invalidStart`,
with the `field`) is in `details.code` and `details.field`. A closed context is
`plugin.host.contextExpired`, and a `tool` that resolves to no executable is
`plugin.host.toolUnresolved`.

The host keeps running processes when the plugin is disabled or its backend
exits; it only stops telling the backend. The run then ends the way a run
without a backend ends. A backend that starts again does not receive
`run/didExit` for a run it did not see begin.

Fixtures: `fixtures/run/run-start.json` (what `run.decodeStart` returns for each
case, including the rejections) and `fixtures/debug-adapters/debug-start.json` (the same for
`debug.decodeBackendConfiguration`). Temporary files depend on the host's
temporary directory and are covered by Core's own tests.

### Language server host methods

The `languageServer` host service lets a plugin backend talk to the language
servers its own plugin declares. It is granted by the `languageServer.request`
permission, only for a language server that lists `requestMethods`
or `forwardNotifications`, and each method is granted by its full name.
`getCapabilities` lists the methods this host implements. A host without
`backend` support advertises none of them.

Every method takes `context: {contextID, generation}` and `serverID`, the
`languageID` of one of the calling plugin's servers. A server of another
plugin is `plugin.host.foreignContribution`.

| Methods (prefix `lithe/host/languageServer/`) | Params in addition to `context`, `serverID` | Result |
| --- | --- | --- |
| `request` | `method`, `params?` (an object, default `{}`), `timeoutMilliseconds?` (1 to 300000, default 60000) | `{value}`: the server's JSON-RPC `result`, which may be `null`. |
| `notify` | `method`, `params?` | `{delivered}`. `false` only for `workspace/didChangeConfiguration` sent before the server is initialized; the value is then sent with `initialized`. |
| `setStatus` | `state` (`preparing`, `ready`, `degraded`, or `failed`), `message?`, `percentage?` (a whole number from 0 to 100) | `{}` |

- `request` and `notify` are checked by the [session policy](#plugin-owned-sessions):
  `plugin.host.methodNotDeclared` for a method or command the server did not
  declare, `plugin.host.languageServerUnavailable` when the server is not
  running for this context, `plugin.host.languageServerError` when the server
  answers with an error (`details: {code, message}`), `plugin.host.timeout`,
  `plugin.host.cancelled`, `plugin.host.busy` for the 129th waiting request,
  and `plugin.host.limitExceeded` for a result over the host's result bound.
  Cancelling the host request (`$/cancelRequest`) cancels the server request.
- `setStatus` shows the plugin's own preparation state next to the server in
  the host's status UI: `preparing` with an optional `message` and
  `percentage` while the plugin imports a project or indexes, `ready` when the
  server can answer, `degraded` when it works with reduced results, and
  `failed` when it cannot. `message` is user-facing text of the plugin, shown
  as given and cut to 1024 bytes on a character boundary. The latest status
  replaces the earlier one of the same server; a new
  server `generation` starts without one, and the host removes it when the
  server stops. It is not `lithe/function/progress`, which belongs to the
  function call that is running, while preparation outlives every call.
- The language server keeps no state of its own in the host: when the process
  stops or crashes, every request in flight ends with
  `plugin.host.languageServerUnavailable`, and the backend asks again after
  `didChangeState` reports `running` with a new `generation`.

Notifications to the backend, granted by the same permission:

| Notification | Params | Meaning |
| --- | --- | --- |
| `lithe/host/languageServer/didChangeState` | `{context, serverID, state, generation}` | `state` is `starting`, `running`, `stopped`, or `crashed`. |
| `lithe/host/languageServer/didReceiveNotification` | `{context, serverID, generation, method, params?, truncated?}` | A notification the server sent and `forwardNotifications` lists. |

`generation` is a positive integer the host raises each time it starts the
server for this context, so a backend can tell which process a state or a
notification belongs to; the host never delivers one of a replaced process
after the new one has started. A forwarded notification larger than
`limits.notificationBytes` is delivered once with `truncated: true` and
without `params`. Core enforces the request policy (whitelist, gates,
serialization, timeouts) when it relays a request, and
`fixtures/backend/function-protocol.json` holds the request, response, and
notification shapes every host must reproduce.

### Content providers

A plugin whose server hands out documents that have no file (for example the
decompiled source of a library class) serves them as a URI scheme:

```json
{
  "context": {"contextID": "w1", "generation": 1},
  "scheme": "metals-library",
  "function": "documents.read"
}
```

`lithe/host/documents/registerContentProvider`, granted by
`documents.contentProvider`, returns `{subscriptionID}`; dispose it with the
existing subscription API. Registration only records the binding and never
calls the backend; the function must already be registered on the session.
Core checks the scheme and the [function ID](#references-and-ids) before the
host sees the request, and refuses either with `plugin.host.invalidParams`.

- A scheme is 1 to 64 lowercase ASCII letters, digits, `+`, `-`, or `.`, and
  starts with a letter. The schemes the host or the platform resolves are
  refused: `about`, `blob`, `data`, `file`, `ftp`, `http`, `https`,
  `javascript`, `lithe`, `mailto`, `untitled`, `ws`, and `wss`. A scheme has
  one provider per workspace window; registering it again is
  `plugin.host.preconditionFailed`.
- When a document whose URI has that scheme is opened, the host calls the
  function through `lithe/function/invoke` with the workspace `context` and
  `{uri}`. The answer is a string, or `{content: string}`, of at most 1 MiB.
  The document opens read-only; any other answer, a failure, or a timeout
  (the host waits 30 seconds) shows the user an error and opens nothing.
- The provider is the only source of the text. The host keeps no copy once
  the document closes, and it asks again when the document is reopened.
  Ending the session or closing the context withdraws the provider.

### Backend-only commands

A command in `ui.commands` may omit `toolWindowID`, and `toolWindows` may be
empty or omitted. A command without `toolWindowID` requires `backend`, the
`ui.contribute` and `backend.launch` permissions, and its `onCommand:<id>`
event. See `fixtures/backend/command-backend.plugin.json`.

The command appears through the ordinary workbench command contributions and
sends `commands/didRun` without opening a dummy tool window. Commands arriving
while initialize is pending wait until ready; a crashed backend can start again
on its declared command event. Background workspace activation has two concurrent
start slots; explicit command activation does not wait for unrelated background
plugins. `didRun` remains an event, not an acknowledgement that the command's
business action succeeded; a future result-bearing execute API must use the
existing request lifecycle rather than infer success from notification delivery.

### Independent editor actions

Editor actions are a host presentation capability of an ordinary tool backend,
not an LSP, Build, Run, Test or Debug provider. A play icon is presentation, not
an execution kind. The host understands the bounded range/title/icon/invocation
shape; HTTP/SQL parsing and execution remain private to the plugin. Native domain
workflows still use their own typed contracts, never a private-function substitute.

A backend declares `backend`, `documents.read` and `editor.actions`, discovers
`lithe/host/editor/registerActions` with `getCapabilities`, then registers per
workspace context:

```json
{
  "context": {"contextID": "w1", "generation": 1},
  "id": "requestActions",
  "function": "requests.collectActions",
  "selector": {"fileExtensions": ["http", "rest"], "fileNames": []}
}
```

- Registration returns `{subscriptionID}`. Dispose with the existing subscription
  API. It only records the binding and never calls the backend while answering;
  collection runs later. The function must already be registered on that session.
- `id` is 1 to 128 bytes without control characters and `function` is a
  [function ID](#references-and-ids); Core refuses anything else with
  `plugin.host.invalidParams` before the binding is recorded.
- No manifest `runMarkers` section or capability, no special command notification,
  and no language-server/Run declaration is added. The first implementation starts
  through existing `onWorkspaceOpen` (or an existing explicit entry); registration
  cannot discover a backend that has not started. Backend installation still needs
  restart. Standalone backends have an application-scoped enablement module,
  without a fake UI or language provider; safe mode/quarantine/disable still veto
  their startup. Example package: `fixtures/editor/editor-actions.plugin.json`.
- A selector has 1 to 32 literal names/extensions; extensions accept an optional
  leading dot. Matching is case-insensitive. At most 32 bindings per plugin across
  contexts; duplicate registration IDs in a context are refused.
- The host invokes the collection function via existing `lithe/function/invoke`
  with workspace context and `{document:{documentID,version,path},text}`. Version
  is the same public buffer version as `documents/getSnapshot`, not a WebView
  revision. Source is the dirty live buffer, capped at the host's
  `limits.editorActionSourceBytes`. Remote workspaces and
  read-only preview surfaces are not served.
- Collection is read-only by contract: no network request or business execution.
  Edits invalidate the old actions immediately and cancel older collection work;
  the host debounces fresh collection and rejects stale or withdrawn results.
  The host bounds the whole collection batch to eight seconds, not eight seconds per
  binding. Refresh acknowledges scheduling without waiting for collectors; a slow
  or failed collector must not fail editing or the save synchronization barrier.
- Return `{actions:[{id,range:{start:{line,column},end:{line,column}},title,icon,
  invoke:{functionID,params?}}]}`. Positions are one-based UTF-16, half-open and
  cannot split surrogate pairs. Each range stays in the exact input document.
  `id` is 1 to 128 bytes without controls, unique per answer; `title` is 1 to 200
  characters on one line. `icon` is a host-owned presentation token from
  `services.editor.options.actionIcons`. At most 1000 actions and 1 MiB serialized; malformed answers
  are refused whole. Same-line actions share a menu rather than silently replacing
  each other.
- An action may carry `alternatives`: at most 4 `{id,title,icon,invoke}` entries
  with the same rules and IDs unique within the action, offered in the action's
  menu after the action itself (for example Debug or Test beside Run).
- The Lithe desktop host draws `run`, `run-all`, `debug`, `test`, `test-passed`,
  `test-failed`, `test-skipped`, `navigate-super`, `navigate-implementations`,
  `navigate-implemented`, `navigate-implementing`, `navigate-overridden`, and
  `navigate-overriding`.
  An icon names a picture, not an operation: a test icon does not make the
  action a test, and the host never starts anything because of an icon.
  For gutter navigation, `navigate-implemented` / `navigate-implementing` depict
  interface or contract implementations (downward to implementations, upward to
  implemented contracts), and `navigate-overridden` / `navigate-overriding` depict
  inheritance overrides (downward to overrides, upward to super declarations).
  Plugins should inspect `services.editor.options.actionIcons` returned by
  `lithe/host/getCapabilities` and fall back to `navigate-implementations` or
  `navigate-super` when running on an older host that omits the finer tokens.
- Each invocation target is a currently registered function of the same plugin;
  `params` is a plugin-private JSON object. The host stores it behind an opaque
  per-batch action key, never accepts invocation payloads from the web editor, and
  validates document/context/session/registration again on click. It calls the
  function with `{documentID,expectedVersion,actionID,data:<params>}` through the
  ordinary invocation lifecycle; a chosen alternative adds `alternativeID` and
  passes that alternative's `params` as `data`. The plugin validates/re-reads the
  live document before side effects.
- A click result may carry `{reveal:{locations:[{uri,range}]}}`: 1 to 100
  absolute URIs with zero-based LSP ranges. The host opens a single location and
  lists several in its navigation results. Other result members stay the
  plugin's own.
- A click that runs or debugs code starts it through the host's run and debug
  methods (`lithe/host/run/start`, `lithe/host/debug/start`) once
  `getCapabilities` lists them, so the run appears in the host's Run and Debug
  windows. A private process started by the plugin is not a substitute. Click executions are not cancelled by unrelated re-parsing;
  withdrawing the binding, ending its session/context or tearing down the owning
  editor cancels them. The host never retries side effects automatically.
- Toolbar and menu Run/Debug in the Lithe desktop reuse these actions for a language the
  package declares in `languages` without an execution or debug module and
  without the matching `hostCapabilities` entry: with a current-file Run
  configuration the host saves the document, collects the document's actions as
  the gutter does, and invokes the first action (ordered by range start) whose
  icon is `run` or `run-all`; Debug invokes that action's first alternative whose
  icon is `debug`, else the first action whose own icon is `debug`. No matching
  action, a stale document or a withdrawn binding produces a user-visible notice
  and nothing starts. This is only a different entry point to the plugin's own
  function; the host still never starts code because of an icon, so the plugin
  decides what the action does and still uses `lithe/host/run/start` or
  `lithe/host/debug/start` to run it.
- Registration/collection validation is the shared Core command
  `plugins.editorActions.decode`. Its request is
  `{version, kind, icons, sourceBytes, text, value}`: `version` is required and
  is `0` (Core accepts only `0`, otherwise `Unsupported editor action
  validation version.`), `kind` is `registration`, `actions` or
  `invokeResult`, and `kind: actions` also needs the host's `icons` and
  `sourceBytes` (the `actionIcons` and source bound it reports). It admits
  alternatives and click results (`kind: invokeResult`). Cases:
  `fixtures/editor/editor-actions.json`. Public host failures use the
  distinct codes (`invalidParams`, `permissionDenied`, `versionConflict`,
  etc.). No tool-private error or result is interpreted as a build/test
  result.
- `commands/didRun {commandID,context?}` is the command notification. A
  command-palette entry can read the document/selection and call the same
  plugin implementation.
- A host that does not list `lithe/host/editor/registerActions` in
  `getCapabilities` presents no editor actions, so a plugin keeps its
  command/window entry point. A package requiring `editor.actions` is refused by
  a host that does not recognize that permission, rather than silently granted.
  Grammar capability admission is separate.

### Editor language-feature providers

A provider adds a language feature the file's language server does not
supply: a cross-file fact only the plugin knows, such as a key in a template
that names an entry in a message bundle, or a framework declaration in a
configuration file that names a method in source. It never replaces the
language server. Where a language server answers, its answer comes first and
plugin results only add to it; a plugin that repeats what the server already
says shows the user the same thing twice.

A backend declares `backend`, `documents.read` and `editor.providers`,
finds `lithe/host/editor/registerProviders` and
`services.editor.options.providerTypes` with `getCapabilities`, then registers
per workspace context:

```json
{
  "context": {"contextID": "w1", "generation": 1},
  "id": "message-keys",
  "selector": {"languages": ["html"], "fileExtensions": ["properties"], "fileNames": []},
  "providers": {
    "definition": {"function": "keys.definition"},
    "hover": {"function": "keys.hover"},
    "completion": {"function": "keys.complete", "triggerCharacters": ["."]},
    "semanticTokens": {"function": "keys.tokens",
      "legend": {"tokenTypes": ["property", "string"], "tokenModifiers": ["declaration"]}},
    "colorDecorations": {"function": "rainbow.decorate",
      "colorLegend": [{"id": "depth-0", "light": "#B03060", "dark": "#F08AAA"}]},
    "lineDecorations": {"function": "coverage.decorate",
      "styleLegend": [{"id": "covered",
        "background": {"light": "#E6F4EA", "dark": "#1E3A2A"},
        "gutter": {"light": "#34A853", "dark": "#57BB6B"}}]}
  }
}
```

- Registration returns `{subscriptionID}`; dispose it with the subscription
  API. Ending the session, the context or the plugin's activation withdraws
  every registration it made, and a plugin activated later registers again.
  Each named function must already be registered on that session.
- `id` is 1 to 128 bytes without control characters and every provider's
  `function` is a [function ID](#references-and-ids); Core refuses anything
  else with `plugin.host.invalidParams` before anything is registered.
- A selector has 1 to 32 entries in total: language IDs, literal extensions
  (optional leading dot) and literal file names, matched case-insensitively.
  A document matches when any entry matches. At most 32 registrations per
  plugin across contexts; duplicate IDs in a context are refused.
- `providers` maps a provider type to its function and any type-specific options. The Lithe desktop host routes
  `definition`, `hover`, `completion`, `codeLens`, `foldingRange`,
  `semanticTokens`, `colorDecorations`, `lineDecorations` and `documentLink`. Completion may add 1 to 16
  single-character `triggerCharacters`; semantic tokens must add their
  `legend` (at most 64 types and 64 modifiers). `colorDecorations` adds a
  `colorLegend` of 1 to 64 unique `{id, light, dark}` entries; each color is
  `#RRGGBB`. The provider returns `{decorations: [{range, colorId}]}` with
  nonempty, single-line, zero-based UTF-16 ranges. Ranges from one source may
  touch but must not overlap. Each provider result is limited to 10,000 ranges.
  A merged answer accepts at most 64 sources and 10,000 input ranges total;
  its output is limited to 10,000 ranges and 1 MiB. `lineDecorations` adds a
  `styleLegend` of 1 to 64 unique entries with a `background`, a `gutter` or
  both, each `{light, dark}`. The provider returns
  `{decorations: [{startLine, endLine, styleId}]}`, zero-based and inclusive,
  at most 10,000 and without overlap. `background` fills the whole lines
  behind the text, the selection and the host's own marks; `gutter` draws a
  bar beside them. A type outside the host's
  `providerTypes` fails with `unsupportedOption` and
  `details.option: "providers.<type>"` before anything is registered.
  Diagnostics are not a provider type.
- The [`colorDecorations` registration and result schema](editor-color-decorations.schema.json)
  and the [`lineDecorations` one](editor-line-decorations.schema.json)
  describe the provider-specific JSON shapes. Registration itself remains a
  runtime `editor/registerProviders` request and is validated by Core, not a
  plugin manifest field.
- The host calls the function through `lithe/function/invoke` with the
  workspace context and `params: {document: {documentID, version}}`; definition, hover and
  completion add `position: {line,character}` (zero-based, UTF-16), and
  completion adds `triggerCharacter` when typing started it. The plugin reads
  the text with `documents/getSnapshot` and answers for that version.
- Results use the LSP 3.17 shapes of the matching request: definition
  `Location | Location[] | LocationLink[] | null`, `Hover | null`,
  `CompletionItem[] | CompletionList | null` (no `data`, `command` or resolve
  round trip), `CodeLens[] | null`, `FoldingRange[] | null`,
  `SemanticTokens | null` indexed by the registered legend,
  `{decorations: [{range, colorId}]}` for `colorDecorations`,
  `{decorations: [{startLine, endLine, styleId}]}` for `lineDecorations`, and
  `DocumentLink[] | null` with absolute targets. Every code lens carries its
  `command`, whose `command` is a function of the same plugin and whose
  `arguments` holds at most one params object; a click calls that function
  with `{documentID,expectedVersion,data:<params>}`. A malformed result is
  dropped whole.
- Budgets are the host's: hover and completion 400 ms, definition 1500 ms,
  the rest 2000 ms. A late answer, or one for an older document version, is
  dropped without an error. A registration cannot set its own budget.
- The host merges: hover sections and completion items follow the language
  server's; definitions add plugin locations to the server's (a location at
  the requested position itself yields to the plugin's); code lenses, folding
  ranges and links are added; semantic tokens apply only to files whose
  language server has none. Color decorations are independent of semantic
  tokens and are merged across matching sources by
  `plugins.editorProviders.decode` with `kind: "mergeColorDecorations"`.
  The host supplies sources using the stable `sourceId` form
  `<pluginID>/<registrationID>`. Core sorts sources by `sourceId` using
  Unicode code-point order; the lexicographically earliest source wins at
  each UTF-16 position, and later ranges are clipped to uncovered portions.
  The merged result is sorted by line and start position and contains resolved
  light/dark colors. Line decorations are merged the same way with
  `kind: "mergeLineDecorations"`, per line and separately for backgrounds and
  gutter bars: the earliest source that colors a line there wins, and
  adjacent lines of one color are joined. To show new data for an unchanged
  document, such as a finished coverage run, dispose the registration and
  register again; the host then asks anew. A plugin location equal to one already kept is
  dropped. The merge is Core command `plugins.editorProviders.decode` with
  `kind: "mergeDefinitions"`, so every host merges definitions alike.
- Validation is shared Core command `plugins.editorProviders.decode`. Cases:
  `fixtures/editor/editor-providers.json`. Example package:
  `fixtures/editor/editor-providers.plugin.json`.
- A host that does not list `lithe/host/editor/registerProviders` in
  `getCapabilities` presents no editor providers. A package requiring
  `editor.providers` is refused by a host that does not recognize the
  permission.

### Extension points

A plugin can let other plugins build on it. It offers an extension point; a
plugin that extends the point depends on it and runs only while an enabled
plugin offers it. Core knows neither the points nor what they are for: their
contract belongs to the plugin that offers them.
`fixtures/extensions/extension-point.plugin.json` and
`fixtures/extensions/extension.plugin.json` are the examples.

```json
"requires": { "pluginExtensions": 0 },
"pluginExtensions": {
  "points": [{ "id": "charts.themes", "version": 1 }],
  "extensions": [{
    "point": "database.drivers",
    "version": 2,
    "provider": { "id": "io.github.example.database", "name": "Database" },
    "data": { "title": "PostgreSQL" }
  }]
}
```

- `points` are what this plugin offers and `extensions` what it extends. The
  section holds at least one of them, each with 1 to 32 entries, and `requires`
  lists `pluginExtensions` exactly when the section exists. It needs no
  `backend` and grants no permission.
- An extension point ID is formed like a [function ID](#references-and-ids).
  `version` is an integer from 1 to 1000 and changes when an extension written
  for the old contract would no longer work. A plugin that serves two versions
  offers the point twice.
- An extension names the exact version it was written for. A plugin extends a
  point once and never one it offers itself.
- `provider` is the plugin a user is told to install. It does not restrict who
  may offer the point: any enabled plugin that offers it in that version meets
  the dependency, so a plugin can be replaced by another that keeps its
  contract. `name` is a single line of 1 to 64 characters.
- `data` is optional: an object of at most 16 KiB of JSON that says what the
  point's contract asks an extension to say about itself, such as a title. Core
  does not interpret it. The plugin that offers the point reads it with
  [`lithe/host/channels/peers`](#plugin-channels), so it can list its extensions
  without starting them.
- An enabled plugin with an unmet dependency contributes nothing and none of its
  processes starts. There is no reduced mode. The host shows which plugin it
  depends on, and the plugin works as soon as that plugin is installed and
  enabled. It stays installed and enabled meanwhile.
- A plugin that lacks a dependency offers nothing, so plugins that extend its
  points are stopped as well. Two plugins may extend each other's points.
- The codes are `plugin.dependency.missing`, `plugin.dependency.disabled`,
  `plugin.dependency.versionMismatch` and `plugin.dependency.blocked`.
- Declaring an extension opens no connection between the two plugins. Their
  backends connect with [channels](#plugin-channels).

### Plugin channels

The backends of two plugins that an extension point connects can open channels
to each other. A channel carries text in both directions, in order, for as long
as both ends want it. What the text means belongs to the point's contract; Core
carries it and never reads it. Use a channel for a conversation, a stream or a
large message, and a [cross-plugin call](#cross-plugin-calls) for one question
with one answer.

One plugin offers the point and the other extends it in the same version, so
both manifests have agreed. A channel therefore needs no permission: a plugin
with `backend` and `pluginExtensions` is granted the `channels` host service,
and `getCapabilities` lists its methods. Two extensions of the same point are
not connected with each other. Either side may open a channel.

| Request | Params | Result |
| --- | --- | --- |
| `lithe/host/channels/peers` | `{ point }` | `{ peers: [{ pluginID, version, data? }] }` |
| `lithe/host/channels/open` | `{ pluginID, point }` | `{ channelID, version }` |
| `lithe/host/channels/send` | `{ channelID, text }` | `null` |
| `lithe/host/channels/close` | `{ channelID }` | `null` |

| Notification | Params | Meaning |
| --- | --- | --- |
| `lithe/host/channels/didOpen` | `{ channelID, pluginID, point, version }` | The plugin `pluginID` opened a channel to this backend |
| `lithe/host/channels/didReceive` | `{ channelID, text }` | Text from the other end |
| `lithe/host/channels/didClose` | `{ channelID, code, message }` | The channel ended |
| `lithe/host/channels/didChangePeers` | `{ point }` | The answer of `peers` for `point` changed |

- `peers` lists the enabled plugins at the other side of a point this plugin
  declares, sorted by plugin ID: its extensions for the plugin that offers the
  point, and the plugins that offer it for an extension. Only peers in the same
  version are listed. `data` is what an extension [declares](#extension-points).
  A listed plugin's backend need not run.
- `open` is answered once the other plugin's backend has the channel. A backend
  that is not running is started, which needs no other
  [way to start](#backend-lifecycle-and-workspace-contexts); a backend that is
  not ready within 30 seconds is `plugin.channel.peerUnavailable`. The opener
  can give up with `$/cancelRequest`. If the channel had connected by then, the
  request is answered with it, and the opener closes it.
- The opener has the answer of `open` before any text of the other end, and the
  other end has `didOpen` before any text of the opener. Core writes `pluginID`
  from the session that opened the channel; the opener cannot choose it.
- Text arrives whole and in the order it was sent. `send` is answered once the
  other backend's standard input took the text, so a sender that waits for the
  answer is paced by its receiver. Text that was accepted arrives as long as the
  receiving process lives.
- Each end of an open channel receives exactly one `didClose`, the end that
  asked for `close` included, and it is the last message about the channel. Text
  on its way when an end closes the channel still arrives before it.
- A channel belongs to the two backends, not to a workspace or a call, and ends
  with either process. Core never opens one again on its own.
- A host may stop a backend nobody uses. A backend with an open channel is in
  use, so close a channel both ends are done with. Core tells the host with the
  runtime event `pluginChannelsChanged` and `result: { "open": n }` on a
  backend's session, whenever a channel of it opened or ended; `n` is the number
  it has open.
- One message is at most 16 MiB of text, and one serialized `send` request at
  most 32 MiB. One end has at most 16 MiB or 1024 messages on their way to the
  other; a message is always taken when none is. A backend holds at most 64
  channels, those others opened included. Beyond a bound a request is
  `plugin.host.limitExceeded`. `open`, `send` and `close` do not count towards
  the 16 unanswered [host requests](#host-services).
- A backend that stops reading its standard input delays only what is sent to
  it. When a write stays blocked beyond the session's request timeout, Core ends
  that backend's session.

`open`, `send`, `close` and `peers` fail with these codes, and `didClose` gives
one of them as the reason:

| Code | JSON-RPC | When |
| --- | --- | --- |
| `plugin.channel.notDeclared` | `-32084` | This plugin does not declare the point, or the other plugin is not at its other side |
| `plugin.channel.peerDisabled` | `-32085` | The other plugin is not installed or not enabled; as a reason, one of the two was disabled, removed, or stopped declaring the point |
| `plugin.channel.versionMismatch` | `-32086` | The two plugins declare the point in different versions |
| `plugin.channel.peerUnavailable` | `-32087` | The other backend did not start in time; as a reason, its process ended |
| `plugin.channel.closed` | `-32088` | The channel is not open; as a reason, one of the ends closed it |

`fixtures/backend/function-protocol.json` holds the cases: the requests
(`hostRequests`), the numbers (`channelErrors`), and that only Core sends the
notifications (`hostNotifications`).

### Cross-plugin calls

A plugin function is private to its plugin unless the plugin exports it. An
exported function can be called by another enabled plugin whose manifest
declares that call. Core relays every call: the calling backend never
reaches the provider's process, the provider's backend never learns more than
the call it serves, and the host takes part only by starting a provider's
backend that is not running (see below). The relay is Rust Core logic, the same
on every platform that runs plugin backends.
`fixtures/backend/plugin-functions-exporter.plugin.json` and
`fixtures/backend/plugin-functions-caller.plugin.json` are the examples.

#### Declaring exports and calls

```json
"requires": { "pluginFunctions": 0, "backend": 0 },
"pluginFunctions": {
  "exports": [{ "id": "document.format", "version": 1, "context": "workspace" }],
  "calls": [{ "id": "project.describe", "version": 2 }]
}
```

- `pluginFunctions` needs a `backend`, and `requires` lists
  `pluginFunctions: 0` and `backend: 0`. The section holds at least one of
  `exports` and `calls`, each at most 32 entries sorted by `id`, with no `id`
  twice. Anything else, including an unknown field, is
  `plugin.manifest.invalid`. `requires` lists `pluginFunctions` exactly when
  the section exists.
- An export is an object, never a bare function ID. `id` is a function ID
  as in [References and IDs](#references-and-ids). `version` is the
  exported contract version, an integer from 1 to 1000; an incompatible
  change to the params or result takes a new version. `context` is a closed
  set that holds only `"workspace"`: the function runs only for a local
  workspace context, on a call Core relays. A missing or unknown
  `context` refuses the whole manifest with `plugin.manifest.invalid`, so a
  function whose context is unstated is never callable.
- A call is `{ id, version }`. It names a function ID and the version the
  caller was written against, never the providing plugin's ID: the caller
  discovers providers at run time. Core requires the versions to be equal;
  otherwise the call fails with `plugin.function.versionMismatch`.
- Declaring an export does not register it. The provider's backend still
  registers the function with `lithe/function/register`, and a function it
  has not registered, or has withdrawn, is `plugin.function.notExported`.
  A function the manifest does not export is private whatever the backend
  registers, and a reference to it keeps answering
  `plugin.function.wrongPlugin`.
- A plugin that exports needs no page, command or `onWorkspaceOpen` to start
  its backend: a call starts it. A plugin that only calls needs one of
  those, as every [`backend`](#backend-lifecycle-and-workspace-contexts) does.
- `pluginFunctions` grants no manifest permission. The caller's `calls`
  and the provider's `exports` are the two sides' consent, and the host
  grants a plugin that declares `calls` the `functions` host service,
  through `backend.hostServices` of its launch plan, like every other
  service. A host without `pluginFunctions` in `hostCapabilities` refuses
  such a manifest with `plugin.api.unsupported`.

#### What an exported function must and must not do

- **Trust is not transitive.** The provider runs with its own permissions,
  its own state directory and its own credentials. The caller gains none of
  them, and the provider gains none of the caller's. Core never writes the
  caller's plugin ID into the provider's session; it appears only in the
  `caller` field of one request, below.
- **The provider owns its resources and processes.** An exported function
  must not accept an executable path, command line or script from its caller
  and start a process with it, nor read or write a path the caller chose
  without checking it against what the provider itself may access. If a
  caller needs the provider to run something, the function takes a request
  the provider interprets (a task name, a document) and the provider decides
  the executable.
- A function that decides by who asks reads the `caller` field below, never
  a plugin ID in `params`, which any caller can write.

#### Discovery and invocation

A backend whose plugin declares at least one call may send two requests; a
plugin that declares no call gets `-32010`, `plugin.host.permissionDenied`.
`getCapabilities` lists the methods the session may call under the `functions`
service.

| Request | Params | Result |
| --- | --- | --- |
| `lithe/host/functions/providers` | `{ functionID }` | `{ providers: [{ pluginID, version }] }` |
| `lithe/host/functions/invoke` | `{ pluginID, functionID, context: { contextID, generation }, params?, timeoutMilliseconds?, parentOperationID? }` | `{ value }` |

- `providers` lists the enabled plugins other than the caller that export
  `functionID`, sorted by plugin ID, each with its exported `version`.
  Disabling, enabling, replacing and uninstalling a plugin take effect for
  the list at once; a host that registers backend plugins only when it
  launches lists a newly installed or updated backend plugin
  only after a restart of Lithe (see [Hot activation](#hot-activation)). The
  caller must have declared the function, otherwise
  `plugin.function.notDeclared`. A listed provider's backend need not be
  running.
- `invoke` calls one provider. `context` is required: a workspace context
  the caller learned from the [workspace service](#workspace-contexts-and-capability-discovery),
  checked like every call context. `params` is a JSON object and defaults
  to `{}`. `timeoutMilliseconds` is a positive integer, defaults to 60 000
  and is capped at 600 000. A field the method does not define is `-32018`,
  `plugin.host.unsupportedOption`. The reply is `{ value }`, where `value`
  is the provider's result (`null` is a result).
- `parentOperationID` is optional: a string of 1 to 128 bytes, otherwise
  `-32602`, `plugin.host.invalidParams`. A backend that makes a nested call
  while it serves a relayed call sets it to the `operationID` of the
  `lithe/function/invoke` it is serving (the field shown in
  [The caller field](#the-caller-field)), so Core knows which call the new
  one belongs to. Its effects are described in
  [The call chain](#the-call-chain). A backend should always set it: without
  it Core treats the new call as a child of every relayed call the backend is
  serving.
- The caller cancels a call with `$/cancelRequest` for its `invoke` request
  id; it fails with `plugin.host.cancelled`.

Core checks, in this order, and refuses a call before anything is written to
the provider; the first failing check wins:

| Check | Code |
| --- | --- |
| The caller declared the function | `plugin.function.notDeclared` |
| The provider is installed and enabled | `plugin.function.providerDisabled` |
| The provider exports the function | `plugin.function.notExported` |
| The declared and exported versions are equal | `plugin.function.versionMismatch` |
| The context is open, and has this generation | `plugin.host.contextExpired` |
| The params are at most 256 KiB | `plugin.function.payloadTooLarge` |
| The call named by `parentOperationID` is still running | `plugin.host.cancelled` |
| The provider is not on the call chain, the caller included | `plugin.function.callCycle` |
| The chain has at most 4 calls | `plugin.function.depthExceeded` |
| The caller has at most 8 relayed calls running | `plugin.function.tooManyCalls` |

A provider's own failure keeps its meaning. The reply is a JSON-RPC error
with `data: { "code", "details" }`; when the provider's function answered with
an error, `code` is `plugin.function.failed` (`-32070`), `message` is the
provider's message cut to 1024 bytes, and `details.pluginErrorCode` is the
provider's own `error.data.code`. A reply with no `result`, or with one over
1 MiB serialized, is `plugin.function.invalidResult` (`-32071`); any other
result over 256 KiB is `plugin.function.payloadTooLarge`. Neither number is
`-32603`, which stays `plugin.host.failed`, a failure inside Core. The relay's deadline passing is
`plugin.host.timeout`. A call that is running normally ends through the
provider session's own timeout; if the provider has still not answered 2
seconds after the deadline, the relay ends the call with
`plugin.host.timeout` itself and cancels the provider's operation. A
provider whose backend exits, or that withdraws
the function, while the call runs ends it with
`plugin.function.providerUnavailable`; a provider that is disabled or
uninstalled, or whose update stops exporting the function or changes its
version, ends it with `plugin.function.providerDisabled`. A caller whose
update stops declaring the call ends it with `plugin.function.notDeclared`.
A workspace context that the host closes, or replaces with a newer
generation, ends the relayed calls that carry it with
`plugin.host.contextExpired`: both the calls still waiting for a provider and
the calls already running, whose provider also receives `$/cancelRequest`.
Core never restarts a backend or retries a call to finish one.

`fixtures/backend/function-protocol.json` holds the cases: the host requests
(`hostRequests`), the numbers of every failure (`relayErrors`) and the
`caller` field (`invocationCallers`).

#### The call chain

Core records the chain a call belongs to. A provider that makes a call while it
serves a relayed call names that call in `parentOperationID`. The new call is
then a child of that call only:

- Its chain is the chain of that call plus the caller.
- Cancelling that call, its timing out, or its ending cancels the new call.

A call to a plugin already on the chain, including a plugin calling itself, is
`plugin.function.callCycle`: the plugin on the chain is waiting for the call
that would reach it. A chain has at most 4 calls. So a provider that is asked
to apply values must not call back the plugin that asked inside that call; it
records the values, or calls after the call ends.

- If `parentOperationID` names a call the host started directly, not a relayed
  one, the new call starts a new chain.
- If it names a call this backend is not serving (one that has finished, or
  one that never existed), the call is refused with `plugin.host.cancelled`
  and the message "The call this request belongs to is not running."
- If it is omitted, the call counts as a child of every relayed call the
  backend is serving at that moment; SDKs should always fill it in.

Cancelling a call, its timing out or ending, or the end of its caller's
session, cancels the calls made as its children, down the chain, and each
provider receives `$/cancelRequest`. The relay never retries a call.

#### Isolation between backends

Core writes to each backend session through a queue of its own. A backend
that stops reading its standard
input only delays the calls and replies sent to it; the relayed calls of other
plugins continue. If a write to a backend stays blocked past the request
timeout, Core ends that backend's session as a transport failure
(`transportFailed`, stage `relayWrite`), and the calls of that session end like
those of any session failure.

#### The caller field

For every relayed call Core forwards `lithe/function/invoke` to the provider
as for any call (see [Invocation](#invocation)) and adds one top-level field:

```json
{
  "functionID": "project.describe",
  "operationID": "7",
  "context": { "contextID": "w1", "generation": 1 },
  "params": { "project": "app" },
  "caller": { "pluginID": "dev.lithe.fixture.python" }
}
```

- `caller.pluginID` is written by Core from the identity of the calling
  session. It is a sibling of `functionID`, `operationID`, `params` and
  `context`, never inside `params`, and the caller cannot supply it: a
  `lithe/host/functions/invoke` request carrying a top-level `caller` is
  refused with `-32018`, `plugin.host.unsupportedOption`. A `caller` key
  inside the caller's own `params` is ordinary data and is passed unchanged.
- A call the host itself started has no `caller` field. Absent means the
  host.
- A provider that keeps per-caller state (for example a slot per calling
  plugin) keys it by this ID, which cannot be forged.

#### Providers that are not running

If the provider's backend is not running, Core waits for it and emits the
runtime event `functionProviderStartRequired` with
`result: { "pluginID" }` on the calling session, once per waiting provider.
The host starts that plugin's backend as an ordinary plugin start, and Core
dispatches the call when the provider has negotiated the protocol and registered
the function. If that takes longer than 30 seconds the call fails with
`plugin.function.providerUnavailable`; the relay's deadline still applies.
A host that cannot start the backend ignores the event, and the call ends the
same way.

#### Remote workspaces

Backends run on the machine that runs Lithe for a remote workspace too, so the
relay dispatches a call whose context is a remote workspace like a local one,
and the exported `context` value `"workspace"` means a workspace of either
authority. The callee learns the authority from `getContext`, and its own host
requests for that context reach the remote host or are
`plugin.host.authorityUnsupported` by the rules of each service; the relay
neither reads nor rewrites paths in the params or the result.

#### Hot activation

Disabling, enabling, replacing and uninstalling a plugin take effect for the
relay at once and need no restart of Lithe or of any other plugin.
The host sends the plugin and workspace-context snapshot with the Core
command `lsp.configureFunctionRelay`
([Rust Core API](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/rust/contracts/rust-core-api.md)),
and calls the new snapshot no longer allows end at once with the errors above.

Installing or updating a plugin that has a backend is different on a host that
registers backend plugins only when it launches: that host lists
a newly installed or updated backend plugin in `providers` only after a
restart of Lithe.

### Compatibility

- Private functions add no manifest field. `pluginFunctions` is a capability
  (`requires.pluginFunctions: 0`), so only a plugin that exports or calls
  functions is refused by a host that cannot relay them.
- A backend that does not answer `litheFunctions` (a build-only backend) keeps
  serving its language and its `litheBuild` requests and receives no function
  calls; its function requests are answered with `-32601`.
- A new host capability or optional field is added within the version
  ([Extending the host services](#extending-the-host-services)); only a change
  an existing backend would misread gives `backend` version 1, and the protocol
  moves with it.
- `fixtures/backend/function-protocol.json` holds the golden cases: host
  requests (`hostRequests`), call contexts (`invocationContexts`), the caller
  of a relayed call (`invocationCallers`), host failure codes
  (`hostFailures`), relay failure codes (`relayErrors`), channel failure codes
  (`channelErrors`), and host notifications (`hostNotifications`). Rust Core tests run them, and a
  scripted backend covers routing, result, failure, cancellation, deadline,
  late reply, revocation, and a build-only backend.

### Official backend SDK

The official SDKs live next to this contract in
[`shared/plugins/sdk/`](../../sdk) and are released from this repository;
they implement this contract and never define protocol.

The host finishes processing a successful `initialize` response before it dispatches
the next backend frame, including when both arrive in one read. An SDK ready hook
runs once per successful session, after the response and buffered startup logs have
been written. It may call negotiated host methods immediately while the SDK continues
reading replies. No additional handshake message is required. Workspace notifications
can overlap the hook; serialize changes to the same plugin registrations. A rejected
handshake does not run ready hooks, and shutdown ends outstanding host requests.
All four official SDKs also expose the session's `initialize.locale` tag
(`None`/`null`/`("", false)` when unset, committed once initialization becomes ready).

[`sdk/node`](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/shared/plugins/sdk/node/README.md) is the official SDK for backends
started through a `node` runtime launch. It implements this protocol with
its host services, `litheBuild`, and VCS providers, so a plugin author writes
only handlers. It is released (`sdk-node-v<version>`) as a `.tgz` with its
SHA-256 for plugins to vendor into their package. It enforces the rules above on the backend side: `lithe/*` methods are never sent, stdout
carries only protocol frames, `PluginError` is the only way to set a
`pluginErrorCode`, processes started for a call end with it, and its state
store refuses the plugin package.

[`sdk/java`](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/shared/plugins/sdk/java/README.md) is the Java twin for backends
started through a `java` runtime launch. It implements this protocol with
its host services and `litheBuild`, but not VCS providers. It needs Java 8 or
newer, has no runtime dependencies, and is released as a JAR with its SHA-256
for plugins to shade into their backend. It enforces the same rules with the same error
mapping, with one difference: on Java 8 without process groups it stops only a
cancelled tool's direct child, and the rest ends with the backend.

[`sdk/rust`](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/shared/plugins/sdk/rust/README.md) is the SDK for
[plugin backends](#plugin-backend) and own-process
[build providers](#build-providers), which ship as packaged executables. It
implements this protocol with its host services and `litheBuild`, but not VCS
providers. It needs Rust 1.87 or newer, depends only on `serde`, `serde_json`
and `base64`, and is released (`sdk-rust-v<version>`) as a `.crate` archive with its SHA-256, or
used as a Git dependency pinned by the tag. It enforces the same rules: on Unix it
points stdout at stderr so only protocol frames reach the host, and a panic
ends only its call, reported like any unexpected failure.

[`sdk/go`](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/shared/plugins/sdk/go/README.md) is the Go SDK for
[plugin backends](#plugin-backend), which ship as packaged executables. It
implements this protocol with its host services, `litheKeymapImport`, and
`litheBuild` 0 and 1, but not VCS providers. It needs Go 1.27.4 or newer, uses only the
standard library, and is released as Go module tags
(`shared/plugins/sdk/go/v<version>`) that plugins pin through `go.sum`. It
enforces the same rules: on Unix it moves the protocol to a duplicate of the
stdout descriptor and points stdout at stderr so only protocol frames reach the
host, and a panic in a handler ends only that call, reported like any
unexpected failure.

The Node.js and Java SDKs each have a sample build provider
(`sdk/*/examples/sample-build`) that answers one end-to-end scenario driven
through a real Core session; the Rust and Go SDKs' sample backends
(`sdk/rust/examples/sample-backend`, `sdk/go/examples/sample-backend`) answer
the same plugin backend scenario, in which
the test plays the host: it serves the credential requests and the
workspace, file watch and window requests, delivers a command and a context
change, and checks that cancellation reaches the host. That repository runs
them against the Lithe commit its contract copy pins, and weekly against the
latest development branch of Lithe.

No SDK adds a wire field: a backend written without one is equally valid.

## Outcomes and error codes

`plugins.declarative.*`, `plugins.marketplace.*`, `build.*`, `vcs.*`, and `project.*` commands return `{"status": "ok", …}` or
`{"status": "rejected", "error": {"code", "message", "field"?}}`. A malformed
command payload is a Core `invalid_request` failure instead.

| Code | Reported by | Meaning |
| --- | --- | --- |
| `plugin.manifest.invalid` | Core | Malformed manifest, unknown field, or broken cross reference |
| `plugin.schema.unsupported` | Core | `schemaVersion` is not `0` |
| `plugin.api.unsupported` | Core | `pluginAPIVersion`, or a capability version in `requires`, is not supported by this Core build or, when the host sent `hostCapabilities`, by the host |
| `plugin.permission.unknown` | Core | Unknown permission |
| `plugin.permission.undeclared` | Core | A provider or build system is declared without its permission |
| `plugin.activation.invalid` | Core | Missing or orphan activation event |
| `plugin.dependency.missing` | Core | No installed plugin offers an [extension point](#extension-points) the plugin extends |
| `plugin.dependency.disabled` | Core | The plugin that offers the point is switched off |
| `plugin.dependency.versionMismatch` | Core | The installed plugins offer the point only in other versions |
| `plugin.dependency.blocked` | Core | The plugin that offers the point lacks a plugin it depends on itself |
| `plugin.runtime.undeclared` | Core | A tool that a launch, a runtime dependency or a debug adapter names and `requiresTools` does not list; `field` names where it is used |
| `plugin.run.invalidStart` | Core | The params of `lithe/host/run/start` are malformed, name a tool the manifest does not require, or leave the workspace or package; `field` names the part |
| `plugin.debug.invalidStart` | Core | The params of `lithe/host/debug/start` are malformed, or `configuration` holds a key the host reserves; `field` names the part |
| `plugin.debug.unknownAdapter` | Core | `lithe/host/debug/start` names an adapter the plugin does not declare |
| `plugin.debug.foreignAdapter` | Core | `lithe/host/debug/start` names an adapter of another plugin |
| `plugin.debug.limitExceeded` | Core | A `debug/start` configuration is larger than 256 KiB |
| `plugin.toolchain.launchMismatch` | Core | A tool definition's `launch` template cannot carry the entry, runtime arguments or arguments a launch supplies, or needs a part the launch left out |
| `plugin.template.invalid` | Core | Unknown, misplaced, or unguarded template variable |
| `plugin.path.invalid` | Core | A request path leaves the workspace, or a declared path leaves its base directory |
| `plugin.test.invalidIdentifier` | Core | Empty or multi-line test identifier |
| `plugin.test.unsupportedProject` | Core | No project marker in the workspace |
| `plugin.execution.unavailable` | Core | The plugin has no run/test provider for the language |
| `plugin.integration.unsupported` | Core | A `hostIntegration` ID; Core implements none |
| `plugin.launch.unavailable` | Core | The plugin has no language server for the language, no provider process for the build system, or no such VCS provider |
| `plugin.build.unavailable` | Core | The plugin declares no such build system, or the build system does not declare the requested operation |
| `plugin.build.invalidSelection` | Core | A build request selects a scope, target, filter, or argument the declaration does not allow, or misses a required path |
| `plugin.build.invalidOutput` | Core | Build-tool output or a report does not fit its decoder |
| `plugin.build.untrustedWorkspace` | Core | The plan would run project code and the user has not trusted the workspace; see [Workspace trust](#workspace-trust) |
| `plugin.build.invalidRunConfiguration` | Core | A saved configuration of a [run configuration type](#run-configuration-types) holds a value the type no longer accepts; `field` is `values.<fieldID>` |
| `plugin.build.invalidBeforeLaunchTask` | Core | A step of a [before-launch task](#before-launch-tasks) holds a value the task no longer accepts; `field` is `values.<fieldID>` |
| `plugin.build.invalidLocalization` | Core | The `runConfigurationTypes`, `beforeLaunchTasks`, `buildSystems`, `buildOptions` or `buildRunEditors` part of a [translation file](#translations) does not fit the declarations; the host shows the next candidate or the manifest text |
| `plugin.launch.invalidRequest` | Core | A launch plan request has an unusable directory or an unknown architecture |
| `plugin.launch.untrustedWorkspace` | Core | The process would run project code and the user has not trusted the workspace; see [Workspace trust](#workspace-trust) |
| `plugin.launch.notBackend` | Core | `decodeLaunch` named a language server that the plugin backend does not launch |
| `plugin.agents.launchEnvironment` | Core | An agent's native launch function answered environment variables (`environment` or `env`) |
| `plugin.agents.undeclaredTool` | Core | An agent's native launch function answered a tool other than the agent's `tool` |
| `plugin.agents.invalidLaunch` | Core | An agent's native launch function answered another malformed command line |
| `plugin.launch.invalidResult` | Core | A [backend-resolved launch](#backend-resolved-launch) answer is malformed, unknown in a field, or over a bound |
| `plugin.launch.outsidePackage` | Core | The answer's packaged executable leaves the plugin package |
| `plugin.launch.undeclaredTool` | Core | The answer's tool is not one of the plugin's tool definitions |
| `plugin.launch.unwritablePath` | Core | The answer writes outside the state, workspace state, log, and temporary directories |
| `plugin.grammar.invalid` | Core | A language's grammar file is not a TextMate grammar Core accepts; `field` names the failing part |
| `plugin.grammar.unavailable` | Core | The plugin declares no grammar for the language |
| `plugin.settings.invalidLocalization` | Core | A [translation file](#translations) does not fit its manifest or format; the host shows the next candidate or the manifest text |
| `plugin.ui.invalidLocalization` | Core | The `ui` or `agents` part of a [translation file](#translations) does not fit the manifest's `ui` / `agents` declarations or label limits; the host shows the next candidate or the manifest text |
| `plugin.vcs.reserved` | Core | A VCS provider claims the ID of the built-in Git support |
| `plugin.vcs.invalidOutput` | Core | A VCS provider's reply does not fit the [VCS provider contract](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/rust/contracts/vcs-provider-v1.md) |
| `plugin.index.invalid` | Core | Malformed index root or entry, or an invalid URL, checksum, platform, version, or date |
| `plugin.index.schemaUnsupported` | Core | The index `schemaVersion` is not `0` |
| `plugin.index.officialNamespace` | Core | A third-party source lists a `dev.lithe` ID |
| `plugin.index.duplicate` | Core | An index lists the same plugin ID more than once, or an unreviewed list names an ID of the index |
| `plugin.index.ownerNamespace` | Core | An unreviewed list names an ID outside `io.github.<repository owner>` |
| `plugin.index.platformUnsupported` | Core | No version has an archive for this platform (availability, not a rejection) |
| `plugin.index.apiUnsupported` | Core | Only versions needing a plugin API or a capability version the host does not run list this platform (availability, not a rejection) |
| `plugin.recommendations.invalid` | Core | Malformed companion recommendation catalog root or entry (`pluginID`, `markers`, `extensions`, or `coveredBy`) |
| `plugin.recommendations.schemaUnsupported` | Core | The companion recommendation catalog `schemaVersion` is not `0` |
| `plugin.recommendations.duplicate` | Core | A companion recommendation catalog lists the same `pluginID` more than once |
| `plugin.source.invalid` | Core | A marketplace source URL cannot be used |
| `plugin.package.mismatch` | Core | A downloaded package's ID or version differs from its index entry |
| `plugin.archive.checksumMismatch` | Host | A downloaded archive does not match the index SHA-256 |
| `plugin.download.failed` | Host | An index or archive could not be downloaded |
| `plugin.signature.missing`, `plugin.signature.invalid`, `plugin.signature.untrusted` | Host | Package signature problems |
| `plugin.launch.missing` | Host | The packaged language server is missing or not executable |
| `plugin.command.missing` | Host | None of the commands a `systemCommand` launch names is on `PATH`, in the plugin's managed command directory, or in a default directory the host recorded; the host offers the [command installer](#command-installers) when there is one |
| `plugin.commandInstaller.unknown` | Core | `installerID` names no command installer of the plugin |
| `plugin.commandInstaller.targetUndeclared` | Core | The installer does not declare the requested target (`field: "target"`), or has no `toolDefault` to read a default directory for (`field: "installerID"`) |
| `plugin.commandInstaller.directoryInvalid` | Core | A tool installer's `managed` plan has no absolute `installDirectory` for this platform, or a `toolDefault` or download plan was sent one |
| `plugin.commandInstaller.probeOutputsInvalid` | Core | `outputs` does not hold one entry for each directory probe |
| `plugin.commandInstaller.platformInvalid` | Core | `platform` names an operating system or architecture no archive may target, or a download plan was sent no `platform` |
| `plugin.commandInstaller.unavailable` | Core | A download installer has no archive for the requested `platform` |
| `plugin.commandInstaller.failed` | Host | A tool installation exited unsuccessfully |
| `plugin.commandInstaller.downloadFailed` | Host | A download installation could not download its archive from `url` or any mirror |
| `plugin.commandInstaller.checksumMismatch` | Host | A downloaded archive does not match its pinned SHA-256 |
| `plugin.commandInstaller.archiveInvalid` | Host | A downloaded archive is not a safe `zip` or `tar.gz` below its `stripPrefix` |
| `plugin.commandInstaller.timedOut` | Host | The installation ran past `timeoutMilliseconds` and was stopped |
| `plugin.commandInstaller.commandsMissing` | Host | The installation finished but a command it provides is not in its directory |
| `plugin.runtime.missing` | Host | A tool a launch needs cannot be found, or is older than its `minimumVersion`, when the server starts |
| `plugin.web.unknownMethod` | Host | A plugin page called a bridge method the host does not implement |
| `plugin.web.invalidRequest` | Host | A bridge call has malformed parameters |
| `plugin.web.forbidden` | Host | A bridge call names an instance, run, or path outside the page's plugin or workspace, or the page is closed |
| `plugin.function.invalidReference`, `plugin.function.invalidParams`, `plugin.function.unavailable`, `plugin.function.wrongPlugin`, `plugin.function.unknown` | Core | A [plugin-function](#plugin-functions) call is refused before it reaches the backend |
| `plugin.function.failed`, `plugin.function.invalidResult`, `plugin.function.revoked` | Core | A plugin-function call ended without a usable result |
| `plugin.function.invalidRegistration` | Core | A backend's register or unregister request was refused as a whole |
| `plugin.function.notDeclared`, `plugin.function.notExported`, `plugin.function.providerDisabled`, `plugin.function.versionMismatch` | Core | A [relayed call](#cross-plugin-calls) is refused: the caller did not declare it, the provider does not export (or has not registered) the function, the provider is not enabled, or the declared and exported versions differ |
| `plugin.function.callCycle`, `plugin.function.depthExceeded`, `plugin.function.tooManyCalls`, `plugin.function.payloadTooLarge` | Core | A relayed call is refused by a bound: the provider is already on the call chain, the chain is too long, the caller has too many relayed calls running, or the params or result are too large |
| `plugin.function.providerUnavailable` | Core | The provider's backend did not start in time, exited, or withdrew the function while a relayed call waited for it |
| `plugin.channel.notDeclared`, `plugin.channel.peerDisabled`, `plugin.channel.versionMismatch`, `plugin.channel.peerUnavailable`, `plugin.channel.closed` | Core | A [channel](#plugin-channels) between two plugins was refused or ended |
| `plugin.project.unavailable` | Core | The plugin declares no such project generator |
| `plugin.project.invalidLocalization` | Core | A project generator translation has invalid text, a duplicate key, an unknown field or an undeclared ID. The catalog keeps the original labels if no candidate is valid. |
| `plugin.project.invalidInput` | Core | The project name or a field value is not accepted; `field` is `projectName` or `values.<id>`, or a step whose expanded path leaves the project |
| `plugin.project.templateInvalid` | Core | A template directory is missing, too large, contains a symbolic link or non-UTF-8 file, or uses an unknown variable |
| `plugin.project.invalidURL` | Core | An archive address does not expand to an HTTPS URL (HTTP only for loopback hosts) without credentials, query, or fragment |
| `plugin.project.archiveInvalid` | Core | A downloaded archive is not a zip, has an entry outside the destination, a symbolic link, a file that already exists, or expands beyond the size limit |
| `plugin.project.generationFailed` | Host | A command step failed or timed out, a download failed, or the project could not be moved into place |
| `plugin.function.recursiveCall` | Core | A backend asked the host to dispatch a domain operation or function |
| `plugin.host.unavailable` | Core | A backend asked for a host method the protocol does not define |
| `plugin.host.permissionDenied` | Core | A backend asked for a [host service](#host-services) its plugin's permissions do not grant |
| `plugin.host.invalidParams` | Core | A host-service request has malformed params |
| `plugin.host.unsupportedOption` | Core, Host | A host-service request names a field the host does not implement; `details.option` names it |
| `plugin.host.failed` | Core | The host could not complete a host-service request |
| `plugin.host.contextExpired` | Host | The request names a workspace context that closed or has a newer generation |
| `plugin.host.authorityUnsupported` | Host | The context's authority (for example a remote workspace) does not implement the operation |
| `plugin.host.versionConflict` | Host | A versioned write names an older version than the current one |
| `plugin.host.limitExceeded` | Core, Host | A host limit on size, count, or rate was exceeded |
| `plugin.host.cancelled` | Core, Host | The backend cancelled the host request, or the host stopped it |
| `plugin.host.timeout` | Host | The host's own deadline for the operation passed |
| `plugin.host.notFound` | Host | The named resource does not exist |
| `plugin.host.toolUnresolved` | Host | A tool definition the request names resolves to no executable; `details` is `{ tool, reason }` |
| `plugin.host.readOnly` | Host | The resource or workspace cannot be written |
| `plugin.host.preconditionFailed` | Host | A state the request requires does not hold |
| `plugin.host.busy` | Host | The resource is in use; retry later |
| `plugin.host.rateLimited` | Host | Too many requests in a period |
| `plugin.host.languageServerUnavailable` | Core | The plugin's language server is not running for the context, or stopped while a request was in flight |
| `plugin.host.languageServerError` | Core | The language server answered a forwarded request with an error; `details` is `{code, message}` |
| `plugin.host.methodNotDeclared` | Core | A forwarded method or command is not in the server's declared session |
| `plugin.host.foreignContribution` | Core | The named language server belongs to another plugin |
| `plugin.host.remoteDisconnected` | Host | The connection to the remote host was lost while the operation ran |
| `plugin.host.platformUnavailable` | Host | The plugin has no package or managed runtime for the remote host's platform |
| `plugin.host.alreadyExists` | Host | The target of a file change already exists |
| `plugin.host.diskChanged` | Host | A save found the file changed or deleted on disk and wrote nothing |
| `plugin.backend.exited` | Host | A page's call, or a host operation for the backend, ended because the backend process exited |

Host-facing plugin states are `notInstalled`, `installed` (enabled or
disabled), `running`, `restartRequired`, `updateRequired`, and `failed`.

## Theme contributions

A package can supply **only** `contributes`. The [complete example](fixtures/manifest/themes.plugin.json)
uses API-27 with `requires.ui: 0` and permission `ui.contribute`. No backend,
activation event, file URL or host method is required. Hosts predating this
addition reject the unknown field at installation. Omitting it changes nothing.

* `contributes.themes` holds up to 16 inline v1 documents. Each has a distinct
  local `id`, a display `name`, `version: 1` and `type` of `light` or `dark`.
  Use lowercase portable IDs matching `[a-z][a-z0-9_-]{0,63}`, excluding device
  names. Select the theme as `plugin:<plugin ID>:<id>`. Optional `extends`
  names a built-in or plugin theme of the same appearance. User files
  (`custom:`) cannot be parents. Missing parents, cycles and chains over 16
  levels reject the selection. See the [theme contract](../../../../rust/contracts/themes.md)
  for palette references, color IDs, overrides, scope rules and diagnostics.
* `contributes.colors` holds up to 64 distinct local IDs matching
  `[a-z][a-z0-9-]{0,39}`. Supply `description`, `light` and `dark` literal hex
  defaults. Only the owning page receives `--lithe-plugin-<id>`; themes and
  overrides address it as `plugin.<plugin ID>.<id>`. The ordinary
  `--lithe-*` variables are unchanged. A theme switch delivers the existing
  `ui.themeChanged` notification even within one appearance.
* `contributes.snippets` holds [editor snippets](#snippet-contributions).
* At least one section must be nonempty. Invalid structure, identity, bounds
  or duplicate local IDs produce `plugin.manifest.invalid` and prevent
  admission. Missing permission produces `plugin.permission.undeclared`.
  Individual invalid theme colors produce selection-time warnings and fall
  back. Disabling, uninstalling or replacing a plugin refreshes the available
  choices and variables. A removed contribution cannot execute, mutate
  settings or write to its package.
* SDK manifest helpers are available in [Rust](../../sdk/rust/README.md),
  [Go](../../sdk/go/README.md), [Node](../../sdk/node/README.md) and
  [Java](../../sdk/java/README.md). They serialize data for packaging. The
  host remains responsible for validation, errors, logging and lifecycle.

### Snippet contributions

`contributes.snippets` holds up to 512 pieces of text that editor completion
offers, with the same `requires.ui: 0` and `ui.contribute`. No backend runs.
See the [example](fixtures/manifest/snippets.plugin.json). Each entry has:

| Field | Meaning |
| --- | --- |
| `prefix` | The word that offers the snippet: 1–64 characters without white space |
| `body` | The text, at most 16 KiB, in LSP snippet syntax: `$1`, `${1:default}`, `${1\|one,two\|}`, and `$0` for the last place. Variables are not replaced |
| `description` | Optional; one line of at most 256 characters shown beside the prefix |
| `languages` | 1–32 language IDs the snippet is offered in, compared without case |

A snippet is offered where the text before the caret ends in the start of its
prefix, without regard to case, and at the start of a word. On an empty place
every snippet of the language is offered. Accepting one replaces what was
typed; its later lines get the indentation of the line it is inserted in.
Tab visits the numbered places in order, Shift+Tab goes back, and a repeated
number shows the text the first one had. Editing elsewhere, Escape or reaching
the last place ends this. The same holds for a completion item with
`insertTextFormat: 2` from a language server or a completion provider.

Which requests offer snippets is the host's choice. The Lithe desktop app
offers them when the user asks for completion, and while typing only as part of
a request that a plugin's completion provider answers alone.

### Runtime themes

A backend can offer themes it made, for example from a file of another tool,
with `lithe/host/themes/register` and the permission `themes.register`.
`{context, themes}` takes 1–16 theme documents, at most 1 MiB together, under
the rules of `contributes.themes`. The user selects one as
`plugin:<plugin ID>:<id>`, like a declared theme, in every window.

The themes stay until `subscriptions/dispose`, or until the context or the
session closes; to change them, register again and dispose the old subscription.
A registered theme stands in for a declared one with its ID. A session holds at
most 4 registrations, a fifth is `limitExceeded`. While a selected theme is not
registered, the window uses the built-in one of the same appearance, so a theme
that must be there at startup belongs in the manifest. Registering a theme
selects nothing.

## Host-owned workbench UI

`ui` contributions need `requires.ui: 0` and the `ui.contribute` permission.
UI-only packages may omit `languages`. See `fixtures/manifest/hello-lithe.plugin.json`
and the UI cases in `fixtures/manifest/invalid-manifests.json`.

- `ui.terminalProviders`: [native terminal implementations](#native-terminal-providers).
- `ui.toolWindows`: up to 64 entries with stable `id`, `title`, initial `placement`
  (`left`, `bottom`, `right` or `project`), integer `order` (default 0), and one body.
  Use [Project tree roots](#project-tree-roots) for a read-only library browser.
- `ui.windows`: up to 16 [application windows](#application-windows), outside
  every workspace window.
- `ui.newItems` offers [templates in the project tree](#new-files-and-directories).
- `ui.commitActions`: up to 8 buttons beside the commit message, see
  [Staged changes and commit actions](#staged-changes-and-commit-actions).
- `ui.customEditors`: up to 16 [editors for files](#custom-editors), shown in the
  tab of the file.
- `ui.fileMenus`: up to 16 sets of [context menu entries for files](#file-menus).
- `ui.commands`: up to 128 entries with stable `id`, `title`, integer `order`
  (default 0), and nonempty `placements` (`commandPalette`, `toolbar`, `menu`).
  A command opens one of the same plugin's windows, a tool window with
  `toolWindowID` or an application window with `windowID`, never both. A
  command with neither runs on the plugin's backend.
- IDs use the plugin ID followed by a dot and a suffix. Duplicate or foreign
  identities, invalid references, unsupported placements and executable UI
  fields are rejected with `plugin.manifest.invalid`.
- Titles are at most 256 UTF-8 bytes and window text at most 65536 UTF-8 bytes.
  Text is displayed literally; it is never evaluated as HTML or a script.
  A window shows exactly one of `text`, [`web`](#web-content),
  [`view`](#plugin-views), [`nativeView`](#native-library-views) and
  [`processView`](#process-views).
- Declare `onView:<window-id>` and `onCommand:<command-id>` for every window and
  command, and `onView:<editor-id>` for every custom editor, plus `ui.contribute`. The existing permission and activation error
  codes apply. IDs and presentation order are normalized deterministically.
- The host exposes metadata without instantiating the module. Opening an
  entry activates the plugin's UI module on demand; a disabled, quarantined
  or safe-mode-suppressed module has no executable UI entries. Disabling it
  removes the entries and closes its visible content.
- The host owns header controls, widgets, menus, theme, ordering and layout.
  Saved workspace preferences override a declaration's initial placement and
  order. Moving or hiding content does not create a new module or session.
  Unknown and temporarily absent contributions never execute an action;
  placement/order preferences remain available if the plugin returns.

A host may support mouse docking through the existing shared dock state;
that presentation behavior does not grant additional plugin execution capabilities.

### Custom editors

A plugin can offer an editor of its own for the files its patterns name, such as
a board for `board.json` or a live-rendered page for `*.md`. The editor takes the
place of the text in the tab of the file (API-28).
`fixtures/ui/custom-editor.plugin.json` is the example.

```json
"ui": { "customEditors": [{ "id": "…", "title": "Outline",
  "files": ["*.outline", "docs/**/*.md"],
  "processView": { "function": "outline.open", "protocol": 1 } }] }
```

- `ui.customEditors` has up to 16 entries with a stable `id` and `title` under
  the rules of `ui.toolWindows`, optionally `order` (default 0) and `icon`, and
  exactly one body: a [`processView`](#process-views) or a
  [`nativeView`](#native-library-views). There is no `view`, `web` or `text`
  body.
- `files` lists 1 to 32 patterns, each once. A pattern without `/` is a file name
  in any directory; one with `/` is a path relative to the workspace. `*` and `?`
  stay within one path segment and `**` is any number of whole segments. A
  pattern has at most 4 wildcards and 256 UTF-8 bytes, no blanks around it, no
  `\`, and no empty, `.` or `..` segment. ASCII case is ignored. A file outside
  the workspace is matched by its name only.
- The manifest also needs `backend`, `requires.ui: 0`, `ui.contribute`,
  `documents.read` and `onView:<editor-id>`, and `requires.nativeUI` for a
  `nativeView`. `editor.edit` lets the editor change the document.

**Choosing.** Installing a plugin does not change how a file opens. The host
offers the editor where the file is open, beside the text editor, and the user
can choose it for all files of the pattern that matched. The closest pattern
comes first: a path before a name, one without wildcards before one with, then
the longer one. The user can always go back to the text. The host does so by
itself, keeping the choice, while the editor is unavailable: the plugin is
disabled or gone, its body fails to load, or the file is one the host opens only
as text because of its size. A file over 128 KiB still opens in the editor, which
reads it [in parts](#reading-a-long-document).

**The document stays the host's.** The custom editor and the text editor show
one buffer, with one undo history, one unsaved state and one tab. The plugin
never writes the file:

- It reads the text with `documents/getSnapshot`, which includes unsaved changes;
  a text over 128 KiB [in parts](#reading-a-long-document).
- It changes the text with `editor/applyEdits` and the `version` it has read. The
  change is one undo step, marks the document unsaved, and reaches everything
  else that shows the document. `plugin.host.versionConflict` means the text has
  changed since; read it again.
- It follows the document with `documents/watch`, below. Undo, a reload from
  disk, another plugin and the text editor change it too.
- Saving, saving automatically, undo, redo and the question before closing an
  unsaved file work as for any other file. The keys for them go to the host, not
  to the editor's body. `documents/save` is there for an editor with a save button.
- Finding is the editor's. The host tells a `processView` of the user's find and
  replace commands with the [`find` message](#process-views).

**Opening.** The body learns its document when it opens:

- A `processView` is called with the `surface`
  `{customEditorID, document:{documentID, path}}`.
- A `nativeView` is bound with the surface `customEditor:<editor-id>`. A library
  that exports `int32_t lithe_native_editor_document(void *instance, const char
  *document)` is then called once, before the first drawing, with the UTF-8 JSON
  `{"documentID","path"}`. Zero accepts it; anything else, and a library without
  the export, leaves the file in the text editor. The text is valid during the
  call only.

`path` is that of the document summary. Each tab has an instance of its own. The
view ends when its tab closes, the user goes back to the text, or the plugin
stops; what it has not written into the document by then is lost, so an editor
writes changes as they are made.

**`documents/watch`** takes `documentID` and answers `{subscriptionID}`. Events
arrive through `subscriptions/notify`:

- `{document:<summary>}` after the text, the unsaved state, the path or another
  member of the summary has changed. The host may join changes that follow each
  other closely; the last one is always sent. The text is not in the event: read
  it when `version` is not the one the plugin has. A plugin's own edits are
  reported too, with the version `editor/applyEdits` answered.
- `{closed:true}` when the document has closed. It is the last event, and the
  subscription is gone.

A document that is not open is `plugin.host.notFound`. A session has at most 64
of these subscriptions, `plugin.host.limitExceeded` beyond them.
`subscriptions/dispose` ends one. The method works for any open document,
with or without a custom editor.

A host that shows no custom editors ignores the entries. Core matches files and
keeps the user's choice with `plugins.customEditors.resolve` and
`plugins.customEditors.choose`, so every host decides alike.

### File menus

A plugin can add entries of its own to the context menu of the files its
patterns name (API-03). `fixtures/ui/file-menu.plugin.json` is the example.

```json
"ui": { "fileMenus": [{ "id": "…", "files": ["*.outline"], "places": ["editor"],
  "mode": "replace", "items": [
    { "id": "…", "title": "Promote", "function": "outline.promote" },
    { "id": "…", "title": "Insert", "separatorBefore": true, "items": [
      { "id": "…", "title": "Chapter", "function": "outline.insert" }] }] }] }
```

- `ui.fileMenus` has up to 16 menus with an `id` under the rules of
  `ui.toolWindows`, `files` with the patterns of
  [custom editors](#custom-editors), and optionally `order` (default 0). The
  manifest also needs `backend`, `requires.ui: 0` and `ui.contribute`, and no
  activation event: picking an entry starts the backend.
- `places` says where the menu is opened: `editor` in the text of the file,
  `editorTab` on its tab, `projectTree` on the file in the project tree.
- `items` has 1 to 32 entries in the order they are shown, those of submenus
  included. An entry has an `id` like that of a menu, a `title`, optionally an
  [`icon`](#ui-icons) and `separatorBefore`, and exactly one of `function`, a
  [plugin function](#plugin-functions), and `items`, a submenu. A submenu holds no
  further submenu. In `l10n/<language>.json` titles are translated by entry ID
  under `ui.fileMenus`.

**Adding or replacing.** With `mode: "append"`, the default, the entries follow
those of the host. With `mode: "replace"` they take their place, and the host
moves its own entries into one submenu at the end, so that the user never loses
renaming, deleting or copying to a plugin. When several menus would replace, the
one with the closest pattern does; the entries of the others are added. Core
decides with `plugins.fileMenus.resolve`. A directory, and a selection of
several files, keep the menu of the host.

**Picking an entry** calls `function` through `lithe/function/invoke` with the
workspace as its context and these params; the result is ignored, and a failure
shows its message to the user:

| Field | Meaning |
| --- | --- |
| `itemID` | ID of the entry, so one function can serve several |
| `place` | The place the menu was opened at |
| `resource` | `{rootID, path}` of the file, or null for a file outside the workspace |
| `document` | `{documentID, path}` when the file is open in this window. `editor/getSelections` reads its selection and `editor/applyEdits` changes it, each with its own permission |
| `language` | Interface language tag |

The menu inside the body of a custom editor, a tool window or another view the
plugin draws is the plugin's own; `editor` is the text editor of the host. A
workspace the user does not trust has no plugin entries, and neither has a remote
one.

### New files and directories

A package can add entries to **New** on a local project folder (API-03,
API-33). The user selects a folder, an entry and optionally a variant, then
types a name. The host calls the selected package's backend in the current
trusted workspace. No backend call is needed to open the menu.

The optional `ui.newItems[]` array requires `ui` 0, `backend` 0, a backend,
and `ui.contribute`, `project.generate`, `workspace.metadata` and
`backend.launch`. No additional activation event is necessary. An older host
with a strict manifest parser rejects this field. A package targeting such a
host must omit it. Old manifests keep the existing New menu.

- Declare up to 16 entries. Each requires `id` (plugin ID, dot, nonempty
  suffix, 128 bytes total), `title`, `kind` (`file` or `directory`) and
  `function` (one of this backend's function IDs). Entries sort by signed
  32-bit `order` (default 0), then `id`. An optional [icon](#ui-icons) can
  name a host icon or package asset.
- Optional `variants` contains at most 16 `{ id, title }` choices in display
  order. The first is the default. A variant ID starts with `a`–`z` and uses
  lowercase ASCII, digits and hyphens, up to 64 bytes. Entry IDs and the
  combined `entryID.variantID` keys are unique among UI declarations.
  Every title is nonblank, contains no control characters and fits 256 UTF-8
  bytes. In `l10n/<language>.json`, map each of those keys to `{ title }`
  under `ui.newItems`.
- The function receives `{ actionID, directory, sourceRoot?, variantID?,
  name, language }` alongside the active workspace context. `directory` and
  an explicit `sourceRoot` are slash-separated workspace-relative paths.
  `""` denotes the workspace root. Omission of `sourceRoot` leaves inference
  to the provider. Only entries with variants receive `variantID`. The name
  is trimmed and may be qualified, but cannot contain path separators or NUL
  or be empty, `.` or `..`. `language` is the interface language.
- Return exactly `{ path, text }` for a file, `{ path }` for a directory, or
  `{ error }` for a localized validation message. `text` is UTF-8 without NUL
  and at most 128 KiB. `error` is nonblank, single-line, free of control
  characters and at most 1024 UTF-8 bytes. The path is a portable relative
  suffix under the selected directory, up to 1024 UTF-8 bytes and 32
  components. It uses `/` without empty segments, traversal, control
  characters or reserved filenames.
- The provider only proposes content. The host checks the answer with
  `plugins.newItems.decode`. Core rejects a malformed proposal with
  `plugin.ui.invalidNewItem`. On success the host rechecks the workspace,
  package and prompt before `workspace.createEntry`. Existing entries are
  never overwritten. Only missing directories below the selected folder
  may be created. The host refreshes the tree and opens a new file.

See the [sample declaration](fixtures/ui/new-items.plugin.json) and
[proposal cases](fixtures/ui/new-item-results.json).

### Native terminal providers

[Complete manifest](fixtures/ui/native-terminal.plugin.json) (API-13 / API-24).
`ui.terminalProviders` is optional; omission registers nothing. When present it is
an array of 1–16 `{id,title,nativeView,variants}` objects. No tool window or backend
is needed. Use `requires.ui: 0`, `requires.nativeUI: 0`, `ui.contribute` and
`terminal.provide`. Declare `onTerminalProvider:<id>` for each provider, not
`onView`. Only an authorized open dispatches this event. An optional same-plugin
backend follows the existing backend rules. Older strict Core versions reject
unknown fields; `nativeUI` alone does not promise a terminal adapter.

- `id` follows the shared UI namespace and uniqueness rules above, with a nonempty
  suffix and at most 128 bytes. `title` is nonblank, at most 256 UTF-8 bytes.
  `nativeView` is the required [library pin](#native-library-views), subject to
  the same package restrictions, review and explicit per-load consent. A
  terminal provider declares no `dependencies`; Core refuses the field there
  with `plugin.manifest.invalid`.
- `variants` has 1–16 complete `{id,session,surface,authority,features}` rows.
  Variant IDs are unique per provider. `session` is `stream` (host transport) or
  `managed` (provider owns session; no second host PTY). `surface` is `canvas`,
  `bitmap`, `texture` or `child`. `authority` lists one or both of `local`, `remote`.
  `features` lists 0–64 names (`[]` for none). Both lists reject duplicates.
  IDs of variants and feature names are case-sensitive `[A-Za-z0-9._-]{1,128}`.
  Unrecognized well-formed feature names are preserved, never implicit grants.
  `interactive` denotes interactive I/O and `hiddenStart` startup before display.
  All fields are required; no unknown keys or null values.
- Missing permission: `plugin.permission.undeclared`; `terminal.provide` without a
  provider, malformed rows, pins or IDs: `plugin.manifest.invalid`; mismatched
  events: `plugin.activation.invalid`. The provider permission grants **no**
  `lithe/host/terminal/*` methods, subscription or access to other terminals.
  `terminal.create` neither registers a provider nor authorizes a load.
- The [host flow](../../../../rust/contracts/rust-core-api.md#installed-providers-and-authorization)
  lists enabled, supported candidates without activation, selects one whole row,
  checks actual grants and consent, then verifies the package and ABI before binding.
  Never combine rows or substitute a local session for remote. Effective features
  are limited by the row, platform, runtime and grant. Fail closed without a match.
  Bind only this session generation. Execution approval is separate. On disable,
  withdraw entries and close bindings; a changed default affects only new sessions.
  No native binary ABI, PTY byte stream or backend RPC is defined by this metadata.
- Report one `terminalProvider/open` instead of `nativeView/open` per consented
  attempt via `diagnostics.recordPluginOperation`, with installed `pluginId`,
  `operationId`, `durationMs` and `outcome` (`finished` or `failed`, `stage` only
  on failure). Use `resolve` for file/owner/digest checks, `launch` for loading,
  `initialize` for ABI, binding or capability failure. Cancellation is not failure.
  Never record commands, paths, pins, environment, input/output, history or clipboard;
  do not emit a record per frame or wake.

### Native library views

A tool window or settings region can declare this body instead of a backend
view. The object requires two strings and allows optional `maxPending` and
optional `dependencies`; null and unknown fields are invalid. Omitting it
preserves the existing body and keyword rules.

```json
{
  "nativeView": {
    "library": "lib/panel.dylib",
    "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
  }
}
```

- `dependencies` lists package libraries the entry library imports, each one an
  object with its own `library` and `sha256`:

  ```json
  {
    "nativeView": {
      "library": "lib/panel.dll",
      "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
      "dependencies": [
        {
          "library": "lib/helper.dll",
          "sha256": "1111111111111111111111111111111111111111111111111111111111111111"
        }
      ]
    }
  }
  ```

  It holds 1 to 32 entries, each a JSON object with exactly `library` and
  `sha256` and the same portable-path and digest rules as the entry library.
  A dependency is never the view's own library, no two dependencies may name
  the same file on any platform (file names are compared without case on
  Windows), and the list is never empty or null: omit the field instead. A
  dependency may share the entry library's file name from another directory,
  because the host stages the entry under a unique loader name while each
  dependency keeps the file name the entry imports. Only tool windows and
  settings regions declare `dependencies`; a terminal provider refuses the
  field.
  Omitting it keeps the previous behavior, in which the host loads the entry
  library alone. Both projections keep the declared entries in the declared
  order, and install review pins them, so changing any digest is a new program
  to approve. A host that does not know this field refuses the manifest with
  `plugin.manifest.invalid`, exactly as it refuses any other unknown field.
- Declare `requires.nativeUI: 0` **if and only if** any body is native. Also
  declare `requires.ui: 0` and `ui.contribute`, plus `requires.settings: 0` for
  regions. A window still needs `onView:<window-id>`; a region adds no event.
  An optional backend can serve either surface under the existing `backend`
  capability and `backend.launch` permission. No `ui.web` permission is implied.
  A host lacking `nativeUI: [0]` must reject the package (`plugin.api.unsupported`,
  `requires.nativeUI`), not substitute another body. Core validation without
  host capabilities checks the contract only, not admission.
- `maxPending` limits pending requests per view. It must be an integer from 1
  through 256. Omission stays omitted in projections and means 64 at the host.
  This does not change v1: only one request may be in flight at a time.
  Changing this limit alone does not change the approved library or digest.
- `library` is a literal package-relative path of at most 256 ASCII bytes.
  Use only letters, digits, `.`, `_`, `-` and `/` separators. No empty, dot,
  parent, trailing-dot or device components. A nonempty filename stem must
  precede `.dylib`, `.so` or `.dll`. No templates, URLs or search paths.
  `sha256` is exactly 64 lowercase hexadecimal digits over the library bytes.
  Invalid declarations use `plugin.manifest.invalid`. Both projections keep
  the object intact; it is never a `plugins.ui.applyResult` surface.
- The installer must reject links and escapes and check that the resource is
  a regular file inside the package. Before **each load**, the desktop host
  must obtain explicit consent for in-process code, recheck the installed
  owner and every path component without following links, and verify the
  digest of the file it will load and of every declared dependency. Reject
  missing, changed or incompatible files. When a host resolves declared
  dependencies it stages the entry library under a unique loader name and
  each verified dependency beside it under the file name the entry imports,
  in one private directory, and itself resolves nothing further from the
  package, the current directory or a search path; a dependency that is not
  declared is never staged. The platform loader's own defaults still apply
  to the staged libraries: on Linux, `ld.so` may resolve an unqualified
  `DT_NEEDED` through `LD_LIBRARY_PATH` or its cache and reuse an already
  loaded object of the same name. The host neither widens that search nor
  treats it as approval. Neither the manifest, a digest match, a signature
  nor install review grants load permission. Core only validates metadata
  and never opens a library.
- The desktop adapter uses Viva's `viva_plugin_open` and may adapt
  `lithe_native_bind_v1`, `lithe_native_bind_v2`, and optional presentation or
  notification hooks (`lithe_native_notify` for `lithe/host/views/notify`,
  `lithe_native_editor_document` for a [custom editor](#custom-editors)).
  Backend functions still use the existing same-plugin protocol. No raw Core
  handle is exposed.
  Report load failures through the host's unified plugin diagnostics with
  installed plugin ID, operation, stage and stable reason. Never log library
  bytes, paths, digests or payloads; do not log each draw.

### Process views

A plugin can draw a window body itself, in its own backend process, and send
the host the finished pictures. It has a whole interface toolkit at its disposal
and never runs inside the host: when it crashes or hangs, the rest of Lithe goes
on. `fixtures/ui/process-view.plugin.json` is the example (API-13).

```json
"ui": { "toolWindows": [{ "id": "…", "title": "…", "placement": "right",
  "processView": { "function": "palette.open", "protocol": 1 } }] }
```

- `function` names a private [plugin function](#plugin-functions) of the
  plugin's own [backend](#plugin-backend), under the rules of `view.function`.
  `protocol` is the version of the picture protocol the backend speaks, an
  integer from 1. Both are required. The manifest also needs `backend`,
  `requires.ui: 0`, `ui.contribute`, and `onView:<window-id>`.
- The picture protocol is that of
  [Viva](https://github.com/Lithe-IDEA/Lithe-viva/blob/main/docs/remote-windows.md),
  the toolkit the Lithe desktop draws with. `protocol` is its `remote.Protocol`.
  This contract defines only how the two processes find each other. Core checks
  the declaration and never opens the connection.
- A host that does not speak the declared `protocol` still installs the plugin
  and shows, in place of the body, that the plugin needs another version of
  Lithe. The plugin's other contributions keep working.

**Opening.** When the window first shows, the host creates a local stream
socket and calls `function` through `lithe/function/invoke`, which starts the
backend if it is not running. A tool window is called with its workspace as
`params.context` of the invoke; an application window without one. The params:

| Field | Meaning |
| --- | --- |
| `event` | `open`. A backend ignores any other event, which a later host may add. |
| `instance` | Host-chosen string naming this showing of the window |
| `surface` | `{toolWindowID}` or `{windowID}`: the declaration being shown. In an editor tab, `{toolWindowID, editorTab: {key?}}` with the `key` of [`editor/openView`](#editor-views-of-a-plugin-window). For a [custom editor](#custom-editors), `{customEditorID, document:{documentID, path}}` |
| `language` | Interface language tag, such as `en` or `zh-Hans` |
| `endpoint` | Absolute path of the socket: a Unix domain socket (`AF_UNIX`, `SOCK_STREAM`) on every platform, Windows included |

The function connects to `endpoint`, hands the connection to its toolkit and
returns; the result is ignored. The host accepts one connection for each
`open` and then removes the path. A function that fails, or that returns
without having connected, leaves the window with the reason and a way to try
again.

**Living.** The connection is the window: each window has its own, and one
backend process may serve many, in several workspaces. Size, scale, theme,
focus, input and the title travel on it, not through further calls. An open
window keeps its backend running, however long it is idle.

**Closing.** Either side closes the window by closing the connection. The
host does so when the user closes the window, its workspace closes, or the plugin
is disabled, updated or removed. It may also do so for a tool window that stays
hidden, so a backend keeps what the user would miss, such as a draft, and shows
it again on the next `open`. An editor tab keeps its connection as long as it is
open, also behind another tab, and shows the title its window has, if any. When
the plugin closes the connection, the tab closes. When the backend exits, every
window it drew shows that it stopped, with a way to start it again; the host
never restarts it in a loop.

**Messages.** Beside the pictures the connection carries messages of the two
applications, in Viva `View.Send` and `Window.OnMessage`. Each is a JSON object in
UTF-8 with a `type`. Either side ignores a type and a field it does not know. The
host sends:

| `type` | Fields | Sent |
| --- | --- | --- |
| `theme` | `theme`, `editorFont` | Right after the opening, and again when one of them changed |
| `visibility` | `visible` | When the window goes out of sight or comes back, such as behind another tab. A window starts out visible |
| `find` | `replace` | When the user asks to find in the file a [custom editor](#custom-editors) shows, by key, menu or command |

- `theme` is what the host draws with: `{name, dark, colors, origins, tokens,
  semantic}`, as a slot of [`theme.resolve`](../../../../rust/contracts/themes.md)
  has them. `colors` has every color of the
  [registry](../../../../rust/crates/theme/src/colors.json) by its ID, such as
  `ui.text` and `syntax.keyword`, as `#RRGGBB` or `#RRGGBBAA`.
- `editorFont` is the font of the code editor, `{family?, size}` with `size` in
  points. Without `family` it is the system's fixed-pitch font.
- `replace` is `true` when the user asked to find and replace, and left out
  otherwise. The editor shows a find bar of its own, as the host's works on the
  text editor only. Asked again, it puts the focus back into the bar. An editor
  of a read-only file ignores `replace`. There is no answer, and an editor
  without a find bar ignores the message.
- A window that got no `theme`, from an older host, follows the light or dark
  look the connection tells.

**Trust.** Running outside the host protects the host from the plugin's
mistakes. It is not a sandbox: a backend is a program with the user's rights, as
the install review says. The host creates `endpoint` in a directory only the
user can enter, and bounds everything it reads from the connection.

### Application windows

`ui.windows` declares windows of the application rather than of a workspace, for
what every project shares: a manager, an inspector, a monitor.

```json
"ui": {
  "windows": [{ "id": "…", "title": "…",
    "processView": { "function": "manager.open", "protocol": 1 },
    "size": { "width": 960, "height": 640 }, "minimumSize": { "width": 640, "height": 420 } }],
  "commands": [{ "id": "…", "title": "…", "windowID": "…", "placements": ["menu"] }]
}
```

- `id` and `title` follow the rules of tool windows; an ID is unique among all
  windows and commands of the plugin. Declare `onView:<window-id>` for each.
- The body is a [`processView`](#process-views), which is required.
- `size` is the size of the body when the window first opens, `minimumSize` the
  smallest the user can give it, both `{width, height}` in points, 200 to 4096
  a side. Both are optional, and `minimumSize` is not larger than `size`. The
  host keeps the size and place the user gave the window and fits it to the
  screen.
- The host creates the window and shows at most one of each: opening an open one
  raises it. It opens from a command with `windowID` or by
  [`window/showView`](#showing-a-window), never by itself.
- It has no workspace. Its `open` call carries no context, and the backend
  names one explicitly for a host method that needs it, as
  [`workspace.listContexts`](#workspace-contexts-and-capability-discovery) lists
  them.
- The window closes with the plugin that owns it. It does not keep Lithe running
  after the last workspace window closes, unless the platform keeps applications
  running anyway.

### Web content

A plugin does not have to bring a UI: build systems get a host-drawn window
(see [Presentation](#presentation)), and text windows need no code. A plugin
that wants its own UI can show its own page in a tool window instead of
`text`:

```json
"requires": { "ui": 0 },
"permissions": ["ui.contribute", "ui.web"],
"ui": { "toolWindows": [{ "id": "…", "title": "…", "placement": "right", "web": { "entry": "ui/index.html" } }] }
```

- `web` needs `requires.ui: 0` and the `ui.web` permission, which the install
  review lists like every permission.
- `entry` is a package-relative `.html` path. `fixtures/ui/web-panel.plugin.json`
  is the example; the web cases of `fixtures/manifest/invalid-manifests.json` are the
  rejections.

The window shell stays the host's: dock, title, activity-bar entry, order,
visibility, layout, and lifecycle are declared or managed exactly as for a
text window. The page fills the body only and cannot open, place, size, or
title a window.

Hosts load a page under these rules:

- Only files of the installed package are served, read-only, from an origin
  private to the plugin. The host's content security policy refuses network
  connections, remote resources, frames, inline scripts, and `eval`.
  Navigation away from the package, popups, and downloads are blocked.
- Web storage is not persistent. A page keeps its state through the bridge.
- The package path `.lithe-host/` is reserved: the host answers
  `.lithe-host/bridge.js` with its own bridge script and serves no package
  file under it.
- The host creates the page when the window is first shown. It may destroy
  the page whenever the window is hidden, and does destroy it when the plugin
  is disabled, updated, or uninstalled. A page restores itself from its
  state.
- The root element carries `data-theme` (`light` or `dark`) and the host's
  `--lithe-*` CSS colour and font variables, updated with the theme.

Before the page's scripts run, the host defines `window.lithe`:
`lithe.version`, the bridge version (`0`), `lithe.context` (`pluginID`, `windowID`, `platform`, `locale`,
`theme`), `lithe.request(method, params)`, which returns a promise of the
result or rejects with `{ code, message }`, and `lithe.on(event, listener)`,
which returns an unsubscribe function. A page reaches only its own plugin's
build systems and the open workspace. Requests that run anything ask for the
same consent as the host's own controls, including
[workspace trust](#workspace-trust), and
their output appears in the host's Build output window.

| Method | Parameters | Result |
| --- | --- | --- |
| `build.instances` | none | `{ instances: [{ id, buildSystemID, root, state, model?, options, error? }] }`: this plugin's detected instances, `model` as `build.decodeModel` returns it, `options` the stored values |
| `build.refresh` | `{ instance }` | `{}`; reloads the model |
| `build.runTask` | `{ instance, task, project?, target?, modelTask?, userArguments? }`, the selection of `build.taskPlan` | `{ run }` |
| `build.runTests` | `{ instance, project?, target?, suite?, case? }`, the selection of `build.testPlan` | `{ run }` |
| `build.cancel` | `{ run }` | `{}` |
| `build.dependencies` | `{ instance, project? }` | the tree `build.decodeDependencies` returns |
| `build.setOptions` | `{ instance, values }` | `{ options }`, checked by `build.resolveOptions` and stored like values set in the host's option list |
| `workspace.openFile` | `{ path, line?, column? }`, a path inside the workspace | `{}` |
| `ui.getState`, `ui.setState` | none, `{ state }` | `{ state }`, `{}`; JSON of at most 64 KiB per window and workspace |
| `functions.list` | `{ instance? }` | `{ functions }`: sorted IDs of the functions the instance's provider, or without `instance` the plugin's [backend](#plugin-backend), currently offers; starts that process |
| `functions.invoke` | `{ instance?, function, params?, call? }`, without `instance` a call to the plugin's backend; `params` an object, `call` a page-chosen ID of at most 128 characters that the page never used before | `{ value }`, the function's result |
| `functions.cancel` | `{ call }` | `{}`; a call still awaiting consent never starts, a call waiting for its provider to start ends at once while the start goes on, and a call that already ended is ignored |
| `dialog.openFile` | `{ title?, extensions? }` | `{ path }`: the absolute path of the file the user chose, or `null` when the dialog was cancelled |
| `dialog.saveFile` | `{ title?, suggestedName?, extensions? }` | `{ path }` as for `dialog.openFile`; the host has asked before replacing an existing file, and nothing is written |

| Event | Payload |
| --- | --- |
| `build.instancesChanged` | `{ instances }`, as `build.instances` returns them |
| `build.runChanged` | `{ run, instance, state, exitCode? }`, `state` one of `running`, `succeeded`, `failed`, `cancelled` |
| `functions.progress` | `{ call, instance?, function, message?, percentage? }`, only for a call made with `call`; `instance` absent for a backend call |
| `ui.themeChanged` | `{ theme }` with `light` or `dark`, also sent on a palette change within the same mode. CSS variables are updated first and removed contributions are cleared. |

The file dialogs are the host's: they name the plugin that asks, a page
has at most one open at a time, and the page learns only the path the user
chose. `extensions` are up to 16 file name extensions without the dot;
`suggestedName` is a file name, not a path. A page passes the path to its
backend, which reads or writes the file; the page itself still reaches no
file.

Bridge errors are `plugin.web.unknownMethod`, `plugin.web.invalidRequest`,
and `plugin.web.forbidden`. Build requests also report the `build.*` codes.
Function requests report Core's codes unchanged (`plugin.function.*`,
`requestCancelled`, `requestTimeout`); a failure the plugin reported also
carries its own `pluginErrorCode`, which the host never interprets. A call
Core could not deliver, such as a write to a backend that exited, keeps
Core's transport code (`processFailed`) and carries the OS diagnostic only in
its message. A backend that stops reading its input is ended when a write to
it stays blocked past the call's timeout, or briefly after the call was
cancelled or the provider stopped. A page
has at most 16 function calls accepted at once, counting calls still awaiting
consent, and closing it cancels them. Reusing a `call` ID is
`plugin.web.invalidRequest`, also after that call ended.
`functions.list` and `functions.invoke` with an `instance` ask for the same
consent as the host's provider requests: once given for a plugin and
workspace, it holds until the project is closed. Calls to the plugin's
backend ask for none; the install review covered it.
### Existing community store

The community index is [Lithe Store](https://github.com/Lithe-IDEA/Lithe-store).
To add a host-rendered view to a community package:

1. Add `ui` to `requires`, `ui.contribute` to the permissions, and the new
   `onView` / `onCommand` events to the activation events.
2. Add `ui.toolWindows` and `ui.commands`; prefix every ID with the plugin ID,
   for example `io.github.lithe-idea.lua-support.tools`.
3. Keep `vendor.signatureRequirement: "none"` for community packages. The
   existing package checksum, user install review and content digest still
   apply; UI does not bypass them.
4. List the platforms whose hosts declare every capability the package
   requires; the index schema, release archive format and SHA-256 rules do not
   change.

`fixtures/manifest/hello-lithe.plugin.json` is a contract fixture in the reserved test
namespace, not a ready-to-publish community package. Change its ID and all
references to your own namespace before using it in Lithe Store.

### Project tree roots

Use `placement: "project"` on a `ui.toolWindows` entry with a `view` to place its
title and icon below the workspace root in Project. The root moves with Project.
A declared view opens when the user expands the root. Use the normal view events
and return exactly one top-level `tree`. The view shares the existing tree item,
depth and size limits. Give each item a stable ID. Set `hasChildren` for lazy
branches and handle `expand` to load the visible range. Closing a root can end its
view session. A new instance must work with no previous state.

A Project root can set `languageID` to one of its own declared language servers.
In a trusted workspace the host starts that server on expansion, even without
an editor tab, and waits for startup before sending `open`. The view call retains
its usual deadline. If the server still has to import a model, return a progress
row and request `views/refresh` when the model is ready.

A leaf can declare `contentURI` to open a read-only source on activation. Use a
nonempty target with the plugin's own registered [content provider](#content-providers)
scheme. The URI is at most 2048 bytes and contains no whitespace, control characters
or backslashes. Core rejects reserved schemes. Hosts must bind activation to this
plugin's provider in the current workspace, never pass the URI to the OS or treat
it as a path. Use an opaque identifier and resolve it only against known library
entries from that workspace. A tree item cannot be a workspace file operation target.

```json
{"type":"tree","id":"libraries","items":[
  {"id":"runtime","icon":"library","label":"Runtime","hasChildren":true},
  {"id":"sample","icon":"class","label":"Example","contentURI":"example-source://id/Example.java"}
]}
```

### UI icons

Tool windows and commands accept an optional `icon`. Prefer a stable
host icon ID; it resolves through Lithe's existing icon library, not SF Symbols:

```json
"icon": { "host": "database" }
```

Supported host IDs: `tool-window`, `plugin`, `database`, `services`, `terminal`,
`search`, `refresh`, `reset`, `run`, `debug`, `settings`, `add`, `remove`, `git`, `problems`,
`library`, `archive`, `folder`, `package`, `class` and `source`.
These IDs are public; bundled SVG paths remain implementation details.

Custom SVG and PNG icons are relative to the plugin package root. **Prefer SVG**:
vector SVG icons are smaller, stay crisp at every display scale, and support
`template` theme tinting. Use PNG only with `mode: "original"` when vector SVG
cannot faithfully represent the artwork (for example, soft multi-color blurs or
complex raster effects):

```json
"icon": {
  "path": "icons/database.svg",
  "darkPath": "icons/database-dark.svg",
  "mode": "template"
}
```

`mode` defaults to `template`: the host tints the image using the containing
control's theme and selected/hover state. `original` preserves brand colors;
control backgrounds and disabled opacity still follow the host. `darkPath` is
optional; without it the same resource is used in both themes. Brand authors
must make that resource legible in both themes or provide a dark variant.
`host` cannot be combined with resource paths or original-color mode.

The host owns icon size: 20pt tool-window rail and 16pt actions/menus/palette.
Panel titles are text-only: no title icon, outline or bottom divider. A declared
window icon remains available in the activity rail and management menus.
Aspect ratio is preserved inside each icon slot. Plugin-specified
size, color, stroke, arbitrary style, remote URLs and SF Symbol names are rejected.
Stroke geometry belongs to the asset; authors should follow the host icon
weight, rather than expecting the host to rewrite paths or PNG pixels.

Window and toolbar management submenus reuse the same declared icons at the
host menu size. Template icons in the command palette use the host selected-text token on the
selected row; brand icons retain their theme variant when keyboard selection moves.

Files must be regular files inside the verified package, without symbolic links
in their path. Each resource is limited to 256 KiB and 1024×1024; unique icon
bytes per package are limited to 8 MiB, with at most 4,194,304 total image pixels. PNG is decoded as a single image. SVG
accepts static shapes, groups, gradients, clip paths and the standard SVG version attribute; scripts, event handlers,
external references, embedded images, style elements/attributes, entities and
DOCTYPEs are refused. Use explicit presentation attributes for SVG colors.
Unknown fields and unsupported formats are rejected at installation and launch.

Window entries without an icon use the shared generic tool-window icon. Commands
without an icon remain text actions (palette retains its existing action marker).
Missing/unreadable declared resources reject the package instead of silently
using a different image. Assets are read-only and held in process memory; no
runtime disk cache or app-bundle write is created. Installed icon bytes follow
the existing package signature/digest, update and rollback lifecycle.

Lithe 桌面端布局菜单允许把已注册工具窗口移到左侧、右侧或底部，并保存入口
顺序与显隐；`ui.toolWindows[].placement` 只声明首次使用的 `bottom`/`right`
位置。项目、提交和搜索采用相同的工具窗口注册路径，
原生业务内容保持宿主所有；左侧恢复插件窗口仍按 `onView` 激活所属模块。

Lithe 桌面端动作的可见、可用、勾选和激活中状态由宿主计算，不接受清单中的可执行
条件脚本。窗口尚在激活时，其打开命令在工具栏、菜单和命令面板禁用；窗口入口
仍可取消显示。多个窗口同时请求同一插件模块时只构造一次；禁用或关闭会取消
并清理在途激活，旧的菜单或命令引用不能重新调用已禁用的贡献。

### Plugin views

A plugin view is content a plugin draws through one backend function: the
body of a tool window, or a [settings region](#settings-regions) on a settings
page. The plugin returns a view, an array of nodes, and the host draws it.
Host-control nodes (rows, sections, labels, inputs, buttons, tables, trees)
carry meaning only; every host draws them with its own native controls and
theme. A `canvas` node carries a bounded vector scene that the host keeps and
draws natively each frame, so a plugin can design a distinctive page, such as
a dependency graph or a build board, without a web view and without a
round trip per frame. Fixtures: [`view-panel.plugin.json`](fixtures/ui/view-panel.plugin.json)
declares both surfaces, and [`view-results.json`](fixtures/ui/view-results.json)
holds golden `plugins.ui.applyResult` cases.

```json
"settingRegions": [
  { "id": "overview", "keywords": ["module graph", "dependencies"],
    "view": { "function": "settings.overview" } }
],
"ui": { "toolWindows": [
  { "id": "dev.lithe.fixture.view-panel.explorer", "title": "Module Explorer",
    "placement": "right", "view": { "function": "explorer.draw" } }
] }
```

`view: {function}` names a private [plugin function](#plugin-functions) of the
plugin's own [backend](#plugin-backend) (letters and digits in dot-separated
segments, at most 128 characters). A manifest with a view needs `backend`,
`requires.ui: 0`, the `ui.contribute` permission, and, for a settings region,
`requires.settings: 0`. A tool window still declares `onView:<id>`; a settings
region starts the backend when its page opens. Results are described by
[`plugin-ui.schema.json`](plugin-ui.schema.json); the rules JSON Schema cannot
express are listed below and enforced by Core.

#### Events

The host calls the view function through `lithe/function/invoke` once per
event, with these params. A view shown for a workspace, such as a tool window
or a settings page opened from a project window, is called with that window's
[workspace context](#workspace-contexts-and-capability-discovery) as
`params.context` of the invoke, so the backend can use it for host methods that
take one, such as [`run/start`](#run-and-debug-sessions) in answer to a
`click`; a view shown without a workspace is called without one.

| Field | Meaning |
| --- | --- |
| `event` | The view event name, including `agentReply`, `agentRelayStart`, `agentRelayReply` and `agentRelayStop` when supported (below) |
| `instance` | Host-chosen string naming this showing of the view. A new `open` gets a new instance; the same tool window open in two workspaces has two. |
| `agentRelays` | Optional boolean. Only true for tool windows on a host supporting [bounded agent relays](#bounded-agent-relays). Absent or false disables these proposals and events. |
| `agentWorkspaceRelays` | Optional boolean. Applies only with `agentRelays: true`. Core reports the same manifest eligibility as for `agentRelays`. The host must separately opt in to workspace scope without a document binding, check the current workspace and trust, and obtain a single-use grant for that scope. |
| `agentPicker` | Optional boolean. Requires `agentDrafts`. Enables the [native agent picker](#native-agent-picker) and preview controls in the tool window. |
| `agentDrafts` | Optional boolean. Only true for tool-window hosts supporting [user-directed drafts](#user-directed-agent-drafts). Missing or false means do not offer draft buttons. |
| `surface` | `{toolWindowID}` or `{settingRegionID}`: the declaration being drawn |
| `language` | Interface language tag, such as `en` or `zh-Hans`. View text is plugin content; the backend returns it in this language. |
| `settings` | `{effective, draft}`: the plugin's setting values by ID. `effective` is what is saved and in force; `draft` holds the values changed in the open settings window but not yet applied, and is `{}` in a tool window. |
| `node` | `click`, `change`, `select`, `activate`: the ID of the node the user acted on |
| `canvas` | `click` inside a canvas and `viewport`: the canvas ID; `node` is then the canvas group's ID |
| `value` | `change`: the control's new value: a string, or a boolean for `toggle`. For a control bound to a setting it is the new draft value, typed as the setting stores it, so a number for an `integer` setting. |
| `setting` | `change` of a control bound to a setting: the setting ID |
| `item` | `select`, `activate`: the tree item ID; `node` is the tree's ID |
| `viewport` | `viewport`: `{x, y, width, height}`, the visible part of the canvas in view-box coordinates |
| `width` | Every event, from a host that reports it: the width in points the host lays the view's nodes out in, which is also the width of a canvas at the top level, a whole number of at least 1. A host that reports it sends `open` only once it knows the width. |

| Event | Sent when | Result |
| --- | --- | --- |
| `open` | The view becomes visible | A whole view |
| `close` | The view is hidden, its page or window closes, or the plugin is disabled, updated, or removed | No display update. Optional [release hint](#idle-view-backends). |
| `click` | A `button` without `action`, `agentDraft` or `agentRelay` is pressed, or a canvas group with `on: ["click"]` is clicked, or focused and activated with Enter or Space | Any |
| `agentRelayStart` | User authorized an exchange. `node` names the first proposal. No value. | Tool window |
| `agentRelayReply` | One successfully completed final assistant text in `value`. `node` names the submitted proposal. | Tool window |
| `agentRelayStop` | Revoke the run ID in `node`, even if an answer was in flight. No value. | Tool window |
| `agentReply` | The user shared one final answer back with the originating tool window. Requires `agentDrafts: true`, `node` (original draft button ID) and `value` (nonempty text). | Tool window |
| `change` | A `textField` commits on Enter, focus loss, or submit; a `select`, `segmented`, or `toggle` changes | Any |
| `select`, `activate` | A tree item is selected; double-clicked or activated with Return | Any |
| `viewport` | 400 ms after a pan or zoom stops, only for a canvas whose `on` lists `viewport` | Any |
| `resize` | 400 ms after the view's `width` stops changing, only while the drawn view has a canvas whose `on` lists `resize` | Any |
| `settings` | `effective` or `draft` changes: the user edits a declared row or a bound control, applies, cancels, or a value changes elsewhere | Any |

Hovering, pressing, keyboard focus and focus rings, tooltips, tree expansion,
scrolling, panning, zooming, and typing never reach the plugin. A text field
does not call the backend per keystroke. The host sends one event at a time
per instance, in order, and may merge waiting `viewport`, `resize`, or
`settings` events into the latest one. A view changes only in answer to an event; this version
has no way for a plugin to push a view on its own.

#### Results and patches

For events other than `close`, the function returns `{view}` (a whole view), `{patches}` (edits to the drawn
view), or `{}` (nothing changed). The first result of an instance returns a
view. Before drawing anything, the host passes the result to Core's
`plugins.ui.applyResult` with the manifest, the surface, and the view it drew
last ([Rust Core API](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/rust/contracts/rust-core-api.md#plugin-views)).
Core checks the result, applies the patches to a copy, and returns the
complete next view, or refuses the whole result with `plugin.ui.invalidView`
and the JSON path of the first offending value. Hosts only render; they keep
no validator or patch engine of their own.

At most 512 patches apply in order. Each is addressed by node `id` within the
host controls, within one canvas scene (`canvas`), or within one tree's items
(`tree`), never both:

| `op` | Fields | Effect |
| --- | --- | --- |
| `set` | `id`, `fields` | Merges `fields` into the node; a `null` field removes it. `type` and `id` cannot change. |
| `replace` | `id`, `node` | Swaps the node, with its subtree, for `node` |
| `remove` | `id` | Deletes the node and its subtree |
| `insert` | `node`, optional `parent` and `index` | Adds `node` to the children of `parent`, or to the top level, at `index` or at the end |

A patch whose target is missing refuses the whole result, and the patched
view must pass every rule a whole view does.

#### Host controls

| `type` | Fields | Notes |
| --- | --- | --- |
| `row` | `children` | Children side by side |
| `section` | `title`, `info`, `children`, `style` | A titled group. Optional `card` and `footer` on [supporting hosts](#native-agent-picker). |
| `agentPair` | `id`, `label`, `peerLabel`, `enabled` | [Native agent picker](#native-agent-picker) in a tool window |
| `agentTarget` | `id`, `text`, `value`, `enabled` | Select a member of that pair or the optional shared channel |
| `label` | `text`, `tone`, `style` (`title`, `strong`, `body`, `caption`, `mono`), `width` | `width` reserves that many characters (1–120) |
| `textField` | `id`, `label`, `info`, `value` or `setting`, `placeholder`, `width` (`fill` or 1–120 characters), `mono`, `enabled` | Binds a `text`, `file`, `directory`, or `integer` setting |
| `select` | `id`, `label`, `info`, `value` and 1–128 `options` `{value, label}`, or `setting`, `enabled` | Binds an `enum` setting, which supplies the options; `value` is one of the options |
| `segmented` | As `select`, with 2–8 options | Binds an `enum` setting with 2–8 options |
| `toggle` | `id`, `label`, `info`, `value` or `setting`, `enabled` | Binds a `boolean` setting |
| `button` | `id`, `text`, `tone` (`primary`), `enabled`, `icon`, `action`, `width`, [`agentPreview`](#native-agent-picker), [`agentDraft`](#user-directed-agent-drafts), [`agentRelay`](#bounded-agent-relays) | Sends `click` unless a host action handles it; with `action`, runs that [setting action](#placement-scope-effect-and-page-buttons) through the host's confirmation flow instead |
| `keyValue` | 1–64 `items` `{label, value, tone}` | Label and value pairs |
| `table` | 1–16 `columns` `{title, align}`, up to 256 `rows` | Read-only; each row has one single-line cell per column |
| `banner` | `text`, `tone` | A message across the view |
| `setting` | `setting` | The host's own row for a declared setting, exactly as the page draws it |
| `tool` | `tool`, `choose` | The host's row for a tool the plugin defines (`toolDefinitions`) or requires (`requiresTools`), as the toolchain pages draw it; with `choose`, also its [picker](#tool-rows-and-pickers) |
| `tree` | `id`, `label`, `items` `{id, label, icon, detail, expanded, children}` | An outline; sends `select` and `activate` |
| `canvas` | Below | A vector scene |

`tone` is `secondary`, `muted`, `accent`, `success`, `warning`, or `error`;
`icon` names a [host icon](#ui-icons). Host controls take no colors, fonts,
sizes, or coordinates, so the host keeps light and dark themes, scaling,
accessibility, and input methods consistent. Labels, titles, options, and
placeholders are single-line text of at most 120 characters, tree labels and
details at most 240, body text and values at most 1024, and `info` at most
480. `info` draws the host's ⓘ beside a label or heading.

Some nodes belong to one surface. `setting`, `tool`, controls with `setting`,
and buttons with `action` appear only in settings regions. A `tree` appears
only in tool windows, including [Project roots](#project-tree-roots). A control shows either its own `value` or a declared
`setting`, never both. A bound control edits the settings window's draft,
which the host's Apply commits and Cancel discards, exactly as for the
declared rows; a region never stores values of its own. Writing a tool's own
configuration, such as a build file, stays a setting action of the plugin and
follows [source-backed settings](#source-backed-settings-editors).

#### Idle view backends

The host reads a [close acknowledgment](plugin-ui.schema.json#/$defs/closeResult)
directly. It never submits this response to `plugins.ui.applyResult`, whose
input is a drawing result. Sending a release hint as a drawing result fails
with `plugin.ui.invalidView` at `result.releaseBackend`.

On `close` only, a native tool-window function may return exactly
`{"releaseBackend":true}` after cleanup if no background work needs to
outlive its last visible view. The host may then shut down the same backend
using the ordinary bounded lifecycle. A close never starts a process and
never renders controls. The backend cannot select another process to stop.
No new permission or host method is involved.

The signal is advisory. Older hosts ignore close answers. Hosts must retain
the ordinary lifetime unless Core reports `releaseOnClose: true` for the
surface, the caller owns the current process, no other view of this plugin
is registered, and no request or replacement start is pending. Core allows
only backends activated exclusively by `onView:`. Every tool window must use
a native `view` body. A text or process view alongside a native view prevents
release. The plugin must have no UI commands, exported plugin functions or
required capabilities outside `backend` and `ui`. A mixed provider must use
its normal lifecycle. Other
close answers, including malformed data, do not authorize release. A new
view may receive a fresh process. Persist confirmed work before returning.

#### Native agent picker

A trusted local tool window with `agentPicker: true` and `agentDrafts: true`
can place one `agentPair` at the top level, before any `agentTarget` or
recipient-bound draft. Use a unique node ID for each control. An example
using only synthetic labels follows.

```json
{"view":[
  {"type":"agentPair","id":"roles","label":"Author","peerLabel":"Reader"},
  {"type":"button","id":"plan","text":"Prepare exchange","agentPreview":"relay","width":"fill"},
  {"type":"agentTarget","id":"audience","text":"Shared","value":"room"},
  {"type":"section","style":"footer","children":[
    {"type":"textField","id":"message","label":"Message","width":"fill"},
    {"type":"button","id":"preview","text":"Preview","agentPreview":"draft"}
  ]}
]}
```

Omit the exchange action unless `agentRelays` is also true. Core rejects
both `agentPreview: "relay"` and `agentRelay` without `documents.read`,
including when a patch adds the field. No declaration
can start a session, send text, choose an executable, read an account or
grant tool permission. Provider names and available choices stay in the
native UI. This is an optional extension of API-13, `ui` 0.

- The host initializes the pair from available native conversation providers.
  The user can choose the same provider twice. Each seat then has a separate
  identity. With no eligible provider, the shared channel remains usable.
  Swapping or changing the pair sends one `change` on its ID with the
  string `<first-key>.<second-key>`. No event is generated on first paint.
  Use the two keys to remap a private channel after an explicit swap. If
  its key left the pair, leave that channel without reassigning its data.
- A target shows both choices. Supplying `text` adds the shared option
  with value `room` and marks individual options as private. Otherwise
  there are just two unselected recipients until one is chosen. A user
  selection sends `change` with the target ID and a string value of
  `room`, `first.<key>` or `second.<key>`. Echo it as `value`.
  Both nodes allow `enabled: false`. Labels use the usual 120-character
  limit. Each opaque key is 24 lowercase hexadecimal characters. Keys
  correlate selections within this plugin, window and local project.
  They are neither account identifiers nor proof of authorization.
- A draft may set `recipient` to the full individual choice string.
  Keep the thread, private storage and acknowledgment cursor separate
  by recipient key, independent of the role's position. Keep legacy
  role-only records separate. The host checks the current selection
  before opening the sheet and again on confirmation. A mismatch stops
  the handoff. A relay uses both selected participants in order. With a
  pair, the native sheet shows their exact identities. To edit a choice,
  return to the picker. Without the control, the native sheet offers the
  existing destination selectors.
- An ordinary button may include `agentPreview: "draft"` or `"relay"`.
  Its user click sends a normal `click`. The direct, changed response may
  offer **one** enabled matching draft button or first relay step. The
  host can immediately show its native confirmation. Keep the proposal
  button available for explicit review on dismissal. A missing or ambiguous
  proposal, an unchanged result, a retry, a refresh or revoked trust cannot
  open the sheet this way. Do not combine this hint with an `action`,
  `agentDraft` or `agentRelay` on the same button. Preview never sends
  a prompt and does not acknowledge a message.
- Hosts advertising this flag support `width: "fill"` on tool-window
  buttons and `style: "card"` or `"footer"` on a section. A footer must
  be the last top-level node in a window without a top-level tree. Keep
  it short. Earlier content scrolls separately when space allows.
  Omit these extensions on older hosts. Violating the structural rules
  rejects the complete result as `plugin.ui.invalidView`.

#### User-directed agent drafts

Within `ui` 0 a tool-window button may include
`"agentDraft": {"thread": "review.1", "text": "Check this change."}`.
This is a UI action, not a backend request to start an agent. It uses the
view's existing `backend.launch` and `ui.contribute` permissions. It grants
no read access to agents, files, credentials or conversation history.

- Use a fresh button ID per request and a distinct `thread` per conversation
  audience. Both use the node ID syntax. A thread is private to this showing
  of this plugin's tool window in this project. It is not a session handle.
  `text` is nonblank, at most 32,768 Unicode scalar values, with LF and tab
  the only controls. With the [native picker](#native-agent-picker) a draft
  also accepts an optional `recipient`. No other draft fields, settings surfaces or simultaneous
  `action` are allowed. As for other view fields, Core rejects the whole
  result with `plugin.ui.invalidView` and the offending field before display.
- Check `agentDrafts` on each view event. A change in workspace trust can
  refresh the same instance with different flags. Drop pending drafts on
  revocation. Old hosts omit the flag and may reject
  unknown fields. Omit the button or explain the limitation in that case.
  Without `agentDraft` a button keeps its prior behavior.
- Only an explicit user click offers a draft in a trusted local workspace.
  It does not emit `click`. The host lets the user choose the agent or
  return to the same thread's live conversation. It must preserve existing
  user input. The user can edit, send or abandon the draft. All native
  session prompts, permissions and stop controls keep their existing rules.
- Sharing one completed assistant reply is a separate user confirmation
  naming the recipient. The first nonblank line of the proposed draft can
  identify the original destination in this confirmation. It sends
  `agentReply` with the original `node` and
  `value` to that view instance only. No prompts, tools, attachments or
  session identifiers accompany the reply. Cancellation, project closure,
  plugin replacement and view closure do not deliver a reply. The user may
  never share an answer. Do not assume delivery from the click or retry
  an agent send after a timeout.
- Apply normal view call limits and SDK diagnostics. Malformed events use
  `sdk.view.invalidEvent`. Correlate by request ID, reject stale revisions
  and consume a given reply at most once even on a view retry. Do not log
  prompt or reply content.

#### Bounded agent relays

A tool-window button may propose exactly one step in a pair of new native
conversations. This extension of `ui` 0 requires `ui.contribute`,
`backend.launch` and `documents.read`. A host must advertise
`agentRelays: true` on the event. Old hosts and settings surfaces omit it.
Do not use `agentDrafts` as a substitute. Without support, keep user-directed
drafts or local-only actions available.

```json
{"type":"button","id":"check.1","text":"Start",
 "agentRelay":{"run":"check","step":1,"documentID":"d4","version":3,"text":"Check the selected change."}}
```

For a run without an open document, require `agentWorkspaceRelays: true` as
well. Set `scope` to `"workspace"` and omit both `documentID` and `version`.
This option keeps the same manifest permissions and trust checks. Never
silently substitute a saved document if the host omits the flag.

```json
{"type":"button","id":"plan.1","text":"Start",
 "agentRelay":{"run":"plan","step":1,"scope":"workspace","text":"Propose an implementation and tests."}}
```

The host shows the project scope and the first input before asking for
consent. No document is implicitly attached, checked, versioned or saved.
Agents retain their existing workspace permissions. Keep the scope fixed
for every step. A new scope requires a fresh run and user confirmation.

- At most one relay button in the entire result. It cannot contain
  `agentDraft` or `action`. A document proposal requires all five fields and no `scope`. `run` is a fresh
  node-style ID per proposal series. Use a fresh button ID for each step.
  `documentID` is an open document ID in node ID syntax. `version` is
  its nonnegative snapshot revision, at most 9007199254740991. `text`
  follows the draft text limits. `step` is an integer from 1 to 6.
  Core rejects malformed results with `plugin.ui.invalidView` and field.
- Clicking the enabled first button opens a native confirmation, with the
  plugin ID, saved project file or workspace, first input, two agent choices,
  automatic sharing, costs and limits. Each participant gets a new session,
  even if both use the same provider. The grant is local, trusted, limited
  to that showing, plugin, project, scope and selected pair. It is never restored.
  Tool approvals and CLI permissions are unchanged. The file binds the
  exchange and does not confine the CLI's filesystem permissions.
- On `agentRelayStart`, recheck the task and answer with the identical
  first proposal and button ID, now disabled. Returning no proposal ends
  the exchange. One `agentRelayReply` delivers one final, successful answer
  for that exact step. Return a disabled button with the next consecutive
  step for the same run and scope, or omit
  it to finish. Odd steps go to the first participant and even steps to
  the second. For a document proposal, include the same document and its
  current saved revision. Recheck the saved document before each delivery. A change
  during the second participant's turn invalidates the result.
- An ordinary render, refresh, retry, duplicate event, manual draft, or
  unsolicited proposal never grants a send. A backend cannot address an
  arbitrary session or choose a command, grant, agent or tool permission.
  Never initiate work from a persisted run. Correlate and consume each
  completed step at most once. Suppress transfer on failed, cancelled,
  incomplete, ambiguous, or oversized answers.
- Stop on revocation, expiry (at most 15 minutes or six sends), view or
  project closure, replacement, or stale identity. The host ends dedicated
  sessions, discards late answers and, when still connected, sends
  `agentRelayStop` for revocation. This final event retains the run's
  `agentRelays: true` flag only to deliver cancellation. It carries no text
  and cannot grant another send. A refresh can disable the capability in
  the same instance. Also release leases on close. A stop
  does not undo file writes. Review feedback never constitutes user
  acceptance. No automatic commit, merge or push is authorized.
- Invalid relay events are rejected as `sdk.view.invalidEvent`. Reuse
  the normal view-call diagnostics and log no prompts, replies, file
  contents, credentials or session identifiers.

#### Tool rows and pickers

A `tool` row shows what the host resolves the tool to in the settings page's
scope (the global settings, or the project of a project window): the version,
the home, and the reason when nothing resolves. Pressing it opens the tool on
the host's toolchain page.

With `choose: true`, the row is also the tool's picker, like an interpreter menu: pressing it opens the host's choices for the
tool in that scope, the same choices the toolchain page lists. They are the
automatic choice, every installation the host found or the user added, with
its version and source, and adding an installation directory, plus a way to
the toolchain page. Choosing one edits the settings window's draft for the
tool, which Apply commits and Cancel discards, as on the toolchain page; the
row shows the pending choice until then. A region never stores the choice
itself; once applied, the plugin's launches and runs receive the chosen
installation as they receive any resolved tool (see
[Tool references](#tool-references)). `choose` is a boolean; any other value
refuses the whole result with `plugin.ui.invalidView` at `choose`. A host whose
Core predates `choose` refuses a result that writes it the same way, so a plugin
writes it once a desktop release that includes it is out.

#### Canvas

```json
{ "type": "canvas", "id": "graph", "label": "Module graph", "height": 360,
  "viewBox": [0, 0, 1200, 640], "pan": true, "zoom": [0.4, 3], "on": ["viewport"],
  "nodes": [
    { "type": "path", "id": "edge", "d": "M190 20C234 20 216 80 260 80", "stroke": "$line", "width": 1.5 },
    { "type": "group", "id": "guava", "x": 260, "y": 60, "w": 190, "h": 40,
      "on": ["click"], "label": "guava 31.1, not used", "tooltip": "Replaced by 33.0",
      "states": { "hover": { "fill": "$hover" }, "pressed": { "scale": 0.97 } },
      "children": [
        { "type": "rect", "x": 0, "y": 0, "w": 190, "h": 40, "radius": 8,
          "fill": { "light": "#fdf0ef", "dark": "#3a2726" }, "stroke": "$error", "dash": [4, 3] },
        { "type": "text", "x": 12, "y": 26, "style": "strong", "maxWidth": 168,
          "runs": [{ "text": "guava" }, { "text": "  31.1", "color": "$error" }] }
      ] }
  ] }
```

A canvas draws its `nodes` in order, in `viewBox` coordinates
(`[x, y, width, height]`), in an area as wide as the view and `height` points
tall (1–2000). `label` is the scene's accessible name. `pan` lets the user
drag the empty area, and `zoom` is the `[minimum, maximum]` range around 1
(0.05–20); the host draws the zoom buttons. The scroll wheel scrolls the page;
⌘ or Ctrl with the wheel zooms, and so does a pinch on a host that reports one.
`on` lists the events the canvas sends: `viewport` and `resize` (see
[Events](#events)).

At zoom 1 the host scales the `viewBox` in one of two ways:

- **Without `pan`**, the whole `viewBox` shows: it is scaled to the width of
  the view, but no taller than `height`, and starts at the area's top-left
  corner. A scene whose `viewBox` is as wide as the view and `height` tall
  draws at one point a unit. In a wider view it keeps that size, whole, with
  the area's trailing part left empty; in a narrower one it shrinks to the
  width and leaves the area's bottom empty.
- **With `pan`**, the `viewBox`'s width fills the view and its top edge is at
  the area's top; the user pans to the parts below the area. Zoomed out until
  the `viewBox` is narrower than the area, it is centered across it.

A scene that follows the window lays itself out for the event's `width`: it
gives its `viewBox` that width, picks `height` for what it draws there, and
lists `resize` in `on`, so the host sends `resize` with the new `width` once
the window stops being resized and the plugin returns the scene laid out
again. Until the answer arrives the host scales the scene it has, as above. A
host that does not report `width` sends no `resize` and may refuse a canvas
that lists it, so a plugin lists `resize` only in answer to an event that
carried `width`, and otherwise lays the scene out for a width of its own
choosing.

| `type` | Fields |
| --- | --- |
| `rect` | `x`, `y`, `w`, `h`, `radius`, `fill`, `stroke`, `width`, `dash`, `shadow`, `opacity` |
| `path` | `d` (SVG path data, at most 8192 bytes), `bounds` `[x, y, width, height]`, `fill`, `stroke`, `width`, `dash`, `cap`, `rule` (`nonzero`, `evenodd`), `opacity` |
| `text` | `x`, `y`, `text` or up to 64 `runs` `{text, color}`, `style` (`title`, `strong`, `body`, `caption`, `display`, `mono`, `monoSmall`), `align`, `color`, `maxWidth`, `opacity` |
| `image` | `x`, `y`, `w`, `h`, `src`: a PNG path inside the plugin package, `opacity` |
| `group` | `x`, `y`, `scale`, `w`, `h`, `radius`, `clip`, `children`, `on` (`click`), `label`, `tooltip`, `states` (`hover`, `pressed`, `selected`), `selected`, `opacity`, `shadow`, `hidden` |

- Text is one line with its baseline at `y`. `align` puts the line's start
  (the default), middle, or end at `x`. Text uses the host's interface and
  monospace fonts at the named style; a plugin cannot choose a font. Text
  longer than `maxWidth` ends with an ellipsis.
- A color is `#RRGGBB`, `#RRGGBBAA`, a theme token (`$text`, `$textSecondary`,
  `$textMuted`, `$accent`, `$success`, `$warning`, `$error`, `$surface`,
  `$background`, `$sidebar`, `$line`, `$hover`, `$selection`, `$badge`), a
  `{light, dark}` pair, or `{linear: [[offset, color], …], angle}` with 2–8
  stops. Tokens and pairs follow the theme; a fixed color is for content that
  shows a color itself, such as a color-scheme preview.
- A gradient's `angle` is in degrees clockwise from pointing up, as in CSS
  `linear-gradient`: 0 runs upward, 90 to the right, and 180, the default,
  downward. Its line passes through the middle of the shape (a path's
  `bounds`, or the box of its points) and is as long as it takes for the
  corners the angle points at to take the first and the last stop.
- A group's `x` and `y` place its origin, and `scale` scales what is inside
  it: its `children`, `w`, `h`, and `radius` are in the group's own
  coordinates.
- A group with `on: ["click"]` is a control and needs `id`, `w` and `h` (its
  hit area), and `label`, read by screen readers. Tab moves between clickable
  groups. The host draws `states` without a round trip: `fill`, `stroke`,
  `width`, and `shadow` paint the group's `w` × `h` area with its `radius`
  behind the children, and `scale` and `opacity` apply to the whole group.
- `shadow` is an elevation step 1–3 mapped to the host's shadows. Coordinates
  and sizes are within ±1,000,000. Blur, filters, blend modes, radial
  gradients, custom fonts, animation, and text input are not part of a canvas;
  input uses host controls beside it.
- An `image` is read from the installed package the way its icons are: the
  path stays inside the package, through real directories, to a regular PNG
  file within the limits below. The host loads it off the window thread the
  first time a scene draws it and keeps it until the view closes. Until then,
  and for a file that is missing, too large, or cannot be decoded, the scene
  draws without it; the host logs a failure once.
- Canvas text is not searched. A settings region names its words in
  [`keywords`](#settings-regions).

#### Budgets and identifiers

| Limit | Value |
| --- | --- |
| One view, as JSON | 3 MiB |
| Host-control nodes | 512 |
| Nesting of nodes, tree items, or canvas groups | 16 levels |
| Items of one tree | 2000 |
| Canvases of one view | 8 |
| Nodes of one canvas | 2000 |
| One canvas scene, as JSON | 256 KiB |
| One canvas image file | 256 KiB, at most 1024 × 1024 pixels |
| Patches of one result | 512 |

Node, tree item, and canvas node IDs are 1–64 letters, digits, `.`, `_`, or
`-`, starting with a letter or digit, and unique among the host controls, the
items of one tree, and the nodes of one canvas. Fields are omitted rather
than sent as `null`.

#### Lifecycle and failure

The host sends `open` when the view becomes visible and `close` when it goes
away; it cancels a pending call on close, on disable, update, or removal of
the plugin, and when the workspace closes, and drops late replies. Each call
has a 2 second timeout. A failed, timed-out, or refused call leaves the last
view drawn and shows the error in the view's own frame, with a Retry action;
the rest of the window stays usable. A settings region without a drawn view
falls back to the plugin's declared setting rows on that page, which can still
be edited. The host owns the frame, clipping, scrolling, and every popup; a
view cannot open dialogs, send notifications, or change anything outside its
frame. View state lives in the backend and the host's memory, never in the
installed package or application bundle.
