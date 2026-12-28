# Rust Core API

## Normalized shortcut import validation

`keymap.decodeImport` accepts `{commandIDs: string[], reply: {bindings:
[{commandID: string, keys: [{key: string, modifiers: string[]}]}]}}` and
returns `{bindings: [...]}`. The caller supplies its current action catalog;
unknown or duplicate actions, duplicate keys or modifiers, unknown fields,
unsupported keys and unmodified printable keys fail with `invalid_request` and
no partial result. Modifiers are `control`, `alt`, `shift` and `meta`, in
that canonical order. Keys are lowercase single ASCII graphic characters,
`f1` through `f24`, or `up`, `down`, `left`, `right`, `return`, `tab`,
`space`, `backspace`, `delete`, `escape`, `pageup`, `pagedown`, `home`, `end`
and `insert`. This is the portable vocabulary; each host must still reject keys
its native input and shortcut model cannot represent. A printable character or `space` requires `control`, `alt` or
`meta`. Empty key lists represent an explicit unbinding. Actions are returned
in ID order; each action's key order is retained because the first is its
primary binding. A shortcut used by different actions is retained for the
host's final conflict check. Requests are limited to 1 MiB, 4096 catalog IDs,
4096 actions, eight keys per action and 128 UTF-8 bytes per ID. The shared
[fixtures](../fixtures/keymap/import-provider-v1.json) cover this contract.

This validates normalized results only. It neither parses an IDE's private
format nor discovers or starts a provider; an unimplemented provider API must
not be inferred from the existence of this Core command. Conditional rules and
multi-stroke keys cannot be represented and must not be silently made global.

`debug.startOrContinue` accepts `{active, paused, requestPending}` booleans and returns
`{action: "start" | "continue" | "none"}`. An in-flight request or an active,
non-paused session returns `none`; an inactive session starts, and an active
paused session continues. The platform executes the result against its current
session and must still guard against state changes.

`keymap.planImportBindings` accepts `{current: [{commandID, customized, keys}],
incoming: {bindings}}` and returns `{displaced, conflicts}`. Current entries
are the host's complete action catalog and effective key-press bindings;
non-key-press bindings remain in the host and are never displaced. Incoming
bindings use the same validation as `keymap.decodeImport`. Each displacement
names an unchanged default action and only the keys to remove. A customized
owner or two imported actions claiming the same key produces a conflict naming
`commandID`, `ownerID` and `key`; a conflict clears all displacements so a
caller cannot apply a partial plan. Actions included in the import replace
their old bindings, permitting swaps. Results are deterministic. Requests are
bounded to 1 MiB, 4096 actions, eight keys per action, 4096 conflicts and
131072 ownership comparisons. Hosts must recheck the source and settings
revisions at apply time. See [plan fixtures](../fixtures/keymap/import-plan-v1.json).

`keymap.planImportSources` accepts `{manifest, providerID}` and returns
`{inputs, recognition, limits}` for exactly that declared provider after validating the entire
manifest; an unknown provider or invalid manifest returns `invalid_request`.
The payload is bounded to 1 MiB. It performs no filesystem I/O and does not
establish package trust: callers must supply the enabled, previously accepted
plugin manifest. Selectors and native read limits are defined by the
[plugin contract](../../shared/plugins/contract/v1/README.md#shortcut-import-providers-core-foundation).
The returned limits bound selectors, recognition probes, files, bytes per file and per snapshot,
bytes per chunk, directory entries scanned and matching entries per directory;
native adapters apply these values to their I/O.
See [source plan fixtures](../fixtures/keymap/source-plans-v1.json).

For the provider foundation, `lsp.startServer` optionally accepts
`keymapImportProviders`, an array of at most eight declared plugin-local IDs.
Only a plugin-owned session with valid IDs offers
`experimental.litheKeymapImport: {versions: [0], providers}`. A backend may
select a non-empty, duplicate-free subset using `{version: 0, providers}`;
Core emits `keymapImportProviders` with `result: {providers}` only for a valid
selection. Invalid IDs, unknown selections and unsupported versions enable no
providers. This negotiation alone does not implement the product workflow. See the
[negotiation fixtures](../fixtures/keymap/provider-negotiation-v1.json).

`lsp.keymapImportRequest` accepts `{sessionId, operationId?, providerID,
snapshotID, timeoutMilliseconds?}` and returns `{operationId}`. The requested
provider must have been selected in that exact session. `snapshotID` is an
opaque 1–128 byte ASCII alphanumeric, hyphen or underscore token, never a
filesystem path; the native snapshot service must separately enforce ownership,
expiry and read permissions before supplying any source data. The method sends
`lithe/keymap/import` with only `{providerID, snapshotID}` and caps the request
deadline at 60 seconds. Completion returns the untrusted JSON-RPC reply as
`result.value: {id, response}`; callers must validate successful reply data via
`keymap.decodeImport` before applying it. Replies larger than 1 MiB fail with
`plugin.keymapImport.replyTooLarge`; no partial result is returned. Normal
session cancellation and teardown apply. Backend attempts to call
`lithe/keymap/*` are refused as recursive domain calls. The macOS host has a
scoped snapshot service, but native provider discovery and a product consumer
are not implemented yet.

## Shortcut context compilation

`keymap.parseContext` accepts `{expression: string}` and returns
`{parsed: {keys: string[], values: boolean[]} | null, error: {code: string, byteOffset: number} | null}`.
Exactly one of `parsed` and `error` is non-null. Diagnostics use zero-based UTF-8
byte offsets in the original expression, not editor UTF-16 positions.

The grammar supports boolean context identifiers (`[A-Za-z0-9_.]+`, with
`true`/`false` reserved), quoted strings, parentheses, unary `!`, strict typed
`==`/`!=`, `&&`, and `||`, in that descending precedence order (unary precedes
equality, which precedes AND and OR). Comparisons are not chainable; use explicit
boolean operators. Strings support escaped quotes, backslash, `n`, `r`, and `t`.
Missing context keys are false; non-empty strings are truthy. Whitespace-only
source is an unconditional match. This is Lithe's boolean context grammar,
not the full VS Code context-key language.

Source is limited to 4096 UTF-8 bytes, 128 tokens, 32 nested parentheses/unary
operations, and 12 distinct context identifiers. Full consumption is required.
Syntax diagnostic codes are `invalid_character`, `invalid_escape`,
`unclosed_string`, `expected_operand`, `expected_closing_paren`,
`trailing_token`, `too_long`, and `too_complex`. Syntax diagnostics are
successful protocol responses with no partial plan; malformed request shapes
use the existing `invalid_request` envelope.

Core computes the entire truth table. `keys` are sorted by ASCII order and
`values` has exactly `2 ** keys.length` entries; key zero supplies the least
significant bit of the index. A native boolean snapshot can synchronously
project its key values to that index and look up the Core-produced result.
Hosts must not tokenize source, interpret an AST, or recompute expression
semantics. This preserves synchronous keyboard default prevention without
an IPC round trip per key event. The maximum table has 4096 outcomes.

`keymap.evaluateContext` accepts `{parsed, context: {[key: string]: boolean}}`
and returns `{matches: boolean}`. It evaluates the same precompiled table,
rejecting oversized, noncanonical, duplicate-key or incorrectly sized plans
with `invalid_request`; it never reparses source. Parsed tables are portable
data, not authorization tokens. Neither command retains global state. Both live
in the pure crate `rust/crates/core-rules`.

Windows validates imports before changing the preset/store and validates
additions/updates before persistence. Hydrated/default/extension bindings stay
inactive until their Core table is ready; invalid conditions stay inactive.
Compilation is refreshed on binding/preset changes, and the keyboard owner
releases preparations on teardown. Expression caching is limited to 256 entries
and native compilation to 16 outstanding requests. Cache limits, teardown and
stale-store guards belong to the window adapter. macOS has no free-form
`when` parser and is unchanged. See `rust/fixtures/keymap/context-v1.json`.

## Shortcut binding conflicts

`keymap.analyzeConflicts` accepts `{platform: "macos" | "windows", layers: [{entries: [{command, key, when?, enabled?}], disabledCommands?: string[]}]}`
with layers ordered from the lowest priority (defaults) to the highest (user
overrides) and returns `{conflicts: [{key, when, commands}], invalid: [{command, key, code}]}`.
Within a layer, a command's entries replace every lower layer's entries for that
command; `disabledCommands` unbind a command from lower layers first. An entry with
`enabled: false` is in force but unbound. Conflicts are computed over the final
effective bindings only: two different commands with the same canonical key sequence
and whitespace-normalised `when` clause. Binding text is case-insensitive, modifier order
and aliases do not matter (`cmd`/`command`/`mod` follow `platform`: Command on macOS, Control on
Windows; `meta`/`super`/`win` are always Meta; `option`/`opt` are Alt; `return` is `enter`; `esc` is
`escape`), chords are whitespace-separated steps, a trailing `+` is the plus key, and `doubleshift`
is the double-tap Shift gesture. Parse failures are listed in `invalid` with `empty`, `empty_key`,
`multiple_keys`, `too_long` or `too_many_steps` and never take part in conflicts; more than
20000 entries is `invalid_request`. Hosts reject saving a binding when a conflict contains the edited
command. Native key-event conversion and the synchronous matching path stay in the host.
The analysis lives in the pure crate `rust/crates/core-rules`.
See `rust/fixtures/keymap/binding-conflicts-v1.json`.

`keymap.modifierGestureStep` accepts `{state?, event, timestamp}` and returns `{state, triggered}`. It is the
double-Shift gesture as a pure transition: `event` is `{kind: "keyDown"}`, `{kind: "reset"}` or
`{kind: "flags", shift, otherModifiers}`; `timestamp` is seconds on a clock the host keeps; `state` is opaque
host-held memory (omit it for the idle state) that the host sends back with the next event. The rule lives in the
pure crate `rust/crates/core-rules` (no I/O, no clock) so it can run on a synchronous key path; hosts call it
through the C ABI. A malformed payload is `invalid_request`. Hosts only convert native events to this input and act
on `triggered`; Core and the rules crate test the rule step by step against
`rust/fixtures/keymap/modifier-gesture-v1.json`.

`editor.workbenchState.reduce` accepts `{state?, action}` and returns `{state, removedGroupIds}`. `state` is
`{groups, focusedGroup?}`; a group is `{id, members, selected?, mru?, pinned?, preview?}` (ordered members, the shown
member, most-recent-first order, pinned members, one transient preview), which is the union of what macOS (a flat
tab list with placements and per-group selection) and Windows (pane groups with MRU, pins and preview) track.
`action` is tagged by `kind`: `normalize {emptyGroups?, unplaced?}`, `open {group, member, activate?}`,
`close {group, member, emptyGroups?, selectionFallback?}`, `activate {group, member?}`,
`move {member, from, to, before?, after?, activate?, emptyGroups?, selectionFallback?}` (with `from == to` it only
repositions), `reorder {group, fromIndex, toIndex}`, `setPinned {group, member, pinned}`,
`setPinnedEverywhere {member, pinned}`, `setPreview {group, member?}`, `clearPreviewEverywhere {member}` and
`mergeGroup {from, into, activateSelected?}`. Every group an action touches leaves with unique members, a selection
that is a member (the first one when it was missing or stale, `null` when empty), an MRU order that starts at the
selection and lists every member once, and pins and preview that only name members; groups an action does not touch are
returned as sent, so a host may send only the groups an action involves. `emptyGroups` is `keep` (default), `remove`
(may leave no group) or `removeKeepingFirst`; it applies to the group a `close` or `move` emptied and to every group for
`normalize`. `selectionFallback` is `adjacent` (default: the member that slid into the vacated position) or `first`.
`normalize.unplaced` members no group lists join the focused group (the first group when `focusedGroup` is missing or
stale), and `focusedGroup` moves to the first remaining group when its group was removed. Actions that name an unknown
group or an unknown move destination change nothing. `removedGroupIds` lists removed groups in their previous order so
hosts that keep their own layout tree can prune it; a host that keeps the tree in the shape below uses
`editor.groupLayout.reduce` instead. A malformed payload is `invalid_request`. It lives in `rust/crates/core-rules` and
hosts call it synchronously through the C ABI, one call per user action. Core and the rules crate run every case of
`rust/fixtures/editor/workbench-state-v1.json` through it.

`editor.groupLayout.reduce` accepts `{state?, layout?, action}` and returns
`{state, layout, removedGroupIds, group?, rejection?}`. `state` is the `editor.workbenchState.reduce` state, and its
group IDs must be unique and not empty. `layout` is the tree that divides the editor area among the groups: a leaf
`{group}` or a split `{node, row?, first, second}`, where `row` lays the children side by side (otherwise `first` is
above `second`) and `node` is the host's number for the split, unique in the tree; a group appears at most once, and
`layout` is `null` or missing when the editor area shows no group. Groups the layout does not show, such as a group
docked in a tool window, may be in `state`. Splitter ratios, pixels and the drag in progress stay in the host, which
keeps them by `node` and starts a split Core made in the middle. Before and after the action a leaf whose group is not
in `state` leaves the tree, and the sibling of a removed leaf takes the room of their split. `action` is any action of
`editor.workbenchState.reduce`, or tagged by `kind`:

- `openTab {member, preferredGroup?, newGroup}` opens and shows `member` in `preferredGroup` while the layout shows it,
  otherwise in the first group of the layout (leftmost, then topmost). Without a layout it adds the empty group
  `newGroup`, which must be new, after the others and makes it the whole layout.
- `dropTab {member, target, docked?, dockable?, newGroup?, newNode?}` releases a dragged tab. `docked` lists groups in
  tool windows and `dockable` says whether the tab may join them. `target` is tagged by `kind`: `join {group, index}`
  puts the tab in `group` at `index` counted among its tabs without the dragged one (an index past the end appends; in
  the tab's own group it reorders), `split {group, edge}` with `edge` `left`, `right`, `top` or `bottom` puts it in the
  new group `newGroup` on that side of `group` under the new split `newNode`, and `empty` puts it in the new group
  `newGroup` that becomes the whole layout. The tab is shown where it lands, and a group it left empty is removed
  unless it is docked. `group` in the response names that group. A drop whose tab or place no longer fits the request
  returns `rejection: "editor.groupLayout.stale"` (the tab is in no group, `group` is not in `state`, a split `group`
  is not in `layout`, or `empty` while `layout` shows a group); a place the drop rules refuse returns
  `rejection: "editor.groupLayout.refused"`. With a rejection, `state` and `layout` are as sent. A split or an empty
  drop without a new `newGroup`, or a split without a `newNode` unused in the layout, is `invalid_request`.
- `removeEmptyGroups {groups}` removes the named groups that have no tab and keeps every other group.

`group` is set after `openTab` and an applied `dropTab`. `removedGroupIds` lists the groups that left `state` in their
previous order.

`editor.groupLayout.dropTargets` accepts `{state?, layout?, member, docked?, dockable?}` and returns
`{groups: [{group, join, split, append}], empty}`, one entry per group of `state` in its order. The drop rules: a group
whose only tab is `member` accepts nothing, since the drop changes nothing, and neither does a docked group when the tab
is not `dockable`. Every other group accepts the tab in its strip (`join`); its body accepts a split on an edge
(`split`) unless the group is docked or the layout does not show it, and accepts the tab at its end (`append`) unless
the tab is already in the group. `empty` says the editor area shows no group and the tab may open its first one. A
tab no group has gets no place. The host asks once when a drag starts and hit-tests the pointer against what it
painted. A malformed payload is `invalid_request` for both commands. Both live in `rust/crates/editor-layout`; Core
runs every case of `rust/fixtures/editor/group-layout-v1.json` through them.

`workspace.classifyVisibility` accepts `{hiddenDirectoryNames?, hiddenFilePatterns?, entries: [{path, isDirectory?}]}`
and returns `{hidden: boolean[], watchedDespiteHiding: boolean[]}` with one answer per entry, in request order. `path`
is workspace-relative with `/` separators; `isDirectory` is `true` for a folder, `false` for a file and omitted when the
host does not know (every component may then be a folder). The two lists are the user's own entries: Core adds the
default folders and patterns, and a `!entry` turns a default off. Matching ignores case. A folder name hides the folder,
everything below it and a file with that exact name (a linked worktree's `.git` file). `hidden` means the tree, search and
Local History leave the path out; `watchedDespiteHiding` marks the hidden project configuration folder (`.lithe`) whose file
events must still be delivered, except the built-in noise below it such as `.lithe/run/local.yaml`. Hosts send all children
of a directory in one call. `workspace.visibilityDefaults` takes `{}` and returns the default lists
(`hiddenDirectoryNames`, `hiddenFilePatterns`, `builtInPatterns`, `configurationDirectory`, `configurationPattern`) so hosts
display them without keeping a copy. Both live in `rust/crates/core-rules` like `keymap.modifierGestureStep` and are tested
against `rust/fixtures/workspace/visibility-v1.json`.

The default folders are Core's own (`.git`, `.worktree`, `.worktrees`) plus the folder names the enabled plugins declare;
Core names no language or tool folder itself. The default file patterns are `.DS_Store`, the root `.lithe/**` and
the machine-local run configuration files `.lithe/run/local.yaml`, `.lithe/run/local.json` and
`.lithe/run/plugin/*.local.toml`. `workspace.configureVisibility` accepts `{plugins: [{manifest}]}`, the manifests of every enabled
plugin, and replaces the declared names with theirs: each build system's `layout.hiddenDirectoryNames` (its generated
output, such as `target`) and the directory markers of each VCS provider (its metadata, such as `.svn`). It returns
`{hiddenDirectoryNames, rejected: [{index, error}]}`: every declared name, sorted, and the manifests that failed
validation, which contribute nothing. The names are process-wide and apply from the next request, listing or scan: the
tree, search, file events, Local History's default ignored folders, run discovery, build detection and VCS root and
repository discovery. Hosts send the full list at startup and whenever a plugin is enabled, disabled, installed or
removed; `{plugins: []}` clears it. A malformed payload is `invalid_request`.

## Terminal provider selection (internal)

`terminal.resolveProvider` is a pure host command, not a plugin API. The trusted host supplies
only enabled, platform-ready rows. Selection neither grants access nor loads code, opens a PTY,
starts a shell or changes shell preferences. Runtime capabilities and grants must still be checked.

- Request: `{authority, session?, surface?, requiredFeatures?, candidates, explicit?, workspace?, user?, distribution?}`.
  Authority is `local` or `remote`; omitted session/surface are unconstrained and requiredFeatures defaults to [].
- Each candidate is `{pluginID, providerID, variantID, session, surface, authority, features}`.
  Session is `stream|managed`, surface is `canvas|bitmap|texture|child`, authority is a nonempty list
  of supported authorities. A single row must match every constraint and contain every required feature.
  `features` is a list of declarations only (`[]` for none), not an authorization grant. Unknown
  well-formed extra names are preserved and do not block selection. Never combine variants;
  the host must recheck actual runtime support and permissions before use.
- Preferences are `{pluginID, providerID, variantID?}`. Explicit selection is binding; otherwise use
  the first preference with eligible rows in workspace, user, distribution order, or all eligible rows.
- Results: `{status:"selected", selected:row}`, `{status:"needsSelection", choices:[rows...]}` sorted
  by pluginID, providerID, variantID (bytewise), or `{status:"unavailable", reason}` with reason
  `explicitMissing`, `explicitIncompatible` or `noMatch`. Row contents retain their original list order.
- At most 256 candidates and 64 features per list. IDs and feature names are case-sensitive,
  1–128 ASCII bytes from `[A-Za-z0-9._-]`. Duplicate identities, repeated list entries, unknown
  fields and malformed rows (even ineligible ones) fail with `invalid_request`.
  See `rust/fixtures/terminal/provider-v1.json`.

### Installed providers and authorization

After validation with host capabilities and install review, use
`plugins.installed.contributions` to discover candidates. Rebuild on install,
update, disable and removal. Intersect with `plugins.installed.lifecycle` enablement,
trust and platform/ABI support. Concatenate the remaining `candidates` lists unchanged
(up to 256 total, never silently truncate), keeping package versions and pins beside them.
Do not dispatch activation on discovery or selection. Resolve again if this snapshot changes.

Immediately before each load call the host-only `terminal.authorizeProvider` with
`{manifest, hostCapabilities, pluginID, version, enabled, grantedPermissions, authority,
selected, nativeView, loadConsent}`. All fields required. Send the current installed
manifest, host version map, installed owner and version, effective enablement, **actual**
granted permission names (not the manifest wish list), current workspace authority,
unchanged selected row, corresponding reviewed native declaration and explicit consent
for this load. Never accept these facts from a plugin. Core revalidates the manifest,
requires both `ui.contribute` and `terminal.provide` and checks identity, version,
whole row, authority and pin. Success: `{status:"ok",plan:{activationEvent,nativeView,selected}}`.
Malformed requests fail with `invalid_request`. Invalid packages or unsupported capabilities
return normal plugin rejections; stale selections, mismatches and missing grants return
`{status:"rejected",error:{code:"plugin.host.permissionDenied",field,message}}`, no plan.
This pure check issues no reusable token. The host must still verify files, layout,
runtime capability intersection, cancellation and separate execution consent. See the
[native terminal contract](../../shared/plugins/contract/v1/README.md#native-terminal-providers)
and `rust/fixtures/terminal/installed-provider-v1.json` for host facts and diagnostics.

## Terminal link targets

`terminal.parseLinkTarget` accepts `{texts: string[], baseDirectory?, homeDirectory?, providerSchemes?: string[]}`
and returns `{targets: (Target | null)[]}` with one entry per text. A target is
`{kind: "file", path, line, column, explicit}` or `{kind: "external", url}`. Core splits a trailing
`:line[:column]` (positive integers), decodes `file://` URIs (percent escapes, `localhost`, Windows drive
and UNC forms), expands `~` from `homeDirectory`, and resolves relative paths against `baseDirectory`
lexically (`.` and `..`), keeping Windows drive/UNC separators. `providerSchemes` name host file
providers (for example `remote`, `wsl`): such URIs are returned unchanged, and under a provider
`baseDirectory` relative and rooted POSIX paths stay inside that provider. Other `scheme://` texts and
`mailto:` are `external`; a bare `name:12` is a file, not a scheme. `explicit` is true when the text
itself says it is a path (separator, `~`, `file://`, provider URI or line suffix). Core never inspects
file extensions or touches the file system: the host checks existence, owns hit regions, and opens the
target. At most 256 texts of 4096 bytes. See `rust/fixtures/terminal/link-target-v1.json`.

## Output styles

`outputStyle.decode` accepts `{text, state?}` or `{bytes, encoding?, state?}` and returns `{lines: Line[], open: Line,
state}`. A host sends each chunk of one console's output as it arrives, passing back the `state` the previous answer
returned (none for the first chunk), and keeps only plain text plus styled ranges, so copying, search, output links
and the IDE API never see an escape. A host that reads a process's pipes sends `bytes`, the bytes exactly as written in
standard base64, so Core decides the characters (see Output encodings); `text` is for output that is already text, and
every chunk of one console uses the same kind. A
`Line` is `{text, spans?}`: the text without its line ending and `{start, length, style}` ranges in UTF-16 code units,
ascending and non-overlapping; text outside every range is plain. A `style` has optional `foreground` and `background`
(`{index: 0-255}` or `{rgb: "#rrggbb"}`) and the flags `bold`, `dim`, `italic`, `underline`, `inverse`, `hidden` and
`strikethrough`, each omitted when unset. `lines` are the lines the chunk ended, oldest first, the first continuing the
previous open line; `open` is the line still open, which the host shows after them. The state (the open line, the
style in effect, an unfinished escape sequence, a pending carriage return and, for bytes, the bytes of the open line
not decoded yet) is opaque to the host, and a state Core did not return, or returned for the other kind of input, is
`invalid_request`. A request with neither or both of `text` and `bytes`, or with `encoding` and `text`, is
`invalid_request`.

SGR (`ESC [ … m`) sets the style across chunks and lines: 0 resets; 1, 2, 3, 4 (`4:0` off), 7, 8, 9 and 21 set
attributes and 22–29 clear them; 30–37, 90–97, 40–47 and 100–107 pick palette colours 0–15, and 39 and 49 restore the
defaults; 38 and 48 take `5;n` or `2;r;g;b`, also in the colon forms `38:5:n`, `38:2:r:g:b` and `38:2::r:g:b`; 58 is
consumed and ignored, and an invalid colour keeps the current one. `\n` ends a line. `\r` makes the next printed
character replace the line, so `\r\n` is a plain line ending and progress rewrites keep their last state; `ESC [ 2 K`,
and `ESC [ K` right after a carriage return, clear the line; `ESC [ G` (column 1) acts as `\r`. Private (`<=>?`) and
intermediate-byte sequences, every other control sequence, OSC/DCS/SOS/PM/APC strings (up to BEL or `ESC \`, keeping
the text between OSC 8 hyperlink markers), other escapes, and control characters other than tab are dropped. The host
maps palette entries 0–15 to its theme and 16–255 to the xterm cube and grey ramp, swaps colours for `inverse` and
draws `hidden` text in the background colour. A chunk is at most 1 MiB; lines longer than 16 KiB continue on the next
line, and a line keeps at most 512 ranges. Lives in `rust/crates/terminal`; see
`rust/fixtures/terminal/output-style-v1.json`.

## Output encodings

A process writes bytes, and not always UTF-8: on Windows a program writing to a pipe often uses the system ANSI code
page (a JVM on a Chinese system writes GBK), and one build can mix both. For `bytes`, Core cuts the output into lines
at `\n` and `\r` before decoding, which is safe because every supported encoding is ASCII-compatible and none uses
those bytes or ESC inside a character (so UTF-16 is not supported), and decodes each line with the first candidate it
is valid in; a line valid in none is decoded with the candidate that replaces the fewest characters, the earlier on a
tie. An unfinished line is held as bytes until it ends, because its encoding is known only then, and `open` shows it
decoded so far (a character still incomplete is left out), so a later answer may show the same open line differently;
a held line that would outgrow the 16 KiB line limit is decoded up to its last character boundary instead. A chunk is
at most 1 MiB of bytes.

`encoding` is a policy `{setting?, declared?, windows?}`. `setting` is `auto` (the default) or the id of the one
encoding every line is decoded with. In `auto`, the candidates are, in order and without repeats: `declared`, an
explicit encoding the starter of the process says it writes; `utf-8`; and, only when `windows` is true, `gbk`.
The default is UTF-8 everywhere, with GBK compatibility on Windows regardless of the host's locale or ANSI code page.
Hosts pass whether they are Windows; an absent policy is UTF-8 alone. A valid UTF-8 line stays UTF-8 when there is no
explicit declaration, and only lines that fail UTF-8 are tried as GBK on Windows. A single line mixing encodings or
legacy bytes that also happen to be valid UTF-8 cannot be unambiguously detected; explicit choices resolve ambiguity.
The ids are `utf-8`, `gbk`, `gb18030`, `big5`, `shift-jis`, `euc-jp`, `euc-kr`, `windows-874`, `windows-1250` to
`windows-1258` and `koi8-r`; parsing is case-insensitive and accepts the aliases `utf8`, `cp936`, `cp950`, `shift_jis`,
`sjis`, `cp932`, `eucjp`, `euckr`, `cp949`, `cp874`, `cp1250` to `cp1258`, `iso-8859-1`, `latin1` (both Windows-1252,
as in the WHATWG Encoding Standard) and `koi8r`. An unsupported id or unknown policy member is `invalid_request`.

`outputEncoding.resolve` takes the same policy and returns `{candidates, encodings}`: the ids a line is tried in, in
order, and every id a setting may choose, in menu order, so a settings page can show what automatic means on this
machine. It fails as `outputStyle.decode` does for an unsupported id or an unknown member. See
`rust/fixtures/terminal/output-encoding-v1.json`.

The Rust core is the application runtime shared by every Lithe host. The Go
desktop host links the `staticlib` through cgo and calls the stable C ABI:

```c
const char *lithe_core_version(void);
int32_t lithe_core_is_plain_text(const uint8_t *bytes, size_t length);
char *lithe_core_execute_json(const char *request);
char *lithe_core_execute_document_json(const char *request, const uint8_t *bytes, size_t length);
char *lithe_core_execute_json_with_events(const char *request, void (*callback)(const char *, void *), void *context);
int32_t lithe_core_git_askpass(const char *prompt);
int32_t lithe_core_cancel(const char *operation_id);
void lithe_core_free_string(char *value);
void lithe_core_install_log_waker(void (*callback)(void *), void *context);
int32_t lithe_core_remove_log_waker(void *context);
```

The canonical C declarations are in `rust/crates/core/include/lithe_core.h`.
Strings returned by the core are UTF-8 JSON allocated by Rust. The caller must
release response strings with `lithe_core_free_string`.

### Localized action search

`search.actions` accepts `{query, candidates: [{texts: [string]}]}` and returns
`{indices: [integer]}`. Native hosts supply the original title, subtitle and group
alongside their current interface translations. Plugin-owned titles stay verbatim.
Core performs case-insensitive, NFC-normalized Unicode subsequence matching after removing query
whitespace, preserving input order and returning zero-based candidate offsets.
It retains no catalog, performs no workspace I/O, and never executes actions. The
matcher lives in the pure crate `rust/crates/core-rules`.
The request is limited to 4096 candidates, 16 fields per candidate, 2 MiB of text
and a 4096-byte query; excess input returns `invalid_request`.
[Action search fixtures](../fixtures/search/actions-v1.json) cover both languages,
English aliases, ordered results, Unicode and literal plugin titles.

### Remote workspace path identity

Workspace-aware commands accept an optional top-level `remoteWorkspace` with
`sessionId`, `localRoot` (the native placeholder), and `remoteRoot` (the host
folder). Roots must be absolute without parent components; `localRoot` must
have a final component. Without this context commands retain local behavior.
Remote failures never trigger a local filesystem or process fallback.

Paths below `remoteRoot` project below `localRoot`. Absolute host paths outside
that folder, including containing Git repositories and canonical symlink
targets, project below a virtual sibling named
`<localRoot final component>.lithe-remote-host`, followed by the host path with
its leading `/` removed. For example, opening `/srv/repo/src` as `/native/src`
returns `/native/src.lithe-remote-host/srv/repo` for the containing repository.
This namespace is not materialized or persisted as user data. The native
registry recognizes both namespaces as the **same binding** and attaches its
original context to subsequent requests (status, stage, watch, etc.). Core
reverses both projections before accessing the host. Never infer a connection
from a raw host absolute path or use `..` to escape the placeholder. Multiple
hosts with the same host path retain distinct native identities; mixed local
and remote roots or different bindings in one request remain unsupported.
Only schema-owned path/URI fields are mapped; opaque argv and user text stay
unchanged. This is a client/Core projection, not a remote-server wire change.

The ACP Agent ABI and the `agent.*` commands were removed together with the
Agent conversation feature. `lithe_agent_open_json`, `lithe_agent_send_json`
and `lithe_agent_close` no longer exist, and Core starts no adapter, proxies no
model call and keeps no conversation history. Rust Core keeps only deterministic
AI configuration parsing (`ai.configuration.*`).
The removed ABI text, fixtures and the `lithe-agent-host` crate remain available
in this repository's history.

## Envelope

The typed `lithe_core::ai` API provides credential-free commit request planning,
configuration parsing, and response decoding. macOS uses `ai.commitInputBudget`,
`ai.planCommit`, and `ai.decodeCommitMessage` over the existing JSON C ABI; Windows
uses the typed API. The [AI commit contract](ai-commit.md) defines the bounded diff
prefixes, payloads, errors and platform-owned I/O.
`ai.pullRequest.plan` / `ai.pullRequest.decode`, `ai.completion.plan` /
`ai.completion.decode` and `ai.inlineEdit.plan` / `ai.inlineEdit.decode` share
that provider request model; see [AI generation requests](ai-generation-requests.md).

Every request has this shape:

```json
{
  "id": "request-id",
  "operationId": "operation-id",
  "timeoutMilliseconds": 30000,
  "origin": { "source": "user", "trigger": "find-in-files", "operation": "op-7f3a" },
  "command": "workspace.search",
  "payload": {}
}
```

`operationId` is optional for compatibility and defaults to `id` when `id` is
present. `timeoutMilliseconds` is optional; a positive value starts a
cooperative deadline. `lithe_core_cancel` is thread-safe and returns `1` when
the operation is active. Cancellation and deadlines are checked at command
boundaries, workspace traversal points, and Git process waits. They return
`cancelled` or `timed_out` in the standard error envelope.

`origin` is optional diagnostics provenance:
`{ source?: "user" | "background" | "unknown", trigger?: string, operation?: string }`.
It never changes command behavior. `trigger` is the stable identifier of the UI
action that caused the request, and `operation` is the correlation identifier
shared by that action and every request it caused. A `trigger` must be 1–64
bytes of ASCII letters, digits and `._:/-$`, and an `operation` 1–128 bytes of
ASCII letters, digits and `._:/@+-`. A value outside its shape is omitted from
the trace instead of failing the request. See [Execution traces](#execution-traces).

Successful responses contain `ok: true` and `data`. Failed responses contain a
stable error code and a user-facing message:

```json
{
  "id": "request-id",
  "ok": false,
  "error": {
    "code": "invalid_request",
    "message": "Invalid JSON request"
  }
}
```

A panic inside a request does not cross the C ABI, where it would abort the
host process. The dispatcher catches it and returns `unknown` with details
`request_panicked` and the message `Core request failed unexpectedly`. Core
records the panic as `app.core.panic_interrupted`, with the request's method
and op, before it returns, so the host does not log the panic again.

## Commands

The MCP configuration and library commands were removed with the agent-facing MCP
subsystem: `mcp.parseConfiguration`, `mcp.parseRegistry`, `mcp.featuredRegistry`,
`mcp.planWrite`, `mcp.toolPolicy`, `mcp.commandLine`, `mcp.librarySnapshot`,
`mcp.validateDraft` and `mcp.batchPlan` no longer exist, together with
`rust/fixtures/mcp` and `rust/contracts/mcp-registry-page.json`. The IDE-facing MCP
server (`lithe-mcp` plus `rust/fixtures/ide-api/mcp-protocol.json`) is unaffected and
stays in `lithe-ide-host`.

Every command name `CoreCommand::parse` accepts has exactly one row below. The
`protocol::command` tests compare this table with the parser, so adding, renaming
or removing a command fails until the table changes in the same commit.

| Command | Purpose |
| --- | --- |
| `application.cli.planLaunch` | Route a literal path, link, window launch or theme subcommand |
| `application.cli.openTarget` | Plan opening an observed file or directory |
| `application.cli.editRegistration` | Plan a shell launcher registration edit |
| `theme.planRead` | Select portable theme file candidates and read bounds |
| `theme.resolve` | Resolve both slots, per-role sources, styles and diagnostics |
| `theme.planEdit` | Plan checked theme queries, previews, edits and imports |
| `theme.schema` | Return authoring schemas for theme and override documents |
| `application.fileAssociations.catalog` | Project the built-in highlighted text suffixes into native package formats |
| `application.fileAssociations.plan` | Validate an explicit selection against current native association revisions |
| `core.ping` | Verify the ABI and protocol version |
| `ideHost.control` | Control the native IDE capability broker |
| `ai.commitInputBudget` | Budget diff prefixes before crossing the native boundary |
| `ai.planCommit` | Plan a credential-free commit message request |
| `ai.decodeCommitMessage` | Decode a provider commit message response |
| `ai.configuration.sources` | Name the native files of one AI CLI configuration source |
| `ai.configuration.parse` | Parse AI CLI configuration into credential-free metadata |
| `ai.pullRequest.plan` | Plan a credential-free pull request description request |
| `ai.pullRequest.decode` | Decode a strict pull request title and description |
| `ai.completion.plan` | Plan a credential-free one-shot completion request |
| `ai.completion.decode` | Extract the generated text of a completion response |
| `ai.inlineEdit.plan` | Plan a credential-free inline edit request |
| `ai.inlineEdit.decode` | Decode the replacement text of an inline edit response |
| `ai.providerProbe.plan` | Plan one credential-free request to list models or test a model for one of the four wire protocols |
| `ai.providerProbe.detect` | Plan one credential-free probe per wire protocol (with normalized `baseUrl` and optional per-protocol endpoint overrides) to detect which protocol an address speaks |
| `ai.providerProbe.decode` | Decode a provider probe exchange into a closed category, short error code and listed models without echoing response text |
| `ai.providerProbe.iconCandidates` | List bounded favicon/touch-icon URL candidates for a provider address, site host before API host |
| `ai.providerModels.families` | Group model IDs by family, sorted newest first, for the latest-of-each-family filter |
| `agents.configure` | Load the agents enabled plugins declare, with the permissions the user granted |
| `agents.catalog` | List the configured agents, with whether each checks for a newer CLI and its `install` (`{installers, url?}`: the IDs of the command installers that provide its tool and the install page it declares) |
| `agents.cliVersions` | Compare each named agent's installed CLI version with the newest one its plugin's `latestVersion` function reported, kept in memory per installation; `check` is `cached` (ask no plugin), `ifStale` (ask once an answer is six hours old, 15 minutes after a failure) or `now` (user requests only); answers each agent's `latest`, `comparison`, `updateAvailable` and `checkFailed`, and `updates`, the update commands of the agents behind, which the host runs in its terminal |
| `agents.sessions` | List the live agent sessions |
| `agents.start` | Start a native agent session the user asked for |
| `agents.prompt` | Send, queue or steer the user's prompt, attachments and optional composer references, retaining queued or unconfirmed input until its outcome |
| `agents.composerAnalyze` | Detect a command, resource or file trigger at a UTF-8 byte cursor and return its full replacement range |
| `agents.composerSuggest` | Resolve live CLI candidates or enabled agent library fallback, with deterministic fuzzy ranking, highlights and insertion text |
| `agents.composerReconcile` | Remove deleted composer selections and deduplicate references in their original order |
| `agents.cancel` | Mark the current turn stopping and pause the queue until a real turn-end event |
| `agents.updateQueue` | Remove, move or steer the active turn with one queued input, or resume the user's paused FIFO |
| `agents.respondQuestion` | Validate and reserve an answer or cancellation to a pending structured question |
| `agents.respondPermission` | Answer a pending agent permission request |
| `agents.setConfigOption` | Pick a value of a session setting the agent backend reported |
| `agents.close` | End a live agent session, or with `idleMilliseconds` only one that has been idle that long and loses nothing by it |
| `agents.waitEvents` | Wait, bounded, for agent session events after a sequence |
| `agents.projection` | Read a bounded conversation view or apply a loaded history page |
| `agentSessions.configure` | Open the agent session record cache, and with `dataDirectory` the user's usage settings and rate-limit history in the platform's application data |
| `agentSessions.sync` | Read one agent's changed session files through its plugin |
| `agentSessions.forget` | Drop one agent's cached session records and archive marks |
| `agentSessions.archive` | Mark one recorded session archived, or clear the mark, in `archived-sessions.json` in the `dataDirectory`; Lithe's own mark, the agent's files are not changed; user requests only |
| `agentSessions.files` | User-only trash preflight returning `trashable` and the bounded list of session files with their scan metadata |
| `agentSessions.list` | List a page of recorded agent sessions by directory and order, with their activity, whether each can be resumed, and the whole list's counts with each directory group's `category` (`root`, `temporary`, `hidden`), or find sessions by `sessionID` or batch `sessionIDs`; `archived` (`include`, `hide`, `only`) filters by the archive mark and archived sessions carry `archived: true`; resolved titles are cached in memory per file generation |
| `agentSessions.search` | Search recorded agent session text with the same optional `archived` filter as `list` before limiting hits; with `snippets: true` each hit carries a `snippet` and the UTF-8 byte ranges of its matched words |
| `agentSessions.read` | Read one recorded range as messages and where the next page starts |
| `agentSessions.page` | Read a bounded whole-line window before or after a recorded byte cursor, growing only for a long source line |
| `agentSessions.stats` | Sum recorded agent usage with the latest rate limits. Optional `overview` returns totals, breakdown and time series in one snapshot, and with `overview.speeds: true` also the speed ranking; `groupBy: "hour"` returns sparse `{kind: "hour", startMs}` keys aligned to the fixed UTC offset or optional `hourAnchorMs`; groups and splits by the plugin's `account` and `purpose` labels and filters by them, by `cancelled`, by whole working directories (`cwds`), and by batch `sessionIDs`; non-overview queries accept optional `orderBy` (`tokens`, `uncachedTokens`, `cost`, `costUncached`, `lastStartedAt`), `offset`, and `limit` (up to 500) and return `totalSummaries`; `sessions: {top?}` adds figures per session (nearest-rank p50, p90, p99, mean and max of calls, tokens, cost and duration, and the costliest sessions), `messages: true` the messages per hour or day, and a chosen currency `currency {code, perUSD, atMs}` |
| `agentSessions.calls` | List a page of recorded agent calls, most recent first, filtered like `agentSessions.stats` (`cwds` included), with their cost, cache hit rate and speed, the `generation` and `size` that open the call with `agentSessions.page`, and `context {tokens, window?, share?}`, how full the call's context was against the model's listed window, where to page to each in its session and, when asked, the start of the prompt of its turn |
| `agentSessions.resume` | Build the arguments, directory and copyable command line that continue a recorded session in the agent's terminal form, from the plugin's `terminal.resumeArguments`; needs `agents.run` |
| `agentSessions.export` | Export a recorded session as Markdown of at most `maxBytes`: messages, replies, one line per tool call and their times, keeping the start or the end, in words the host passes in `labels` |
| `agentSessions.subagents` | List a recorded session's subagents, as the plugin's scan reports them, with their calls and each one's usage; empty when the plugin reports none |
| `agentUsage.read` | Read the user's usage settings: the chosen currency, the kept exchange rates, the providers marked as gateways and each installed agent's prices and alerts |
| `agentUsage.setPrice` | Set or remove the price of one model of an agent whose plugin declares `usage.customPrices` (user requests only); its calls use it before the price table |
| `agentUsage.setAlert` | Set or remove alert thresholds on a rate-limit window of an agent whose plugin declares `usage.rateLimitAlerts` (user requests only) |
| `agentUsage.setCurrency` | Choose the currency costs are shown in, one with an exchange rate a plugin reported, or US dollars (user requests only) |
| `agentUsage.setGateway` | Mark a provider as a gateway or unmark it; calls through a gateway count under the provider the model ID names before its first `/` (user requests only) |
| `agentUsage.refreshRateLimits` | Ask the plugin's `usage.rateLimits` function for the agent's current rate limits and keep them as its latest snapshot (user requests only) |
| `agentUsage.refreshExchangeRates` | Ask the plugin's `usage.exchangeRates` function for rates of currencies per US dollar and keep them (user requests only) |
| `agentUsage.rateLimitHistory` | Read the kept readings of an agent's rate-limit windows in a range |
| `agentLibrary.configure` | Open the agent library in the platform's application data |
| `agentLibrary.read` | Read the library `directory`, the library, its skills with the `source` of each one copied in from a folder (`{path, installedAtMs}`), and what each configurable agent's instructions, skills, MCP servers, hooks, environment variables, subagents, slash commands and rules hold, with the agent's `backup: {savedAtMs, modifiedSince}` while Core keeps one its `mcpServerSupport` (the transports and server fields its plugin declares) and its `hookSupport` (what its plugin's `configuration.hooks` calls each portable hook event and matcher), and the `portableHookEvents` a library hook may name with their matchers; each agent hook read back as a declared portable event carries it as `portable`; MCP server variables and headers, and library and agent environment variables, are `{name, valueSet}`, never a value; each agent's subagents, commands and rules are `{path, fields, items}` for the directory its plugin declares, Core listing the directory and the plugin reading each file; each server's, hook's and variable's state per agent compares what a put writes, a subagent's, command's or rule's state compares the file with what Core recorded it wrote there (file, bytes digest and document digest in `state.json`), and `stateDetails` gives the reason an item cannot be put (for a hook `noTarget`, `hooksNotDeclared`, `unsupportedEvent` or `unsupportedMatcher`; for a document `noTarget`, `fieldUnsupported` or `fileTaken`; for a variable `noTarget` or `valueMissing`) and the server or document fields the agent does not keep; `found` groups the servers, hooks (under the portable event where a copy is one), skills, subagents, commands, rules and environment variables agents hold outside the library, marking distinct copies, differences from the library and whether and from which agent each group can be imported; an agent's `instructions` is `{path, state, ownLines?}`, `state` comparing Lithe's block in the file with the library (`absent`, `noBlock`, `current`, `stale`, `edited`, `tooLarge`, `unreadable`) and `ownLines` counting the user's own lines outside it; a library saved with `active` reads as that set `on`; optional `query`, `agent` with `presence`, and `sort` add the keys of the matching items as `matches` |
| `agentLibrary.save` | Replace the library the user edited if it is still at the revision read (hooks with a `name` and `description` kept only in the library and a portable event or a CLI's own; instruction sets each with `on` and `agents`; `active` is refused; subagents, commands and rules as `{name, description?, body, fields?}`; environment variables with write-only values; a server or environment variable without a value keeps the value the library has, a renamed server or variable naming its old name in `renamedFrom`), writing `library.json` owner-only, then write Lithe's block in the instruction file of every agent that follows the library, never over a block edited outside Lithe, and answer each agent's `written`, `unchanged`, `skipped` or `failed` with its reason in `instructions` |
| `agentLibrary.parseServers` | Read the MCP servers a pasted JSON text describes (common client shapes, comments and trailing commas allowed) into the shape `save` takes, values included, without saving; answer `{servers, problems}`, a syntax error with its line and character column and each unreadable entry with its JSON pointer and reason |
| `agentLibrary.apply` | Apply one library change the user chose to one agent's configuration, backing up the configuration or instruction file it replaces first; a server `put` writes only the fields the agent's plugin declares, values included, and is refused for a transport, variables or a switched-off server the agent cannot keep; a hook `put` writes a portable event under the CLI's event and matcher its plugin declares, never the hook's name or description, and is refused for a hook the agent cannot run as given; a hook `remove` names the library hook `id` or the agent's own `hook`; a server `import` takes the agent's server with its values into the library at the revision read without changing the agent, answering `{changed, revision}`; a server or hook goes through the plugin's `edit` on a checked staged copy, and an edit that reports no change is checked against the file as it is (`editNotApplied` when the change is not there); an environment variable `put`, `remove` and `import` work like a server's on the file the plugin names in `targets.environment`; a subagent, command or rule `put` has the plugin write the document into a staged copy of the agent's own file of that name or of `<name>.<extension>` (refused with `fileTaken` when that holds something else), checks it reads back with its content and records what it wrote, `remove` deletes the agent's own files that hold it after backing them up, and `import` copies the agent's own document into the library and records its file, answering `{changed, revision}`; an instruction `write` changes only Lithe's block and needs `replace` over an edited one, and `import` moves the user's own text outside the block into a new or existing set at the library revision read, leaving only the block, and answers `{changed, revision, instructions}` |
| `agentLibrary.createSkill` | Make a library skill whose `SKILL.md` holds front matter with the `name` and one-line `description` given, then `body` or a heading of the name; refuses, ignoring case, a name a library skill holds (`skillExists`) or another entry of the skills folder holds (`skillNameTaken`), and a full library; answers `{name, revision}` |
| `agentLibrary.readSkill` | Read a library skill's `SKILL.md` whole (at most 64 KiB, UTF-8) with its `revision`, the SHA-256 of the file, and list the skill's other regular files by `path` and `size` without reading them |
| `agentLibrary.writeSkill` | Replace a library skill's `SKILL.md` with the whole text the user edited if the file is still at the `revision` read, after checking its front matter (`name` the skill's, nonblank `description` of at most 1024 characters), backing the file up first; answers `{changed, revision}` |
| `agentLibrary.importSkill` | Copy a skill from an agent or a folder the user chose into the library without following any link, leaving `.git` and `.DS_Store` behind and refusing special files, under the names `createSkill` takes; a folder is recorded as the skill's source with the time and the digest of what was copied |
| `agentLibrary.checkSkillSources` | For each library skill copied in from a folder, or those `names` lists, compare the folder with what was copied (`unchanged`, `changed`, or `unavailable` with the refusal a reinstall would give) and say whether the library's copy was `edited` since; reads every file of each folder, never the network |
| `agentLibrary.reinstallSkill` | Copy a library skill again from the folder it was installed from, keeping the version it replaces with the skill's backups and putting it back when the new one cannot take its place; a copy edited in the library since needs `discardEdits` |
| `agentLibrary.removeSkill` | Remove a library skill and its links from agents, with its source record and backups |
| `agentLibrary.checkServer` | For a user request, check one library MCP server with its values and timeouts (each at most 120 s, 30 s when unset) the way an agent connects: a `stdio` server started on this machine in the user's home with the host's `environment` beneath its own, its whole process tree always ended; an `http` or `sse` server only at a loopback address, any other answering `unsupported` without a request; answer the result category, step, exit code, HTTP status or JSON-RPC code, protocol version, `serverInfo`, the listed tools each marked `disabled` when the library leaves it out, and with `stderr: true` a short summary of its standard error with the values the check passed replaced; one check per server and four at once (`agentLibrary.checkBusy`) |
| `agentLibrary.serverProcesses` | For a user request, list the processes of this machine whose command line starts a library `stdio` server, the topmost of each tree, read through the system's own interfaces: process ID, `startKey`, start time, servers, descendant count, parent and, when it can be told, the agent (a running session's CLI, or a process running a tool path the host sent in `agentTools`); running checks and Core's own process are left out, while the processes Core's own process started, such as agents' CLIs a host running Core in its own process started, are listed |
| `agentLibrary.endServerProcess` | For a user request, end a process the list shows, named by `processID` and `startKey`, with its descendants (Unix: `SIGTERM`, then `SIGKILL` after 2 s; Windows: `TerminateProcess`), waiting at most 5 s |
| `agentProviders.read` | Read each agent's model, model providers, profiles and account label through its plugin, with a key reported only as `keySet` and other secrets as variable names; adds the providers Lithe saved (`listKeptBy: "lithe"`) and the agent's `backup: {savedAtMs, modifiedSince}`; always answers `models`, the models the plugin lists (none when it lists none), each with `shown`, beside `activeGlobalModels` (the models of `aiProviders.*` activated for the agent, as `"<providerId>/<modelId>"`), optional `globalEntries` mapping renamed global IDs to retained agent IDs, `hideBuiltinModels` when the listed models are hidden as a whole, and the `efforts`, `speeds`, `effort` and `speed` it reports; always answers `presets`, the providers the plugin offers to add (each with an optional `wire` protocol mapping to `aiProviders.*`), `settings`, any plugin-declared agent-specific settings (`toggle`/`select`/`text`), and the manifest's `editsHeaders` and `probes`; a provider reported with `headers` (names with `valueSet`, never values) also has `headerNames` |
| `agentProviders.apply` | Apply one model, provider, profile or agent-specific setting (`setSetting`) change the plugin declares, through a checked staged copy of the agent's file backed up first (an edit that reports no change is checked against the file as it is, `editNotApplied` when the change is not there); `addProvider`/`updateProvider` may carry a write-only `key` (or `clearKey`) and, for a plugin that declares `editsHeaders`, the provider's whole list of `headers` `{name, value?}` (a header without a value keeps the provider's), all handed only to the plugin's `edit`; `setModel` may include host-only `providerId` to stage `setProvider` and `setModel` together in one file (different targets fail with `unsupportedOperation`); `setModel` (which may carry `effort` and `speed`), `setEffort` and `setSpeed` are refused with `unknownModel`, `unknownEffort`, `unknownSpeed` or `unsupportedCombination` when the listed models do not take them, and `setModelMenu` and `setProviderModels` are Core's own; a separate `targets.modelCatalog` (default `targets.providers`) can require a checked follow-up to bind or refresh the selected catalog, including after combined switches; a `setModel` that leaves out an effort or speed the new model does not take carries the new model's default in its place (unless the value in use follows the CLI's default or an environment variable sets it) and answers `{changed, replaced: {effort?, speed?}}`, each `{from, to}` |
| `agentProviders.useGlobalModel` | Write a model from Lithe's global custom provider list (`aiProviders.*`) into one agent's configuration (user requests only) by matching the provider/model's wire protocol against the agent's declared `presets[].wire` (`agentProviders.incompatibleProtocol` when none matches), then applying `addProvider`/`updateProvider` (with optional write-only `key`; the entry is the one under the global ID, or the retained ID and key of an explicit `previousId` rename, never inferred by endpoint), `setProviderModels` (where the CLI keeps the list of providers and the plugin declares it), `setProvider` and `setModel` through the plugin's `edit` function, and activating the model for the agent; every change is checked against the agent's read before the first is made (`agentProviders.overridden`, `agentProviders.unsupportedOperation` and the snapshot's own checks) and success is answered only once the agent reports the entry in use with the model (`agentProviders.editNotApplied`); answers `{changed, providerId, modelId, wire, protocol?, baseUrl, replaced?}` |
| `agentProviders.restore` | Put every file of any configurable agent, with or without providers, back as it was before Lithe's first change since the last restore, whether `agentProviders.apply` or `agentLibrary.apply` changed it, and forget what Core last wrote to a restored instruction file and stop the agent following the library's instructions (`unfollowed`); refused when a file changed after Lithe's last write unless `discardLaterChanges`. If a later target changes after earlier files were restored, returns `agentProviders.restoreFailed` with the remaining backup available to retry. With `skipUnresolved` the command archives unresolved baselines locally and reports the skipped IDs and actual restored count. |
| `agentProviders.activateGlobalModels` | Activate or deactivate models of one global provider (`aiProviders.*`) for one agent (`{agent, providerId, activate?, deactivate?, key?}`, user requests only), keeping them per agent in `models.json` in the library directory; activating needs an enabled provider that lists the models, deactivating works also once it is gone; where the CLI keeps the list of providers and the plugin declares `setProviderModels`, also adds or updates the CLI's entry of the provider over a wire protocol the agent has a preset for (with optional write-only `key`) and has it list the activated models that protocol reaches, with `listKeptBy: "lithe"` and the same operation declared, derive `provider.models` IDs on read and switch rather than caching them and sync an active endpoint via `updateProvider`; commit library state last and attempt guarded rollback of files and backup records on failure; activation and selection refuse overflow before writing (1024 per agent, 512 per CLI entry including a retained current model); answers `{changed}` |
| `agentProviders.showModels` | Show or hide listed models (`show`, `hide`) and the listed models as a whole (`hideBuiltin`) of an agent in Lithe's pickers (user requests only), keeping the hidden ones in `models.json` in the library directory independently per agent; when the plugin declares `setModelMenu`, also has it write the shown listed models into the CLI's own model menu, putting the switches back when it fails; answers `{changed}` |
| `agentProviders.readModelSettings` | Read an agent's model settings as one group, `{settings: {hidden, model?, effort?, speed?}}` |
| `agentProviders.applyModelSettings` | Write a group from `agentProviders.readModelSettings` back (user requests only): checks every model, effort and speed change first and changes nothing when one is refused, then makes them, replaces the hidden models and has the CLI's menu follow; an effort or speed the group gives is never replaced, one it leaves out is replaced as for `setModel`; answers `{changed, replaced?}` |
| `agentProviders.fetchModels` | List the models one provider serves (user requests only), through the plugin's declared `probe` function, which makes the request with its own HTTP client: Core checks the provider, fills in what the agent has, hands a key and headers the user typed only to the plugin with a 20-second budget and an 8 MiB answer limit, waits at most 30 seconds, and answers `{agent, result: {category, status?, code?, durationMs}, models?}` with a closed category and no text; nothing is kept |
| `agentProviders.testConnection` | Send one provider the smallest request of its protocol (user requests only) through the plugin's declared `probe` function, as `agentProviders.fetchModels` does, with a 64 KiB answer limit; answers `{agent, result: {category, status?, code?, durationMs, model?}}`, a failed connection being a result and not a refusal |
| `aiProviders.list` | List Lithe's own global model providers from `ai-providers.json` in the agent library directory, with each provider's `iconPath` when it has a saved image file |
| `aiProviders.save` | Add, update or rename one provider in Lithe's global list (user requests only), keeping `ai-providers.json` owner-only and without any secret values |
| `aiProviders.remove` | Remove one provider and its saved icon file from Lithe's global list (user requests only); the host removes its accounts' keys |
| `aiProviders.reorder` | Reorder Lithe's global provider list by the exact list of provider IDs (user requests only) |
| `aiProviders.setIcon` | Save a validated PNG, JPEG, ICO, WebP or GIF icon (at most 256 KiB, base64) in `ai-provider-icons/` for one provider in Lithe's global list, or remove it (user requests only) |
| `agentPlans.list` | List the plans the user saved, each agent's model and library switches under a name, from `plans.json` in the library directory, with the file's revision |
| `agentPlans.capture` | Keep what every configurable agent has now as a new plan or into an existing one, if the plans are still at the revision read (user requests only): only values the plugin declares and the user set, no text and no value the shared redaction rules would change; answers `{revision, plan, skipped}` |
| `agentPlans.update` | Rename a plan and replace its icon, if the plans are still at the revision read (user requests only) |
| `agentPlans.delete` | Delete a plan, if the plans are still at the revision read (user requests only) |
| `agentPlans.preview` | Answer what applying a plan would change, per agent and in the library's instruction sets, what it would skip and why, and the token `agentPlans.apply` takes |
| `agentPlans.apply` | Apply a plan as its token previewed it (user requests only), refusing and changing nothing when the agents changed since: one agent after another through `agentProviders.*` and `agentLibrary.apply` changes, backed up first, then the library's instruction switches and a sync; one failure never stops the others, and the answer reports each agent and item |
| `agentPlans.current` | Answer which plans the agents and the library are as now, and which agents could not be read to tell |
| `plugins.declarative.validate` | Validate and normalize a declarative plugin manifest |
| `plugins.ui.applyResult` | Check a backend result for a plugin view and return the whole view to draw |
| `plugins.web.open` | Register a plugin page for a web tool window |
| `plugins.web.close` | Forget a plugin page and lists its calls to cancel |
| `plugins.web.resource` | Decide how a plugin page request is served |
| `plugins.web.document` | Prepend the policy and bridge to a page document |
| `plugins.web.request` | Check one bridge message of a plugin page |
| `plugins.web.reply` | Frame the host's answer to a bridge action |
| `plugins.web.event` | Frame an event for a plugin page |
| `plugins.declarative.runPlan` | Expand a declarative plugin's run template for one workspace file |
| `plugins.declarative.discoverTests` | List a declarative plugin's workspace and file test items |
| `plugins.declarative.testPlan` | Expand a declarative plugin's test template for a workspace, file, or test case |
| `plugins.declarative.languageServerLaunchPlan` | Expand a declarative plugin's language-server, build-provider, VCS-provider, backend, or debug-adapter launch with host directories and architecture |
| `plugins.languageServers.decodeLaunch` | Bound the answer of a plugin backend that resolved a language server's launch and return the plan the host starts |
| `plugins.languageServers.stateRetention` | Choose which inactive per-workspace state directories of a plugin language server the host deletes |
| `plugins.commandInstallers.requirements` | List each `systemCommand` launch of a plugin with its commands and the installer that provides each |
| `plugins.commandInstallers.plan` | Expand one command installer for the target the user chose |
| `plugins.commandInstallers.defaultDirectory` | Read where a `toolDefault` installation puts its commands from the output of its directory probes |
| `plugins.managedRuntimes.plan` | Validate pinned dependencies and select exact platform artifacts with plugin-version-independent cache identities |
| `plugins.managedRuntimes.decodeResolution` | Validate a plugin resolver's complete partition of qualified native homes and missing dependency IDs |
| `plugins.contentProviders.decode` | Bound the answer of a plugin content provider function and return the document text |
| `plugins.searchProviders.decode` | Validate, deduplicate, and rank a plugin search provider's Search Everywhere items (API-08) |
| `debug.adapters.startArguments` | Check one debug start against a plugin's `debugAdapters[]` entry and return its DAP launch arguments |
| `debug.validateAdapterEndpoint` | Validate an IDE-to-DAP TCP endpoint and classify whether remote consent is required; performs no DNS or network I/O |
| `debug.adapters.executablePlan` | Say where to look for the program a launch debugs: the user's setting and the adapter's candidate paths |
| `debug.adapters.readAnnouncement` | Read whether one output line of a `tcpAnnounced` adapter announces its endpoint, and accept only a loopback one; reads no process output and opens no socket |
| `debug.transport.policy` | Return the default byte-stream deadlines, queue budgets and the session `initialize` deadline; creates no state |
| `debug.transport.handle` | Apply one platform event to an IDE-to-adapter byte-stream lifecycle and return the effects the platform runs next |
| `debug.transport.release` | Forget the lifecycle of a stopped byte stream once the platform dropped its handles |
| `plugins.declarative.resolveSettings` | Merge a plugin's stored global and project setting layers into effective values with their source |
| `plugins.settings.catalog` | Project enabled plugin settings pages from installed manifests |
| `plugins.settings.navigation` | Project searched settings navigation without platform policy |
| `plugins.settings.delivery` | Route committed preference effects using native ownership facts |
| `plugins.settings.sourceState` | Validate a source-editor function result and project inherited native control inputs |
| `plugins.settings.sourceEdit` | Validate explicit confirmation and derive changed source-bound values without file I/O |
| `plugins.settings.sourceReceipt` | Bind a private staged-file receipt to a confirmed source and exact byte revision |
| `plugins.declarative.settingsState` | Read complete plugin preference documents and packaged translations into Core-normalized rows, sources, and bounded native read plans |
| `plugins.declarative.settingsActionPlan` | Resolve an installed settings action and its native confirmation requirement |
| `plugins.installed.select` | Select numeric installed versions from native facts without reading paths |
| `plugins.installed.lifecycle` | Report installed plugins' enablement and plan confirming an install, enabling, disabling or uninstalling one |
| `plugins.installed.contributions` | Project the contribution catalog of installed plugins from their manifests |
| `plugins.nativeExecution.resolve` | Decide whether a plugin's native library runs in the host's process or in a helper process (internal) |
| `plugins.nativeExecution.options` | List the modes a user can choose for a plugin's native libraries (internal) |
| `plugins.declarative.editSettings` | Validate one atomic setting edit batch and return replacement text while preserving unrelated plugins and dormant values |
| `plugins.declarative.workspaceConfiguration` | Expand a language server's `workspaceConfiguration` with the merged setting values |
| `languages.matchFirstLine` | Select the first matching registered language for an extensionless document |
| `plugins.declarative.decodeGrammar` | Validate independent static editor resources |
| `plugins.editorActions.decode` | Validate independent action registration, collection or click results |
| `plugins.newItems.decode` | Validate a plugin proposal for a single file or directory under the selected folder |
| `plugins.commitActions.decode` | Read the commit message a plugin's commit action returned |
| `plugins.hostApi.describe` | Describe backend host methods and their required grants from Core's method table |
| `plugins.hostApi.authorize` | Check a method, service and current session grants using Core's capability rules; the host still checks session and resource ownership |
| `plugins.workflow` | Validate workflow requests and project native preview, input, output, progress, status and network plans |
| `plugins.editorProviders.decode` | Validate editor provider registrations and provider function results |
| `keymap.decodeImport` | Validate a normalized shortcut import against the host's action catalog |
| `keymap.planImportSources` | Plan the selected provider's declared shortcut source inputs |
| `keymap.planImportBindings` | Plan conflicts and default-key displacement for a shortcut import |
| `debug.startOrContinue` | Decide whether a combined debug shortcut starts, continues or does nothing |
| `toolchains.registry` | Revalidate complete enabled plugin manifests, `{plugins:[{manifest}]}`, into a deterministic tool-definition/provider registry; the host supplies no origin evidence. A short tool ID defined by several enabled plugins belongs to none of them: none of those definitions is registered, the rest register as usual, and `conflicts: [{tool, pluginIDs}]` (sorted by tool, `pluginIDs` sorted) reports each contested tool. The registry also returns `identities`, in request order, with `{ id, displayName, version, hasManagedRuntimes }` from these same validated manifests. A repeated plugin ID rejects the batch. No native host capability claim |
| `toolchains.decodeReply` | Validate an inert toolchain query/reply pair against bound provider identity, generation, declared tools and host-native filesystem evidence; no transport or native I/O |
| `toolchains.failureReply` | Build the JSON-RPC error reply for a query that missed its deadline or found no backend, so the host passes it to `toolchains.decodeReply` like a provider's own error; cancellation has none |
| `toolchains.resolvePins` | Validate a captured local document and find the nearest ancestor directory pin, retaining dormant and legacy entries without probing or writing |
| `toolchains.editPins` | Apply one bounded batch of directory pin edits to a captured local document without writing native files |
| `toolchains.catalogState` | Validate machine-wide SDK registrations and optional workspace project-code trust without a project |
| `toolchains.editCatalog` | Merge confirmed machine-wide SDK registrations, defaults, explicit workspace project-code trust and trusted location changes |
| `toolchains.pinStoragePlan` | Declare bounded workspace-native pin and ignore sources |
| `toolchains.decodePinDocument` | Validate a complete native source or supply the absent-source default |
| `toolchains.editPinSources` | Plan deterministic pin and Git ignore source edits without native I/O |
| `toolchains.resolveConsumerPreferences` | Validate an inert consumer preference document and resolve one tool's explicit Run, consumer, directory or workspace choice while keeping workspace/consumer inheritance symbolic; no native files or launch authority |
| `toolchains.editConsumerPreferences` | Edit or reset one exact consumer/directory tool preference; return the document and effective input without native writes |
| `toolchains.resolve` | Resolve the fixed/project/global/automatic layers from one generation-bound snapshot, retaining nearest project candidates, unmet requirements, unavailable providers with their cause, conflicts and terminal fixed-value failures |
| `toolchains.resolveRemote` | Resolve declared login environment and PATH installations on the bound workspace host, with version probes run on that host |
| `toolchains.checkVersion` | Match captured output with an enabled plugin definition's version expression and compare generic numeric components with an optional minimum; never starts a probe |
| `toolchains.discoveryPlan` | Return platform-filtered definition-owned scan declarations, layouts, probes, PATH entries, login-shell home variables, project-file candidates and budgets; never scans native directories |
| `toolchains.candidates` | List one tool's root project-file candidates, login-shell homes (declared `environment` variables and, from the optional `commandHomes`, declared commands found on the PATH) and host-scanned installations with checked executables, versions or skip reasons, and the automatic-layer choice; never starts a probe. A shell home that checks out is also an `installations` entry with provider `host:shell`, once per canonical home, so a picker can offer every home the resolver may run; `selected` remains the automatic layer's own choice |
| `toolchains.instantiateLaunch` | Expand an enabled tool definition's `launch` template for a selected executable, entry, runtime arguments and arguments; a part the template cannot carry is `plugin.toolchain.launchMismatch`; performs no I/O |
| `toolchains.settingsView` | Project the settings list of every enabled tool from host-held facts: classify each resolver reason as `error`, `warning` or `ok`, filter by text and by problems, pins or pending edits, group by definition category (plugin-only runtimes last), plugin or nothing, apply default and user folding, and return rows, the first issues and counts; performs no resolution or I/O |
| `toolchains.executableLayoutHome` | Name the installation root a native executable path belongs to under a tool definition's declared executable layouts, with the path syntax and case rules of the platform the host observed; reads no file |
| `run.decodeApplication` | Validate application picker targets or normalize tool arguments and temporary files for an installed plugin. |
| `run.decodeStart` | Validate a plugin backend's `lithe/host/run/start` params against its manifest and the workspace, and return the normalized start with temporary-file paths substituted |
| `debug.decodeBackendConfiguration` | Validate a plugin backend's `lithe/host/debug/start` params against its manifest and return the qualified adapter, request, label and configuration |
| `outputLinks.match` | Find the links plugin `outputLinkMatchers` declare in Run or Test console lines, as UTF-16 ranges with candidate paths or a backend function to resolve them, and the web addresses the lines print, as `url` links the host opens in the browser |
| `outputLinks.decodeResolution` | Check a matcher's `resolve` function reply and return the 1-based file location to open, or `null` |
| `build.detect` | Find every build-system instance the enabled plugins declare in a workspace, with models that need no process |
| `build.localizeOptions` | Return the enabled build plugins' manifests with their option text in the interface language, naming the translation files to read first |
| `build.projectOptions` | Validate a native team's persisted Build options |
| `build.resolveStoredOptions` | Merge checked team and machine-local Build preferences without I/O |
| `build.resolveStoredInstanceOptions` | Resolve the accepted stored options for one declared build system and workspace-relative root without I/O |
| `build.editStoredOption` | Edit one declared option in a machine-local Build document without I/O |
| `build.editIgnoredPaths` | Replace or remove the machine-local ignored paths of build detection without I/O |
| `build.editLinkedRoots` | Add or remove a manually linked workspace-relative build root in the machine-local Build preferences without I/O |
| `build.relocateLinkedRoots` | Rewrite machine-local linked workspace-relative build roots after a directory rename or move without I/O |
| `build.invocationPlan` | List a build system's executable candidates, runtime dependencies, and version probe for one platform |
| `build.checkToolVersion` | Decide whether a build tool's or runtime's version output meets the declared minimum |
| `build.resolveOptions` | Check stored build options against the declaration and return effective values, choices, and the fingerprint |
| `build.modelPlan` | Expand the command that prints a command-sourced build model, or the request a build provider answers |
| `build.taskPlan` | Expand one declared or model task for a workspace, project, or target |
| `build.runConfigurationPlan` | Expand a saved configuration of a declared run configuration type into an argv plan |
| `build.beforeLaunchTaskPlan` | Expand a plugin task step of a Before Launch list into an argv plan |
| `build.testPlan` | Plan a test run for a scope, suite, or case and say where its reports will be |
| `build.prepareDebugPlan` | Plan same-plugin native debug preparation |
| `build.decodeDebugPreparation` | Validate an existing instance-contained native debug program and bounded process facts |
| `build.resolveModelInputs` | Validate enabled producer facts and project a bounded public model snapshot for a declared consumer |
| `build.configurationPlan` | Plan a read of the provider's non-sensitive native configuration |
| `build.configurationEditPlan` | Plans format-independent provider editing into private host staging |
| `build.decodeConfigurationEdit` | Validates the receipt without native document bytes |
| `build.decodeConfiguration` | Validate native source identities, raw/effective values and XML bindings |
| `build.prepareRunPlan` | Plan Provider-owned application/service/task preparation from a model target |
| `build.decodeRunPreparation` | Validate portable launch data before the native Run host starts a process |
| `build.testDiscoveryPlan` | Plan opt-in command or Provider test discovery for an instance |
| `build.decodeTestDiscovery` | Validate, deduplicate and order discovered test selectors |
| `build.runEntrypointCandidates` | Order detected providers enclosing a source file for Run or Debug |
| `build.runEntrypointsPlan` | Plan a Provider request for the run entrypoints of one source file (`buildProviders` 1) |
| `build.decodeRunEntrypoints` | Validate and deduplicate the run entrypoints a Provider named |
| `build.dependencyPlan` | Expand the command that prints a project's dependency tree, or the request a build provider answers |
| `build.decodeModel` | Decode model output or a provider result into projects, targets, tasks, content roots, option values, and run entries |
| `build.decodeInlineTestResults` | Decode an inline `litheTestResults` version 0 report from an independent test runner. Returns the same results envelope and workspace-relative locations as provider reports. |
| `build.decodeTestResults` | Decode a test run's reports and output into per-case results and a summary |
| `build.decodeDiagnostics` | Decode build output into workspace file diagnostics |
| `build.decodeDependencies` | Decode dependency output or a provider result into one project's bounded tree |
| `build.syncFingerprint` | Digest the files a build model depends on, to tell whether it is stale |
| `build.modelTree` | Nest a decoded model's projects by parent and file each one's tasks, dependencies and targets for a tool window |
| `build.resolveTestRunOutcome` | Reduce a test run's termination, selected scope and decoded summary to one tool-neutral verdict |
| `build.mergeTestOutcomes` | Merge a run's test result ids into the stored history inside the host-stated id/prefix scope |
| `vcs.detectRoots` | Find the VCS roots of a workspace from static markers, with registered providers, ambiguous directories, and applied mappings |
| `vcs.ownerOf` | Assign workspace paths to the detected root that owns each |
| `vcs.decodeReply` | Validate a VCS provider's reply and return the normalized result |
| `project.generatorCatalog` | List the project generators with providers and optional packaged labels (`language`, per-plugin `localizations`) |
| `project.generatorForm` | Evaluate a generator's defaults, visibility, problems, requirements and version-filtered option lists. An optional `choices` snapshot is validated for the form and generation plan |
| `project.generationPlan` | Expand a filled-in form into the files, commands, and archive downloads that create a project |
| `project.checkName` | Check that a name can be a new project's directory name |
| `project.extractArchive` | Extract a downloaded project archive into the staging directory, refusing unsafe entries |
| `plugins.marketplace.validateIndex` | Validate a marketplace index and report each plugin's availability for one platform |
| `plugins.marketplace.resolveSource` | Resolve a user-entered marketplace source to the index and companion recommendations URLs to fetch |
| `plugins.marketplace.selectDelta` | Select an exact-base delta from a marketplace companion |
| `plugins.marketplace.applyDelta` | Rebuild a marketplace ZIP in caller-owned private staging |
| `plugins.marketplace.installReview` | List a package's permissions and programs, and those not yet approved |
| `plugins.marketplace.selectRemoteVariant` | Select the compatible target archive for the approved installed release |
| `plugins.marketplace.planRemoteDeployment` | Identify a deployment and select the process files from a verified inventory |
| `plugins.marketplace.verifyRemoteVariant` | Validate a downloaded variant against the installed manifest and program approvals |
| `plugins.marketplace.recommendForWorkspace` | Match sampled workspace files against marketplace recommendation catalogs and indexes |
| `workspace.snapshot` | Enumerate visible workspace nodes and relative file paths; `nestedWorktrees` lists linked worktrees checked out inside their own repository, which are left out of the tree, files, and search index; hidden folders, Core's own and the ones enabled plugins declare through `workspace.configureVisibility`, are skipped without being read; `includeTree: false` returns only `files` and a childless `root`; `files` (and the tree, when included) keep the lowercase traversal order that bounded consumers such as Windows Quick Open rely on, not the natural display order of `workspace.listDirectories` |
| `workspace.releaseIndexing` | Retire a policy and clear index/cache data at project close; accepts `root`, optional `ownerId`, and that owner's last observed `revision`, returns `released`; an old close must not retire a new generation |
| `workspace.configureIndexing` | Install a process-local, canonical-root indexing policy before workspace consumers run; returns a monotonic revision, effective directory reasons and Git failure state; see `rust/fixtures/workspace/indexing-policy-v1.json` |
| `workspace.refreshIndexing` | Refresh external Git decisions for a live `root`, `ownerId`, `revision` lease without changing preferences or release tokens; returns lazy `IndexingStatus` |
| `workspace.filterChanges` | Filter an array of workspace-relative paths, or `{ paths, hiddenFilePatterns }` whose `!` entries turn default exclusions off, against Core's default hidden folders and patterns, including the folders enabled plugins declare; preserve order, spelling, and the empty root path. Native event loss bypasses filtering. Hosts relativize to the most specific explicit watch root and retain explicitly watched files |
| `workspace.findFiles` | Bounded plugin disk file-name search with a query-bound cursor (API-08) |
| `workspace.findText` | Bounded plugin disk text search, without dirty buffers (API-08) |
| `workspace.watchPlan` | Validate a local watch target before native registration (API-07) |
| `workspace.watchEvents` | Filter and bound one native root-relative event batch (API-07) |
| `workspace.readDirectory` | Return one bounded no-follow disk directory page for API-06; see Workspace disk reads below |
| `workspace.stat` | Stat a workspace leaf without following it or any ancestor link (API-06) |
| `workspace.readFile` | Read at most 128 KiB of regular-file disk bytes without following links (API-06) |
| `workspace.listDirectories` | Return one visible level of children for each requested workspace-relative directory (`""` is the root); missing, hidden, external/cyclic symlink, or nested-worktree paths are omitted; workspace-internal aliases are browsable and each listing reports `linked: true` when reached through an alias, and each listing reports the nested worktrees it left out. Child directories have `children: []` only when a shallow probe proves them visibly empty; otherwise children remain omitted (unloaded), with no recursive tree allocation. With `deferEmptyCheck: true`, every child directory is returned unloaded and its empty state is resolved when the host requests its own listing. Children list directories first, then names in IDEA's natural file-name order (digit runs compare by value, case-insensitive, `-` next to `_`; fixture `rust/fixtures/workspace/file-name-order-v1.json`) |
| `workspace.pluginFile` | Access a plugin-authorized resource in the bound remote workspace. The desktop verifies the caller’s grant and root ID before dispatch. Accepts `{rootID,generation,attachment?,path,operation}` with a workspace-relative POSIX path. Operations include `{kind:"readDirectory",cursor?,limit?}`, `{kind:"stat"}`, and `{kind:"readFile",maximumBytes?}`. The `{kind:"watch"}` preflight checks visibility and file type and returns `{path,directory}`. The desktop owns the subscription. Searches require the root (`path:""`) and use `{kind:"findFiles",query,fileMask?,cursor?,limit?}` or `{kind:"findText",pattern,fileMask?,caseSensitive?,wholeWords?,regularExpression?,cursor?,limit?}`. Search cursors bind the query, root, generation, attachment and remote workspace. See the [plugin file results](../../shared/plugins/contract/v1/README.md#public-document-file-and-window-methods). Only internal editor navigation uses `{kind:"openDocument",maximumBytes}`, which also accepts an absolute path inside the bound root. |
| `workspace.pluginWatchChanges` | Project one batch of host watch paths into an authorized plugin subscription. Accepts `{rootID,hostRoot,path,directory,recursive,hostPaths,requiresRescan}` and returns `null` or `{rootID,changedPaths,requiresRescan}`. The desktop owns the subscription and supplies its captured remote root. The operation does no I/O |
| `workspace.readConfiguration` | Read a scoped project settings source on the workspace host. Accepts `{path,maximumBytes}` and returns `{text}` with the UTF-8 source or `null` for a missing source in an accessible workspace. Unavailable workspaces, invalid sources and oversized files return errors |
| `workspace.readPluginSettings` | Read the bound remote workspace's `.lithe/plugin-settings.json`. Accepts `{}` and returns `{path,text,baseline:{workspaceIdentity,baseSha256}}`; missing content and its digest are null. The desktop retains the baseline privately. |
| `workspace.publishPluginSettings` | Publish the Core-planned plugin preferences. Accepts `{baseline,content}` with the original read baseline and replacement UTF-8 text or null to remove the file. Returns `{committed}` (false for an unchanged source). A different host directory or changed digest returns `process_failed` with `remoteCode: "CONFLICT"` in the JSON error details. This desktop command requires the same bound remote attachment. |
| `workspace.nativeSettings` | Inspect sources, stage output, or publish changed slots on the bound remote host. Accepts `{kind:"inspect",targets}`, `{kind:"stage",directoryId,baselines}`, or `{kind:"publish",directoryId,replacements}`. Core supplies the bound workspace root and returns the remote transaction result. Original and staged file bytes stay on the host. See [source-backed settings editors](../../shared/plugins/contract/v1/README.md#source-backed-settings-editors) |
| `workspace.orderEntries` | Order natively enumerated directory siblings |
| `workspace.projectTree.rows` | Say which loaded project tree nodes show as rows, keep the selection on a row that shows, and find the row the top of the view was on, without reading the disk (from `lithe-project-tree`) |
| `workspace.rowSelection.reduce` | Apply one plain, Cmd/Ctrl or Shift click, or the end of a batch, to the multi-selection of rows of workspace paths and return what a batch acts on (from `lithe-row-selection`) |
| `workspace.rankNames` | Pure ranking of candidate names that the platform enumerates itself (`{ query, candidates: [{ name, path?, container? }], context: { openPaths, recentPaths }, limitPerTier?, qualifiedSymbols? }`). Use it only for lists Core cannot index: Windows remote/WSL roots, symbol lists, navigator lists. Roots Core indexes go through `workspace.searchEverywhere`, so an inventory is never sent back to Core. When `qualifiedSymbols` is `true` and `query` is qualified (`Class.member`, `Class#member`, `ns::member`), matches `member` against `name` and `qualifier` against `container` or `path`. Returns `matches: [{ index, degree, tier, nameMatchRanges }]` ordered by degree, open/recent tier, recency, then file-name order (fixture `rust/fixtures/search/rank-names-v1.json`) |
| `workspace.symbolQuery` | Split a symbol search query (`{ query }`) into `{ query, qualifier?, member }`, separating `Class.member`, `Class#member`, and `ns::member` at the last separator so hosts can ask LSP `workspace/symbol` for `member` and rank with the full `query` |
| `workspace.planDuplicate` | Name the copy of one project item next to its source (`foo.txt` → `foo copy.txt`, then `foo copy 2.txt`) from the sibling names the host has seen to exist |
| `workspace.planPaste` | Name pasted project items in one destination directory: a free name is kept, a taken one gets the copy suffix, and earlier items of the same paste count as taken |
| `workspace.createEntry` | Create one file, directory or symbolic link below a workspace root without replacing anything |
| `workspace.renameEntry` | Rename one entry to a new path of the same root without replacing anything; a link is renamed as a link |
| `workspace.copyEntry` | Copy one entry, a directory with everything in it, to a new path of the same root without replacing anything; links stay links |
| `workspace.resolveEntry` | Name one existing entry below a workspace root without following it |
| `workspace.reduceDirectoryAction` | Apply role, custom type, color override, exclusion, clear mark or cancel exclusion to a root's persisted directory rules and return the complete state to persist |
| `workspace.relocateDirectoryRules` | Move (or drop, after a delete) the directory rule keys of a renamed, moved or deleted subtree, optionally into another workspace root's rules |
| `workspace.resolveDirectoryPresentation` | Resolve deterministic per-path presentation (icon, color, background tint, tag, source, exclusion) and manual indexing exclusions across user rules, shared rules, plugin-contributed types and marks, glob matches and Git ignores |
| `workspace.repositories` | Discover deterministic Git repository roots for an opened workspace |
| `workspace.recentProjects.reduce` | Apply one history mutation or compute a recent project filter projection |
| `workspace.searchIndex.warm` | Build or reuses the workspace search index |
| `workspace.searchIndex.update` | Apply changed paths to the search index |
| `workspace.searchIndex.invalidate` | Drop a workspace's cached search index |
| `search.actions` | Match host-localized action text without workspace I/O (from `lithe-core-rules`) |
| `workspace.search` | Search visible file names and decoded text; optional content-only project pages |
| `workspace.searchPreferences` | Resolve and validate search/replacement file budgets |
| `workspace.searchPresentation` | Group loaded result paths and return loaded counts |
| `workspace.searchEverywhere` | Search file paths, contents, and symbols |
| `workspace.replacePreview` | Return deterministic replacement lines and complete replacement text |
| `workspace.replaceText` | Plan replacement against a host-captured text snapshot without writing |
| `workspace.searchTextBatch` | Search provider-captured text snapshots using workspace matching rules |
| `file.read` | Read a text file using a workspace-relative path; optional `encoding`, see [File encodings](#file-encodings) |
| `file.write` | Write a text file using a workspace-relative path; optional `encoding` and `bom` |
| `text.decode` | Decode `{ bytes }` (standard base64 of bytes the host read) like `file.read`, optional `encoding`; returns `{ text, encoding, hasBom, lossy, identity }` with the same 64 MiB, plain-text and detection rules |
| `text.encode` | Encode `{ text }` like `file.write`, optional `encoding` and `bom`; returns `{ bytes, encoding, hasBom, identity }` with `bytes` in standard base64. Nothing is written, and an unmappable character fails with `encoding_unmappable` as `file.write` does |
| `document.lifecycle` | Reduce a shared document save, external-change, or conflict event without reading text or disk |
| `document.classifyText` | Classify decoded Unicode text independently of its filename |
| `document.planSaveBatch` | Select the open documents a Save All or save-before-launch batch writes |
| `document.reduceSaveBatch` | Reduce save batch member outcomes and live documents into one batch status |
| `history.record` | Store a versioned text snapshot and metadata |
| `history.entries` | List valid history entries for one file or a workspace |
| `history.content` | Read a stored history snapshot by relative storage path |
| `history.relocate` | Move retained history for a file or directory subtree after a rename or move |
| `history.planEvent` | Plan which snapshots an editing event (save, auto-save, restore, manual, discarded unsaved text, external change, before rename, before batch replace) records and under which reason |
| `history.rename` | Set or clear a user-visible label on a history entry |
| `history.delete` | Delete one history entry and its snapshot |
| `history.ignorePreview` | Validate local history ignore rules and report which rule skips a sample path |
| `history.usage` | Report one project's allocated history size and the storage cap |
| `history.clear` | Delete every snapshot of one project's history |
| `history.snapshotBatch` | Snapshot, as one batch, the files a Git update, checkout, reset, rollback or a deletion may overwrite or remove |
| `history.directoryEvents` | List a directory's history as change events, grouping each batch, and report which files no longer exist |
| `diff.compareTexts` | Compare two host-supplied texts line by line into paired side-by-side rows and unified lines |
| `diff.compareSelection` | Compare two host-supplied texts under LF-only line splitting, filter the diff to a 1-based line selection in `newText`, and return a minimal local-EOL restore edit plan |
| `diff.mergeLayout` | Lay out a conflicted text against both merge sides: conflict blocks, side-to-result fragments, changes against the ancestor and automatic resolutions |
| `execution.resolveEnvironment` | Merge native `inherited` string values and `overrides` into `{ environment }`; string overrides win. Core names no tool: a tool's runtime-home variable reaches a launch through the selected toolchain installation (`toolchains.*`), which the host applies before this merge, or as a literal override from the plugin that owns the toolchain. A structured `{ toolchain, property }` value the host could not resolve to text has no defined value and contributes nothing. `caseInsensitive: true` canonicalizes Windows keys to uppercase |
| `execution.resolveSearchPath` | Preserve existing path precedence, sort platform candidates by priority and identity, and deduplicate using the requested case policy |
| `processLifecycle.resolve` | Decide how each process or resource of one Lithe instance ends |
| `processLifecycle.inventory` | Group a process snapshot of one Lithe instance into terminals, Agent tasks and background services |
| `processLifecycle.settle` | Turn confirmation answers into what ends, what is kept and the updated settings |
| `processMemory.summarize` | Sum a process table's memory, compressed memory, graphics memory and processor and graphics use by part of one Lithe instance: the host, language servers, plugin services, system helpers and other child processes |
| `process.listeningPorts` | Filter, normalize, deduplicate, and format listening TCP ports for one run process tree |
| `markdown.render` | Renders and sanitizes shared Markdown |
| `markdown.editPlan` | Plan Markdown formatting and slash insertions for an editable source window |
| `markdown.outline` | Outlines the headings of shared Markdown as a document-symbol tree |
| `markdown.resolveReference` | Decides what a link or an image of a rendered Markdown document points at |
| `htmlPreview.site` | Names the folder an HTML file is previewed from and the file's address in it |
| `htmlPreview.resolveRequest` | Decides what one request of an HTML preview serves |
| `keymap.parseContext` | Compile a bounded boolean shortcut context (from `lithe-core-rules`) |
| `keymap.evaluateContext` | Evaluate a precompiled shortcut context (from `lithe-core-rules`) |
| `keymap.analyzeConflicts` | Find conflicts among the final layered shortcut bindings (from `lithe-core-rules`) |
| `keymap.modifierGestureStep` | Advance the double-Shift gesture recognizer by one event. The rule itself lives in `lithe-core-rules` so the Windows frontend can run it synchronously |
| `editor.workbenchState.reduce` | Apply one editor-group state transition: open, close, move, pin, preview, merge or normalize. The rule lives in `lithe-core-rules` so the Windows frontend can run it synchronously inside store updates |
| `editor.groupLayout.reduce` | Apply one transition to the editor groups and the tree that divides the editor area among them: a workbench state action, opening a tab, dropping a dragged tab or removing empty groups (from `lithe-editor-layout`) |
| `editor.groupLayout.dropTargets` | Say which places of each editor group accept a dragged tab (from `lithe-editor-layout`) |
| `workspace.classifyVisibility` | Classify a batch of workspace-relative paths as hidden or visible. The rule lives in `lithe-core-rules` so the Windows frontend can run it synchronously |
| `workspace.visibilityDefaults` | Return the default hidden-path lists, Core's own and the folders enabled plugins declare (from `lithe-core-rules`) |
| `workspace.configureVisibility` | Replace the folder names enabled plugins declare as hidden (build systems' `layout.hiddenDirectoryNames`, VCS providers' directory markers) and return them with the rejected manifests |
| `workbench.preferences.resolve` | Resolve Git Log, terminal and Agent settings, defaults and bounds (from `lithe-core-rules`) |
| `workbench.chromeLayout.reduce` | Apply one transition to the rearrangeable workbench chrome: stripe, title bar and status bar button placement, hidden stripe buttons and open tool panels (from `lithe-core-rules`) |
| `workbench.notifications.reduceReadState` | Apply one notification arrival or mark a window's history read; return bounded unread identities and the ready-to-render count (from `lithe-core-rules`) |
| `workbench.workspaceSession.normalize` | Deduplicate and bound a window's open project list and resolve its active project tab (from `lithe-core-rules`) |
| `workbench.workspaceSession.planRestore` | Decide which saved project tabs to reopen at startup after checking launch overrides and existing directories (from `lithe-core-rules`) |
| `terminal.authorizeProvider` | Recheck a selected installed row and current per-load grants (internal) |
| `terminal.resolveProvider` | Select a complete terminal provider variant before authorization (internal) |
| `terminal.parseLinkTarget` | Resolve terminal link candidates into file or external targets |
| `outputStyle.decode` | Decode one chunk of console output with ANSI escapes into plain lines and styled ranges, carrying the console's state to the next chunk; bytes are decoded line by line with the encoding each line is valid in |
| `outputEncoding.resolve` | List the encodings an output encoding policy tries, in order, and every encoding a setting may choose |
| `debug.createSession` | Create a transport-neutral DAP session and return its initialize frame |
| `debug.launch` | Queue a launch or attach request, including during initialization |
| `debug.steppingFilters` | Return adapter defaults or normalize portable stepping filters |
| `debug.relocateBreakpoints` | Move source breakpoints across one exact UTF-16 editor replacement |
| `debug.planVariablePage` | Plan the first bounded `variables` page of one scope or structured variable from its reported counts |
| `debug.reduceVariablePage` | Merge one returned variable page into its cursor and decide whether the container is exhausted |
| `debug.planDisassemblyWindow` | Plan the first `disassemble` request of the window around the instruction pointer or one listed edge |
| `debug.reduceDisassemblyPage` | Reduce one `disassemble` reply to the next bounded recovery request, a deduplicated page, or the adapter's failure |
| `debug.setBreakpoints` | Replace and deterministically order one source's DAP breakpoints |
| `debug.setExceptionBreakpoints` | Replace and deterministically order one session's exception filters |
| `debug.setFunctionBreakpoints` | Replace and deterministically order one session's named function breakpoints |
| `debug.setInstructionBreakpoints` | Replace and deterministically order one session's machine-instruction breakpoints |
| `debug.dataBreakpointInfo` | Resolve an adapter-owned data breakpoint identity for a paused variable or field |
| `debug.setDataBreakpoints` | Replace and deterministically order one session's resolved data breakpoints |
| `debug.setBreakpointsMuted` | Mute or unmutes every breakpoint of one debug session |
| `debug.planMemoryWindow` | Place the memory view's readMemory window at an address |
| `debug.locateMemoryWindow` | Find the byte read at in one readMemory reply |
| `debug.setVariable` | Replace one visible variable value in its adapter-owned parent container |
| `debug.cancelOperation` | Cancel or time out one pending operation and ignore its late response |
| `debug.execute` | Submit continue, pause, next, step-in, or step-out control |
| `debug.inspect` | Request normalized threads, frames, scopes, variables, or evaluation |
| `debug.receive` | Reduce base64-encoded bytes received from a platform-owned DAP transport |
| `debug.runInTerminalResponse` | Complete one adapter-requested native terminal launch |
| `debug.startDebuggingResponse` | Complete one adapter-requested child session start |
| `debug.disconnect` | Begin the DAP disconnect handshake without closing the native transport |
| `debug.destroySession` | Remove a session and its whole child tree after the platform closes its native transport; the response lists `destroyedChildSessionIds` (leaves first) whose transports the platform must also close |
| `lsp.applyTextEdits` | Apply LSP UTF-16 text edits with range validation |
| `lsp.planWorkspaceEdit` | Validate language-server workspace edit targets against the workspace and open documents, and order the commit |
| `lsp.documentIdentity` | Resolve a diagnostic URI or path strictly inside its workspace |
| `lsp.classifyNavigationTarget` | Classify a language-server jump target as workspace, external read-only or rejected |
| `lsp.declarationOrUsages` | Decide whether a go-to-declaration gesture opens the declaration or shows its usages |
| `lsp.implementationOrDeclaration` | Decide whether a go-to-implementation gesture shows the implementations or falls back to the declaration |
| `editor.canApplyLineEdit` | Check whether a shortcut would apply on a bounded line window |
| `editor.lineEdit` | Apply a deterministic line-level text transform and return the replacement plus selection to restore |
| `editor.copyReferenceLocation` | Format a one-based line reference from normalized document symbols; fall back to a file path when no containing symbol exists |
| `editor.find` | Find text or plans bounded replacements in a borrowed document |
| `editor.renderDocComment` | Parse one confirmed documentation comment slice (Javadoc-HTML, Markdown-HTML, or HTML) into bounded native document IR |
| `editor.renderHoverDoc` | Parse one hover payload (`plaintext` or Markdown with embedded HTML) into bounded native document IR |
| `editor.preferences.resolve` | Resolve persisted editor presentation preferences |
| `editor.folding.defaultCollapsed` | Pick the server folding ranges a newly opened document collapses by default, from range kinds and the document symbol tree |
| `editor.tabLimit.resolve` | Resolve the stored file tab limit and closing policy to their effective values and defaults |
| `editor.tabLimit.plan` | Pick the documents to close so the open file tabs fit the tab limit |
| `editor.fileTypeMappings.normalize` | Validate and normalize global and project file type mappings alongside built-in mappings |
| `editor.fileTypeMappings.resolve` | Resolve the mapped language identifier for one file path across project, global, and built-in rules |
| `editor.rainbowBrackets` | Match bounded structural bracket tokens and assign their nesting depths |
| `editor.rainbowVariables` | Assign stable palette values to bounded variable tokens |
| `editor.recent.reduce` | Reduce and queries bounded recent-file history |
| `editor.recovery.decide` | Decide how a native checkpoint should recover |
| `keymap.schemes.reduce` | Reduce named shortcut schemes (from `lithe-core-rules`) |
| `keymap.workbenchActions` | Query navigation/debug defaults, IntelliJ action identities and session-dependent debug controls |
| `editor.planTextEdits` | Validate and order a plugin document edit batch into UTF-16 offsets with the document's line ending |
| `editor.parseNavigationInput` | Parse a bounded line or line:column input into zero-based editor coordinates |
| `editor.navigationHistory.reduce` | Reduce one bounded back/forward navigation history event and return the next state plus the location to open |
| `network.proxyPolicy` | Normalize the stored proxy settings into the policy a network stack must apply (mode, server, credentials, exclusion rules) |
| `lsp.plainSnippet` | Convert LSP snippet insert text into plain editor text |
| `lsp.builtinCompletions` | Return lightweight current-file identifier completions |
| `lsp.builtinHover` | Return lightweight current-symbol hover text |
| `lsp.builtinNavigation` | Return lightweight current-file definition/reference locations |
| `lsp.mergeCompletions` | Choose which candidates survive when several prioritized providers complete at one position |
| `lsp.activationPolicy` | Decide whether a language server may start automatically after failures, using a platform monotonic clock |
| `lsp.problems.query` | Filter, order, and group Problems tool-window diagnostics, count them by severity, and lay the tree rows out |
| `lsp.references.query` | Group Find Usages locations by file and lay out the References tool window's visible rows, selection, and previous/next usages |
| `lsp.references.lines` | Show the lines of References tool-window usages with highlighted usage ranges, as search results show theirs |
| `lsp.startServer` | Start one Rust-owned process/session and begin initialization |
| `lsp.stopServer` | Gracefully shut down a session with an optional bounded terminal wait and return `{ state, disposable }` |
| `lsp.updateWorkspaceConfiguration` | Replace the plugin configuration a running plugin-owned session answers `workspace/configuration` with, and announce it |
| `lsp.documentUri` | Convert a native absolute path into a canonical file URI |
| `lsp.documentPath` | Resolve `file:` URIs into the native paths a platform host opens |
| `lsp.syncDocument` | Open a document or apply a full-text or incremental `didChange` with monotonic versions |
| `lsp.saveDocument` | Report a confirmed disk save with its exact saved text, honoring server save options |
| `lsp.workspaceFilesChanged` | Publish normalized created, changed, or deleted workspace files to one session |
| `lsp.closeDocument` | Close a document and clear its diagnostics |
| `lsp.request` | Submit a typed semantic request and return an opaque operation ID |
| `lsp.buildRequest` | Forward one planned `lithe/build/*` request to a session that negotiated the build-provider protocol |
| `lsp.vcsRequest` | Send one VCS operation, planned by Core, to a session that negotiated the VCS-provider protocol |
| `lsp.toolchainRequest` | Send one `toolchains/query` to a plugin backend that negotiated the provider |
| `lsp.keymapImportRequest` | Send one shortcut import request to a negotiated plugin provider |
| `lsp.functionRequest` | Invoke one registered plugin function on a session its plugin started |
| `lsp.functionProvider` | Select a registered function provider strictly inside one workspace |
| `lsp.configureFunctionRelay` | Replace the enabled plugins and live workspace contexts Core's plugin-to-plugin function relay and channels check requests against |
| `lsp.hostResponse` | Answer one host-service request a plugin backend sent |
| `lsp.applyEditResponse` | Answer one server-initiated `workspace/applyEdit` request with whether the host applied it |
| `lsp.hostNotify` | Send one host notification to a plugin backend that negotiated it |
| `lsp.pluginServerRequest` | Send one request of a plugin backend to the plugin's own language server, under the plugin's declared session policy |
| `lsp.pluginServerNotify` | Send one notification of a plugin backend to the plugin's own language server |
| `lsp.cancelOperation` | Cancel one pending semantic operation |
| `lsp.pollEvents` | Drain ordered typed lifecycle/feature/diagnostic/result/log events |
| `lsp.setDetailedDiagnostics` | Toggle upstream verbose trace for one session |
| `lsp.waitEvents` | Block until queued events exist or a timeout elapses, then drain them |
| `lsp.destroyServer` | Dispose of a terminal session, flush buffered stderr, atomically remove it, and return `{ destroyed, state, events }` |
| `runConfig.inspect` | Inspect `.lithe` run documents, versions, and staleness without writing files |
| `runConfig.projectToolchain` | Read saved project tool paths for one Provider root, with the nearest path override |
| `runConfig.generate` | Regenerate the provider run configurations |
| `runConfig.argumentText` | Format a batch of exact argument vectors as reversible editor text |
| `runConfig.resolve` | Merge generated, project, and local layers and return diagnostics |
| `runConfig.selectContextConfiguration` | Choose a matching effective configuration for a provider-supplied source and entry identity |
| `runConfig.decideTitleAction` | Decide what a press on the title bar's Run or Debug button does |
| `runConfig.updateOptions` | Apply typed option edits and return the file changes of the edited layer |
| `runConfig.updateToolPreferences` | Replace only generic preferences in the local layer, preserving legacy defaults and unrelated metadata |
| `runConfig.saveEditorChanges` | Prepare the file changes of the local and optional project layers for one editor save |
| `runConfig.createUserConfiguration` | Validate a typed user configuration and return the file changes that save it |
| `runConfig.configurationTypes` | List the run configuration types a user can create, built-in and plugin-declared, with the availability of a kind this platform cannot run |
| `runConfig.editorForm` | Describe the editor fields and current values of a built-in or plugin-declared run configuration |
| `runConfig.saveConfiguration` | Validate an editor form's values and return field errors or the file changes that save it |
| `runConfig.deleteConfiguration` | Return the file changes that delete a saved user configuration |
| `runConfig.copyConfiguration` | Return the file changes that save a copy of any configuration under a new name |
| `runConfig.arrange` | Return the file changes that move configurations between folders and save the list order |
| `runConfig.beforeLaunch` | Expand the process runs and plugin tasks a configuration starts first, and say whether the user must confirm them |
| `runConfig.checkBeforeLaunchTask` | Check the values of a plugin task step being added or edited and return the step for the `beforeLaunch` editor value |
| `runConfig.beforeLaunchField` | Return the `beforeLaunch` editor field of a saved configuration for an editor that does not use `runConfig.editorForm` |
| `runConfig.createLaunchPlan` | Project one effective configuration into a platform-neutral Run or Debug plan |
| `runConfig.providerLaunchInputs` | Resolve user choices for a provider-owned launch |
| `git.status` | Resolve the repository, current branch, and working-tree changes |
| `git.untrackedDirectory` | List one level of a summarized untracked directory: its files and subdirectory summaries |
| `git.commitState` | Read exact HEAD, symbolic branch and index preconditions for a workspace commit |
| `git.workspaceCommitPrepare` | Build a reviewed multi-repository plan |
| `git.workspaceCommitStep` | Execute one guarded workspace commit/push |
| `git.classifyMetadataChanges` | Classify a bounded page of coalesced watcher paths without filesystem access |
| `git.classifyMetadataEffects` | Classify what observed Git metadata paths can change, without filesystem access |
| `git.classifyWorkspacePaths` | Classify what watched workspace paths can change, without filesystem access |
| `git.watchContext` | Resolve the repository and absolute Git metadata roots needed by native file watchers |
| `git.worktrees` | Return deterministic registered-worktree metadata with each worktree's state and allowed writes; `countChanges` also counts each checkout's local changes |
| `git.pullRequestContext` | Resolve worktree-aware PR branch defaults, publication state, and uncommitted-change state |
| `git.command` | Execute one argument-based Git operation and return its arguments, streams, exit code, and ordered subprocess invocations |
| `git.repositoryRoot` | Resolve the repository root containing a workspace path without acquiring repository write coordination |
| `git.resolveFileContext` | Resolve a file to its owning Git checkout and relative path |
| `git.workspaceStatusMerge` | Plan publication of fresh, retained, and unavailable repository snapshots |
| `git.write` | Validate and execute shared Git mutations such as stage, commit, branch, checkout, remote sync, clone, and stash |
| `git.localExcludePlan` | Plan an append to Git's checkout-local exclude file without file I/O |
| `git.commitChecks` | Check a commit message against the subject, blank-line and body-line rules, and find the TODO and FIXME comments the staged changes add |
| `git.commitMessageSources` | Read the configured `commit.template` and the messages of the user's recent commits on HEAD |
| `git.autoFetchPlan` | Resolve the background fetch interval and backoff, and say whether a background fetch is due, without reading a repository |
| `git.rollbackPlan` | Plan whole-file rollback from explicit Git status identities without reading or changing a repository |
| `git.rollbackPrepare` | Recheck selected identities against the repository and return rollback steps |
| `git.rollbackTargets` | Pick the active change list's changes a toolbar rollback asks about: staged changes, else the row selection, else the whole list |
| `git.prepareCommitSelection` | Prepare and verify the real indexes for explicitly selected changes |
| `git.reconcileDeletedSelection` | Clear missing selected staged additions after filesystem deletion |
| `git.changelists` | Reduce local ChangeList metadata and project membership and commit scope |
| `git.shelf` | Capture or applies one guarded Shelf layer |
| `git.stagedChanges` | List the staged changes of one or more repositories with bounded diffs, and tell whether a listing is still current |
| `git.commitMessageContext` | Capture bounded AI commit evidence and recheck its Git state |
| `git.consolePresentation` | Pure IDEA-style configuration/progress/query folds, empty-output notices and search ranges over retained diagnostic snapshots, shaped by the console's display choices |
| `git.remoteUrl` | Read a configured remote URL silently; a missing remote returns a null URL |
| `git.fetchPlan` | Validate Fetch choices; optionally inspect a repository to expand enabled per-remote commands |
| `git.executable` | Resolve the executable Git will run without requiring a repository |
| `git.executionInspect` | Inspect executable capabilities, configuration provenance and effective Fetch preferences |
| `git.executionConfigure` | Explicitly save or clear one allowlisted value in a selected config scope |
| `git.authRespond` | Answer or cancel a live authentication challenge once |
| `remote.probe` | Check that an SSH connection reaches a supported host |
| `remote.authRespond` | Answer or cancel a prompt relayed by `remote.probe` or `remote.connect` once |
| `remote.connect` | Open a connection over SSH or to a local WSL distribution, installing the shipped server when needed |
| `remote.readDir` | List a directory over an open remote connection |
| `remote.disconnect` | Close an open connection and its OpenSSH or `wsl.exe` process tree, ending or keeping the programs it runs on the host |
| `remote.closeAll` | Close every open connection; the host calls it at application exit |
| `remote.readFile` | Read a file over an open remote connection |
| `remote.writeFile` | Save a file over an open remote connection |
| `remote.hostRequest` | Perform a non-streaming operation on an existing workspace host |
| `remote.runProcess` | Own a remote process and relays output until it exits or is cancelled |
| `remote.attachProcess` | Take over a process an earlier connection to the resumed host session started, relaying its missed and live output until it exits or is cancelled |
| `remote.captureProcess` | Capture a short remote process with explicit time and output budgets |
| `remote.runTerminal` | Own a remote PTY and relays output until it exits or is cancelled |
| `remote.runWatch` | Own a host watch and relays changes until cancellation or root removal |
| `remote.uploadFile` | Stream a native source into integrity-checked host file staging |
| `remote.hostInfo` | Return cached handshake capabilities of one connection |
| `remote.workspaceTrust` | Read remote workspace trust decisions and one open workspace's trust |
| `remote.editWorkspaceTrust` | Record or remove one remote workspace trust decision |
| `remote.startForward` | Forward a local port to a port as the remote host sees it |
| `remote.startHostForward` | Make the remote host listen on a port and connect it to another server |
| `remote.startReverseForward` | Make the remote host listen on a loopback port that reaches a port on this machine |
| `remote.stopForward` | Stop one port forward and close the port it listens on |
| `remote.forwards` | List the running port forwards of one connection |
| `remote.parseForwardAddress` | Read a port, `host:port` or URL typed into the ports page into a forward target |
| `remote.portRecords` | Read what the ports page remembers of one open remote workspace |
| `remote.editPortRecords` | Record or forget one port row or forwarding rule of a remote workspace |
| `remote.restoreForwards` | Start again the local forwards a remote workspace left running |
| `remote.connections` | Read the SSH connections the user saved |
| `remote.editConnections` | Save, remove or import saved SSH connections, or record a folder or a connection time |
| `remote.parseAddress` | Split a quick-connect address into connection fields |
| `remote.effectiveSettings` | Tell what OpenSSH makes of a connection and where each value comes from |
| `remote.sshConfigHosts` | List the Host aliases of the user's SSH configuration for an import |
| `remote.mottyHosts` | List the SSH hosts saved in Motty for an import |
| `remote.listWslDistributions` | List the WSL distributions installed on this Windows machine |
| `remote.listContainers` | List the running Docker or Podman containers on this machine or a connected host |
| `remote.containerRuntimes` | Discover local Docker contexts and Windows WSL engines without switching the active context |
| `remote.devcontainerPrepare` | Validate a basic form and render standard workspace-owned `devcontainer.json` without I/O |
| `remote.devcontainerConfigs` | List the `devcontainer.json` files of a local or WSL folder |
| `remote.devcontainerUp` | Build or reuse and start a trusted local or WSL folder's dev container with the Dev Container CLI |
| `remote.preferences` | Read the remote workspace settings and what each automatic value resolves to |
| `remote.editPreferences` | Set the SSH program, the reconnect limit, whether reverse forwards are allowed or what closing a connection does to its programs, or make one automatic again |
| `remote.runningPrograms` | List the processes and terminals a connection's host session still runs |
| `remote.endPrograms` | End every process and terminal a connection's host session runs, or the listed ones |
| `git.historyRewritePreview` | Review undo, message edit, squash, or drop with complete messages, eligibility, and an immutable checkout expectation |
| `git.remotes` | Return configured fetch remote names and URLs, with every raw fetch and push URL |
| `git.testRemote` | Ask a remote URL for its branches to test the connection |
| `git.trackingOverview` | Return every local branch's upstream, its state, ahead/behind counts and the remote a push uses |
| `git.reflog` | Return where a reference has pointed, newest first, marking commits no branch, tag or remote-tracking branch reaches |
| `git.conflictVersions` | Return the ancestor, current and incoming index versions of one conflicted file |
| `git.tags` | Return tag names, tag object IDs, target IDs, dates, and annotations |
| `git.parseCheckoutMetadata` | Interpret bounded HEAD text without filesystem access |
| `git.parseGitdirPointer` | Interpret a bounded gitdir pointer without filesystem access |
| `git.historyActionCapabilities` | Read history menu hints from actual HEAD and the bounded first-parent chain |
| `git.rebasePreview` | Resolve the complete local linear range strictly after a selected unchanged base |
| `git.repositorySetup` | Inspect repository/unborn state, scoped/effective commit identity and signing config, origins, and optional signing keys; see `git-repository-setup.md` |
| `git.initialize` | Initialize a directory outside existing repositories without staging or committing |
| `git.configureIdentity` | Save or clear one local/global commit identity or signing override with optional conflict check |
| `git.rebaseStart` | Start a reviewed native interactive rebase with persisted messages and recovery identity |
| `git.rebaseSession` | Read the latest owned rebase session and distinguish edit/conflict pauses from completion |
| `git.rebaseControl` | Continue, skip, or abort an identified session, optionally amending an edit pause |
| `git.patchExport` | Export a lossless UTF-8 exchange patch |
| `git.patchPreview` | Review a patch with a forward applicability check |
| `git.patchApply` | Apply a patch tied to its reviewed snapshot |
| `git.diff` | Produce a structured working-tree, index, reference, commit, or stash patch |
| `git.parsePatch` | Parse a complete saved patch into Core-owned per-file documents |
| `git.apply` | Apply or check a patch in `stage`, `unstage`, `discard`, or Shelf restore mode |
| `git.planDiffBlocks` | Plan commit-review blocks for one file; Core owns every block patch |
| `git.applyDiffBlock` | Include, exclude or roll back one planned block under the write lease |
| `git.stageGutterChange` | Stage one editor gutter change with its original bytes |
| `git.history` | Return the legacy combined reference snapshot and first bounded commit page |
| `git.historyQuery` | Compare bounded commit date identities with explicit absolute time bounds |
| `git.references` | Return deterministic refs, recent local branches, ahead/behind state, and effective Git identity without scanning commit history |
| `git.historyPage` | Return one bounded commit page, author date, UTC offset, optional Unix timestamp, and an opaque continuation cursor |
| `git.historyCursorClose` | Release an unfinished incremental history cursor and its Git process |
| `git.historyLocate` | Append bounded history pages until one commit is found and report the budget, window cursor, and exhaustion |
| `git.branchNamePreview` | Clean and validate a new branch name against already loaded references without running Git |
| `git.repositoryColorAssignments` | Assign color slots to a bounded page of ordered repository identities |
| `git.workspaceRepositorySelection` | Choose the workspace repository, or the set of repositories, a view acts on and the others it lists for switching, from discovery entries and the previous pick |
| `git.workspaceChangeGroups` | Group every workspace repository's status changes, plan each group's and the workspace line's staging, and report what a listed ancestor records for a submodule |
| `git.workspaceHistoryMerge` | Interleave the loaded history pages of several workspace repositories into one stable newest-first list with collision-safe commit keys, and name the repositories whose next page it waits on |
| `git.workspaceCommonReferences` | List the local and remote branches every workspace repository has, from each repository's `git.references` entries, in the same entry shape |
| `git.workspaceBranchPlan` | Plan a checkout or a new branch on a common branch across workspace repositories: the writes in order, the repositories skipped, and what undoes each write |
| `git.updatePlan` | Route a branch Update and gate a Pull from facts the host collected: blockers, strategy default, whether to ask, and the expected checkout |
| `git.historyWindow` | Plan a history refresh window, page merge, and selection retention over commit identities |
| `git.graphProjection` | Project a loaded history window into commit-graph lanes, color IDs, routes, print elements, and labels, optionally filtered |
| `git.normalizeChangeTargets` | Drop targets already covered by a selected untracked summary |
| `git.rebasePlanPreview` | Validate an interactive rebase draft and derives its messages |
| `git.referenceTree` | Group one kind of loaded references into an ordered tree |
| `git.changedFileGroups` | Group the changed files of a commit, stash or shelf by folder, folders and files in natural order |
| `git.worktreeCreationPreview` | Derive the worktree creation dialog's reference choices, checked branch name, suggested destination and readiness without running Git |
| `git.pushPreview` | Resolve a local branch push destination and the bounded commits not present on that remote base |
| `git.workspacePushPreview` | Review pushing the checked-out branch of every bound repository, in push order |
| `git.commit` | Return one structured commit by revision with its full message body |
| `git.commitFiles` | Return files changed by one commit |
| `git.comparison` | Return files changed between a reference and the working tree |
| `git.stashes` | Return structured stash references and messages |
| `git.checkoutPreflight` | Return local paths that would block switching to a reference |
| `git.pullPreflight` | Report the configured upstream, exact update target, ahead/behind counts, divergence, tracked local changes, and the strategy Git is configured for, without fetching |
| `git.integrationPreflight` | Return local paths that block a merge, rebase, cherry-pick, or revert |
| `git.conflictMarkers` | Return staged text files that still contain conflict markers |
| `git.operationState` | Report an interrupted merge, rebase, cherry-pick, or revert and its conflicted paths |
| `git.blame` | Return structured line blame metadata |
| `git.lineHistory` | Trace which commits touched a one-based snapshot line range of one file |
| `github.parseRemote` | Parse a canonical GitHub HTTPS or SSH remote into owner/name |
| `github.requestPlan` | Validate one GitHub operation and produce a trusted platform HTTP request plan |
| `github.normalizeResponse` | Normalize raw GitHub JSON and HTTP status into deterministic data or a stable error |
| `github.deviceAuthorizationTransition` | Plan the next device-authorization action, polling interval, and deadline-bounded wait |
| `github.pullRequestCheckoutPlan` | Plan a PR's safe local branch and report an existing-ref conflict |
| `git.pullRequestCheckoutPreview` | Inspect and review a non-destructive PR checkout plan |
| `git.pullRequestCheckout` | Recheck and execute a reviewed PR checkout without resetting an existing branch |
| `diagnostics.redactText` | Redact credentials, tokens, and home-directory paths from diagnostic-bundle text |
| `diagnostics.prepareLogEvent` | Normalize a bounded application event and recursively redact structured fields |
| `diagnostics.queryLogs` | Merge and filter bounded host-collected module log tails |
| `diagnostics.recordPluginOperation` | Record host-observed declarative contribution outcomes |
| `diagnostics.drainCoreEvents` | Atomically take process-owned Core log facts and their dropped count |
| `diagnostics.configureCoreEvents` | Set the DEBUG admission gate for Core log facts from host detailed-diagnostics state |
| `diagnostics.encodeLogBatch` | Encode independent structured v2 log events with per-item errors |
| `diagnostics.parseLogFilter` | Parse bounded filter expressions and UTF-16 diagnostic ranges |
| `diagnostics.composeLogFilter` | Compose a filter predicate preserving unrelated terms |
| `diagnostics.formatLogRecords` | Validate and format canonical redacted records for copying |
| `diagnostics.queryLogsV2` | Query structured v2 and legacy v1 native log tails |
| `diagnostics.planLogCollection` | Plan bounded native log-tail reads from raw file metadata |
| `diagnostics.planLogRetention` | Plan log cleanup from host-owned file inventories |
| `diagnostics.resolveLogChannel` | Validate channels and resolve safe session-relative destinations |
| `diagnostics.resolveEngineLogSubject` | Resolve the same routing segment and channel used by engine startup, without I/O |
| `diagnostics.buildManifest` | Shape a deterministic diagnostic bundle manifest from host-gathered environment and file facts |

Workspace paths in responses are relative and use `/` separators. Line numbers
are one-based. `git.status.repositoryRoot` may be an absolute path when the
opened workspace is a subdirectory of the repository; all Git change paths are
relative to that repository root. `git.status.ahead` and `behind` report the
current branch's tracking counts and are zero when no upstream is configured.
`workspace.recentProjects.reduce` accepts `{ entries, action, capacity? }` and
returns `{ entries, added, removed }`. A local entry has its normalized root
`path`, `lastOpenedAt` in Unix milliseconds (missing means oldest) and
`pinned`. Optional entry fields are `pinOrder`, `tags`, and `remote`.
The host treats remote `path` as opaque. Core derives it from the full
transport identity (up to 1024 UTF-8 bytes) and the absolute POSIX folder (up to
4096 UTF-8 bytes). Both reject NUL. The derived key may be longer than a local
path. A `remote` record includes
`connectionId`, `name`, `folder`, and a combination of `sshConnectionId`, `wsl`
(distribution and optional user), and `container` (engine, identifier,
optional context and user). New SSH records include the saved connection's
opaque `sshTargetFingerprint`, which is part of the history key. The host
checks it against the current saved route before reopening the folder. Legacy
SSH entries remain readable and removable. Reopening a legacy entry requires
choosing the folder again through Remote Development so the host can record
its current route. Authentication settings and session tokens stay in their
existing stores.

`action.kind` accepts `record { path, openedAt }`,
`recordRemote { remote, openedAt }`, `remove { paths }`, `togglePinned { path }`,
`setPinned { path, pinned }`,
`setTags { path, tags, expectedTags? }`, `import { paths, openedAt }`,
`importEntries { entries: [{ path, lastOpenedAt }] }`, `normalize`, or
`filter { query, tag }`. Setting a pin to its current state preserves its rank. Explicit pins sort by descending pin order. Existing
pins without one keep their recency order after explicit pins. Reopening
preserves pin order and tags, and an older open event cannot replace a newer
open time or its remote route. Setting tags trims and deduplicates labels
case-insensitively and supports clearing them with an empty array. At most 16
non-empty, comma-free labels of up to 64 UTF-8 bytes each are retained per
entry. When `expectedTags` is supplied, it must match the current ordered
labels exactly. A missing entry or changed labels returns
`recent_project_tags_changed` without a write. Importing dated local entries
preserves metadata already in the list.

The filter is read-only and returns `visible` offsets into the supplied entries
and the distinct `tags` across the entire list. It combines a case-insensitive
substring of path, connection display name, or tags with an optional
case-insensitive exact tag. If the requested tag exists, `selectedTag` returns
its current display spelling even when the text query matches no rows. With a filter, `entries`, `added`, and `removed`
are empty.

Core keeps the newest record of duplicated paths, sorts unpinned projects by
most recently opened with ties in caller order, and keeps at most `capacity`
unpinned projects (default 20, range 1–200). Pins are exempt. `added` and
`removed` name the paths introduced or dropped by a mutation. Invalid paths,
timestamps, routes, labels, or capacities return `invalid_request`. Hosts own
persistence and decide which successfully opened projects to record. See
`rust/fixtures/workspace/recent-projects-v1.json`.

`workspace.rowSelection.reduce` accepts `{ rows, selection?, action }` and returns
`{ selection, targets, rejection? }`. `rows` are the paths of the rows the host
shows, top to bottom; the empty path is the workspace root. `selection` is
`{ selected?, marked?, anchor? }`: the selected row, the paths marked for a batch
(returned in path order) and the path a Shift click extends from. `action.kind` is
`choose { path }` (a plain click: select the row, drop the marks and the anchor),
`toggle { path }` (Cmd or Ctrl: when there are neither marks nor an anchor, first
include the non-root selected row if it is visible; then toggle the clicked row,
select it and make it the anchor), `extend { path }` (Shift: mark every row from the anchor, else from the
selected row, else the clicked row alone, to the clicked row, keep the other marks
and select it) or `clear` (a batch is over: drop the marks and the anchor, keep the
selected row). The root is never marked: `toggle` and `extend` on it change nothing,
and a range that covers it skips it. Marks and an anchor of rows the host does not
show, such as rows inside a closed folder, stay. An action on a path that is not in
`rows` returns `rejection: "workspace.rowSelection.stale"` with the selection as
sent. `targets` is what a batch acts on: the marked paths without those inside a
marked folder, empty when nothing is marked. A marked or anchored root, more than
2^20 rows or marks, and unknown fields or actions return `invalid_request`. See
`rust/fixtures/workspace/row-selection-v1.json`.

For `workspace.listDirectories`, `rust/fixtures/workspace/directory-listing-leaves-v1.json`
shows the difference between an unloaded child in its parent's listing and the empty
`children` array returned when that same directory is listed directly.

`workspace.projectTree.rows` accepts `{ nodes, selection?, top?, compact?, within? }` and returns
`{ rows, selection, selectionMoved, topRow, targets, heads?, depths? }`. `nodes` are the project tree
nodes the host loaded with `workspace.listDirectories`, in preorder, each
`{ path, depth, open? }`: the first is the root `{ path: "", depth: 0 }`, and every
other node is one name inside the nearest node above it at one less depth; `open`
says the user opened that folder. A node shows as a row when every folder above it
is open; the root always shows. `rows` are the positions in `nodes` of the rows that
show, top to bottom. `selection` is that of `workspace.rowSelection.reduce`. A
selected node that is not loaded, or that a closed folder hides, gives the selection
to the nearest folder above it that shows (the root at last), and `selectionMoved`
says so; marks and an anchor whose node is not loaded are dropped, while marks inside
a closed folder stay. `top` is the path of the row at the top of the view before the
change, and `topRow` its row now, or `null` when it no longer shows. `targets` is as
in `workspace.rowSelection.reduce`. Nothing reads the disk, and a folder's children
are only those the host listed. Hosts ask once per change of the tree's shape (a
folder opens or closes, a listing arrives, a node goes away), never per paint. A
first node that is not the root, a node that skips a depth or is not inside the node
above it, a path listed twice, more than 2^20 nodes and the selection errors of
`workspace.rowSelection.reduce` return `invalid_request`. See
`rust/fixtures/workspace/project-tree-rows-v1.json`.

With `compact: true`, nodes may also say `folder: true` (the node is a folder) and
`listed: true` (the host listed its children), and a listed folder other than the
root whose only loaded child is a folder shares that folder's row, as IntelliJ IDEA
and VS Code compact folder chains. The chain's last folder is the row, and the
response adds `heads`, one per row: the position of the chain's first folder (the
row itself when it heads no chain), and `depths`, one per row: how deep the row is
indented, its node's `depth` less the folders above it that share their row with
the folder inside them, so a chain takes one level whatever its length. The head's
`open` decides whether the row is open; the `open` of the folders after it is
ignored. A selection or `top` on a
folder of a chain goes to the chain's row, and `selectionMoved` says so. A folder
not listed yet ends a chain, so hosts list the row's folder when its head opens.
A folder with `alone: true` keeps a row of its own: it shares its row with no
folder above or inside it, so hosts set it on folders whose row shows something
of their own, such as a module root or a marked source root, as IntelliJ IDEA
keeps them out of compact chains. Without `compact`, `folder`, `listed` and
`alone` are ignored and `heads` and `depths` are absent.

With `within: { level }`, `nodes` are one folder that shows and what is loaded
below it, not the whole tree, and the answer is the rows of that folder and
below. When a folder opens, closes or is listed, no row outside it changes, so a
host sends what is below the folder and puts the rows it gets back in the place
of the rows it had there; a request then costs what the folder holds, not what
the tree holds. The first node is the folder, with the `depth` it has in the
tree, and every other node is below it as in the whole tree; `rows` and `heads`
are positions in these `nodes`. `level` is how deep the folder's row is indented,
which a host reads from the `depths` of its last answer, or from the folder's
`depth` without `compact`. With `compact`, the folder must be one the folder
above does not share its row with, the head of its chain: what is below a folder
never changes whether the folder above shares its row, so a host that sends the
head of the changed folder's chain gets every row that changed. The selected
path, the marks and the anchor that are neither the folder nor below it stay as
sent, since nothing says whether they are loaded; `topRow` counts in the answer's
rows and is `null` for a `top` outside the folder, whose row the host knows. A
host asks for the whole tree when the changed folder does not show, when changes
under more than one folder are pending, and when what makes a folder `alone`
changed. A first node whose `depth` is 0 with a path or more with none, and a
node that is not below the first one, return `invalid_request`.

`workspace.repositories.repositories` is ordered with the containing workspace
repository first when present, then repositories under the opened workspace by
workspace containment, depth, and path. Each entry contains an absolute native
`path` because repository roots are platform boundary values and may be outside
the opened folder when the folder is nested inside a checkout. Canonical paths
are reported in plain native form: Core strips the Windows verbatim `\\?\`
prefix only for supported drive/UNC paths so roots remain valid Git working
directories after consumers normalize separators. On Windows, path components
ending in an ASCII dot or space, reserved DOS device basenames, verbatim dot
segments, and non-drive/non-UNC device namespaces are
unsupported: discovery, status, watch context and Git reads return
`invalid_request` before filesystem lookup, rather than aliasing another path.
The same validation applies after canonicalization and to Git-reported paths;
missing-worktree fallbacks must not suppress it. Frontend file resolution
normalizes native UNC/verbatim inputs before deciding whether to join a repository
root, and rejects unsupported names before stripping their prefix. Remote/WSL
identifiers retain their protocol and POSIX name semantics. Chinese names,
embedded spaces and long paths are not rejected by length; native Git/filesystem
errors remain visible. In particular, Windows may reject an over-MAX_PATH Git
working directory at process creation even when filesystem lookup succeeds;
this is reported as `process_start_failed`, not a missing repository. Shared examples live in `rust/fixtures/git/windows-paths.json`.
Each entry also carries the portable identity clients key repositories by:
`id` is the root relative to the opened folder with `/` separators — `.` for the
folder itself, `service-a` or `libs/core` below it, and one `..` per level for an
enclosing repository (`../..` when the folder is `packages/app` of a checkout).
It is the ID that `git.workspaceRepositorySelection`, `git.workspaceChangeGroups`,
`git.workspaceCommitPrepare` and `git.repositoryColorAssignments` take; a remote
workspace computes it from host paths, so it is the same as for a local folder.
`role` is `workspace` for the repository that contains the opened folder (the
folder itself or an enclosing checkout), at most one entry and always first, and
`nested` for every repository below the folder. An opened folder outside every
repository — a parent folder that only holds independent checkouts — has no
`workspace` entry, and clients must not assume one exists. `name` is the label
views show: the root folder's name for the workspace repository and the `id` for
a nested one, so same-named folders in different places stay distinguishable. It
is a file name, never translated. See `rust/fixtures/workspace/repositories-v1.json`.
Core treats both
`.git` directories and `.git` files as repository markers, but a marker only
becomes a listed repository when Git can open it: a `.git` directory needs
`HEAD`, and a `.git` file must resolve to a gitdir (absolute, or relative to
the marker's directory) that exists and holds `HEAD`. A stale submodule or
worktree pointer whose gitdir was removed is not listed, because status and
reference loads for the whole workspace would otherwise fail for it. The default traversal
skips dot-prefixed descendant directories, the folder names enabled plugins
declare through `workspace.configureVisibility` (such as a build system's `target`),
descendant directories ignored by `.gitignore` when `respectGitIgnore` is true
(the default when omitted), and any workspace-relative directories (or path
prefixes) listed in `excludedDirectories` or active via `workspace.configureIndexing`'s
`manualExcludedDirectories`. `.worktree` and `.worktrees` remain
traversable checkout containers; the same exclusions apply inside them (linked
worktrees inside them remain discoverable unless manually excluded).
Traversal continues below eligible discovered repositories, including ordinary
`vendor` source checkouts; nested discovered repositories evaluate their own
`.gitignore` and submodule rules for their descendants. An explicitly opened root
and its containing repository are never excluded by their names, `.gitignore`, or
manual exclusions. Real tracked Git submodules (`git ls-files --stage` mode `160000`)
of an enclosing repository remain discoverable even when matched by `.gitignore` or
manual parent exclusions, while untracked independent repositories in those same
directories are skipped. When an active `workspace.configureIndexing` policy is
installed for the local workspace root, Core merges its `manualExcludedDirectories`
into `excludedDirectories`, and when `respectGitIgnore` is omitted uses its
`gitIgnoreEnabled` and `includedDirectories` opt-ins (manual exclusions still win
over opt-ins). `excludedDirectories` uses `/` separators and component-prefix
semantics (`"test"` excludes `"test"` and `"test/sub"`, not `"testing"`), matched
case-insensitively on Windows and case-sensitively on Unix. Callers may pass
`respectGitIgnore: false` to override `.gitignore` pruning. The rules apply before
repository status/reference aggregation on both hosts. Examples live in
`rust/fixtures/workspace/repository-visibility-v1.json`.
Git metadata itself is not traversed.
Symbolic directory links are not followed, preventing cycles and traversal
outside the workspace. When `maxDirectories` or `maxDepth` is omitted, Core
bounds the scan to `4096` visited directories and depth `16`; callers may
explicitly supply `maxDirectories` and `maxDepth` to request another bound.
Directory ignore checks are batched via `git check-ignore --stdin -z` per
active repository rather than spawning one process per directory level. The
response includes `{ repositories, truncated, maxDirectories, maxDepth }`, where
`truncated` is `true` when traversal stopped at `maxDirectories` or `maxDepth`
while eligible directories remained unexplored.
Traversal checks cancellation between directories and entries.
`git.worktrees.worktrees` is ordered with the primary worktree first and then
by path. Each entry contains `path`, `head`, nullable `branch`, `isCurrent`,
`isPrimary`, `isBare`, `isDetached`, `isLocked`, nullable `lockReason`,
`isPrunable`, nullable `pruneReason`, `status`, nullable `changes`, and
`actions`. The path is absolute because linked
worktrees may live outside the opened workspace; clients must treat it as an
opaque native boundary value and must not persist it as a portable identifier.
Core reads the list with one porcelain operation and does not run status in
each checkout unless the request sets `countChanges: true`; then it runs status
(index-only changes included, wholly untracked directories summarized) in every
checkout that is there and not bare, and `changes` is the number of entries,
`null` when the checkout's status failed or was not read. `status` is the one
state a row shows, the first that holds of `missing` (prunable), `locked`,
`modified` (counted changes above zero), `current`, and `available`.
`actions` is `{ "remove": { "allowed", "reason" }, "lock": { "allowed",
"reason" } }`: removal is refused for the primary worktree
(`git_worktree_primary`), then the current one (`git_worktree_current`), a
missing checkout (`git_worktree_missing`, pruned instead) and a lock
(`git_worktree_locked`); changing the lock is refused for the primary worktree
and a missing checkout. Apart from `git_worktree_missing`, each reason is the
error code the write returns for the same refusal. Clients word the state and
the reasons and do not derive them.
`rust/fixtures/git/worktree-rules-v1.json` defines the rules.
For a rename or copy, each change uses the destination as `path` and preserves
the source as `originalPath`; platform mutations that act on the Git entry pass
both paths back to Core.
The core rejects absolute paths and `..`
traversal for file commands. Native file dialogs, file watching, PTY/ConPTY,
and runtime discovery remain platform adapters.

`git.history.recentReferences` contains at most five existing local branches in
most-recently-used order. The current branch is first. Core derives checkout
history from the repository's HEAD reflog, de-duplicates branch names, ignores
detached or deleted references, and fills missing entries deterministically.
The remote HEAD target is preferred as the default branch, followed by `main`,
`master`, and the remaining local references in refname order.

The protocol version is currently `1`. Add a fixture under `rust/fixtures/`
before changing a response shape or search rule.

`document.lifecycle` accepts a discriminated `state` (`clean`, `dirty`,
`saving`, or `conflict`) and one typed `event`. It returns the next state plus
one platform effect such as `writeToDisk`, `reloadFromDisk`, or
`showConflict`. `saving` carries the snapshot revision and `operationId`, so a
stale completion cannot clear newer edits. Live text, editor models, selections,
watchers, and native file I/O stay platform-owned; local keystrokes update the
same revision semantics in-process and never cross the Rust boundary.
`diskConflict` preserves the current editor revision and enters `conflict` from
any state when a native guarded write rejects its expected disk baseline or a
file is missing. Native document saves compare the last acknowledged raw disk
bytes with disk inside the platform write operation; the editor may use UTF-8,
UTF-8 with BOM, UTF-16 LE/BE (with or without BOM), GBK, GB18030, Big5, Shift JIS, EUC-JP, EUC-KR, Windows-1250/1251/1252, or KOI8-R while the Core
lifecycle remains encoding-agnostic. Watchers are refresh hints, not write
authorization. Conflict resolution acknowledges only the disk snapshot
observed by the user, and subsequent saves must validate that snapshot again. The
portable examples are in `rust/fixtures/documents/lifecycle-v1.json`.

`document.planSaveBatch` accepts `{ documents }`, where each open document is
`{ id, dirty, readOnly, contentSynchronized }`, and returns `{ members }` in
request order. A writable document takes part when it is dirty, or when
`contentSynchronized` is false because its editor view may still hold input
that the platform model has not received. `document.reduceSaveBatch` accepts
`{ members, results, documents }`: one `{ id, outcome }` result per member
(`saved`, `failed` or `cancelled`) and the live documents observed after every
write finished. It returns `{ status, savedCount, failed, cancelled,
remainingDirty }`. `status` is `cancelled`, `failed`, `incomplete` or `saved`,
in that precedence; any live dirty document, including one dirtied or opened
while the batch ran, keeps the batch `incomplete`. Platforms attempt every
member (sequentially or concurrently) instead of stopping at the first failure,
and own dialogs and failure notifications. Duplicate or empty identities,
missing or extra results, and more than 10,000 documents are `invalid_request`.
See `rust/fixtures/documents/save-batch-v1.json`.

GitHub command shapes, authorization behavior, and supported pull-request
operations are documented in [`github.md`](github.md). Rust Core performs no
network or credential I/O for these commands.

`git.watchContext` accepts `{ "root": string, "includeIgnoreCase"?: boolean }`.
When `root` is not inside a Git repository, it returns `null`. Otherwise it
returns `{ "repositoryRoot": string, "gitDirectory": string, "gitCommonDirectory": string }`;
all three fields are absolute filesystem paths. With `includeIgnoreCase: true`,
the checkout's host reads the effective `core.ignoreCase` value through Git and
returns it as `ignoreCase`. An unset Git key is false. Without the opt-in the
response omits the field and the configuration query is skipped.

`git.pullRequestContext` accepts `{ "root": string }` and returns
`currentBranch`, `suggestedBaseBranch`, `suggestedPublishBranch`,
`requiresPublish`, `detached`, and `hasUncommittedChanges`. For detached
worktrees, Core uses the worktree HEAD reflog's oldest commit and refs pointing
at that commit to suggest the branch from which the worktree started. For a
named branch, `requiresPublish` remains true until its current HEAD is present
on the same branch under `origin`, because GitHub repository identity is also
resolved from `origin`.

`git.command` accepts `{ "root": string, "arguments": string[], "input": string? }`.
Arguments are passed directly to the Git executable without a shell. A
successful process launch returns `{ "arguments": string[], "output": string,
"stdout": string, "stderr": string, "exitCode": number, "invocations":
GitCommandInvocation[], "operationError": CoreError? }` even when Git exits
non-zero. `GitCommandInvocation` is `{ "arguments": string[], "stdout": string,
"stderr": string, "exitCode": number }`. The top-level `arguments`, streams,
and exit code always equal the final invocation for compatibility, and `output`
is that invocation's `stdout` followed by `stderr`; `invocations` records every
subprocess in execution order. Validation, process-start, and workspace failures
that occur before Git starts use the standard error envelope. If a follow-up
validation or probe fails after at least one subprocess was recorded, the
response retains the invocation trace and includes the failure as
`operationError`.

`git.workspaceStatusMerge` accepts ordered `roots`, `previousRoots`, and one
`{ root, success }` outcome per root. It returns ordered entries with source
`current`, `previous`, or `missing`, plus `confirmedRoots` and `failedRoots`.
A failure is never a clean snapshot; a previous snapshot is retained only for a
still-discovered root. Duplicate, foreign, or incomplete outcomes are rejected.
Hosts keep the actual snapshots and publish the plan only if its request version
and workspace identity remain current. Failed roots must not confirm pending Git
mutations or erase their open diff; their displayed data is marked as potentially
stale. No status data or credentials are persisted by the planner.

`git.repositoryRoot` accepts `{ "root": string }` and returns the normalized
absolute repository root or `null` when the path is not inside a repository. It
is read-only and does not acquire the repository write lease.

`git.resolveFileContext` accepts `{ "root": string, "path": string }` and returns
`{ "root": string, "path": string, "ownership": "git" }` or `null` for a
file outside Git. A relative path is anchored at the existing root; an absolute
file may belong to a different checkout. Core discovers the deepest actual Git
checkout, including nested repositories and linked worktrees. Missing parent
directories are resolved from the nearest existing directory, while symlinked
parents are resolved on the owning host and the final filename is not followed.
Parent traversal components and unsupported Windows path identities are rejected.
Errors are not treated as a reason to use the active repository. The command is
read-only, observes the remote workspace IO boundary, and does not cache ownership.
Windows `remote://` and `wsl://` URI adapters retain their existing host routing.

With `forHistory: true`, the resolved checkout must be the selected repository
root. The response includes `historyPath` alongside the original worktree path.
An exact tracked index spelling wins. With `core.ignorecase` enabled, one
case-insensitive spelling of the complete path can supply the identity. An
absent or ambiguous index match keeps the validated worktree spelling.
Directory descendants and repeated index stages do not add path identities.
See [index identity vectors](../fixtures/git/file-history-path-v1.json).

With `forMenu: true`, the request may also include `pendingStaging`, a bounded
queue of up to 1024 `{ root, stage, all?, paths? }` operations. The response
includes `menu`: `{ tracked, ignored, change?, actions }` where `actions` holds
boolean flags `stageAndCommit`, `stage`, `unstage`, `showDiff`, `annotate`, and
`rollback`. Core queries the single path in the resolved checkout, streams
staged renames and exact index membership in bounded memory, replays matching
`pendingStaging` entries onto toggleable changes, and computes `actions` from
the resulting state. Setting both `forHistory` and `forMenu` to `true`, sending
`pendingStaging` when `forMenu` is `false`, exceeding 1024 `pendingStaging`
entries, passing an empty, NUL-containing, or invalid Windows `root`, passing
an empty or NUL-containing path in `paths`, or combining `all: true` with
non-empty `paths` fails with `invalid_request`.
See [file menu context vectors](../fixtures/git/file-menu-context-v1.json).

`git.commitFiles` accepts `{ root, commit, exactPath? }` and returns
`{ files: [{ status, path, literalPath? }] }` in Git's name-status order.
`status` is Git's full code and `path` keeps the line-oriented
display spelling from `git -c core.quotepath=false show --pretty=format: --name-status --find-renames`,
including C-style quotes and escapes. For renames and copies both path fields
refer to the destination; for deletions they refer to the deleted entry.
The query runs in the supplied directory and preserves Git's merge and diff
scope, including `diff.relative`. It reads Git's setup and NUL name-status
output from that same invocation. `literalPath` is present when Git proves
the invocation has no repository subdirectory prefix and the target path can
be decoded losslessly as UTF-8. Pass a repository root, linked worktree root,
or bare repository to obtain the Git tree path without quoting or normalization.
A subdirectory, missing or inconclusive setup, or non-UTF-8 path bytes leaves
only the compatible display `path`. A display value can coincide with a different
tree path.

An `exactPath` request requires repository-root scope confirmed by that same
Git invocation. It keeps records whose raw destination path matches byte for
byte, and true rename records whose raw source matches. A copy matches by its
destination. Each field must independently provide a valid UTF-8 repository
path to participate in matching. Combined merge records match their one
reported path. The row stays in Git's order and its display and literal fields
still describe the destination, or the deleted path for a deletion. With no
exact request, the existing display projection applies.
See [exact commit paths](../fixtures/git/commit-files-exact-path-v1.json).

The [repository scope](../fixtures/git/commit-files-literal-path-v1.json) and
[response](../fixtures/git/commit-files-response-v1.json) fixtures record the
shape and the presence or omission of the optional field.

Every Git writer, `git.command` included, holds a write lease on the repository
state it changes. Linked worktrees share the lease registry. Two writers are
ordered only when their claims overlap:

| Claim | Covers | Claimed by |
| --- | --- | --- |
| Checkout | this worktree's files, index, `HEAD`, in-progress operation and its current branch | staging, commit, discard, ignore, merge, rebase, cherry-pick, revert, reset, checkout, pull, stash push/apply/pop, operation continue/abort/skip, history rewrites, rebase sessions, patch and diff-block application, reviewed commit and deleted-file selections, `pullReviewed`, `pushUpdate`, pull request checkout |
| Branch(name) | one local branch | branch create, rename, delete, upstream, update and push, checkout and worktree creation for that branch |
| Remote(name) | that remote's tracking refs | fetch and pull of that remote, push, `pushUpdate`, `updateBranch` and remote branch deletion once Core resolved the remote, remote add, rename and remove |
| Config / UserConfig | repository / global configuration | upstream changes, branch delete and rename, checkout, remotes, identity and settings writes |
| Tags, Stash, FETCH_HEAD, worktrees, recovery refs, `info/exclude` | that state alone | tag writes and fetch; stash; fetch and pull; worktree operations; history rewrites; `exclude` |
| Repository | everything | `git.command`, whose effect Core cannot name |

A reviewed Update claims the checkout, the requested branch, the stash,
configuration and all remotes. It also claims a local upstream branch when
the checkout tracks one. A fetch with no remote claims every remote. Removing
or repairing a worktree claims every checkout. A request whose branch Core
cannot name before validation claims every branch. A writer whose claims overlap a running one
waits for it, observing its cancellation and deadline and at most two minutes.
Cancellation reports `cancelled`. When the deadline or the limit ends the wait,
the request fails with `git_operation_conflict` and nothing changed; `details`
names the running operation and the shared state, for example
`fetch is using the remote origin`. Writes that share no claim run concurrently:
deleting one branch does not wait for another branch's update, a fetch or a
push. Leases only order Lithe's writers; Git's lock files and each reviewed
mutation's expected-state check still guard against other programs.

Git requests may include optional envelope metadata `gitExecution`:
`{ executable?: string | null, interactive?: boolean, useCredentialHelper?: boolean,
fetchDefaults?: GitFetchOptions, detailedFetch?: boolean, source?: "user" | "background" | "unknown",
consoleQueries?: QueryCategory[], queryCategory?: QueryCategory, projectCodeAllowed?: boolean }`.
Defaults are PATH,
noninteractive, helper enabled, normal Fetch defaults, legacy Fetch results, and no
recorded query category, which leaves every internal query silent as IDEA does.
An executable must be an absolute native path to Git 2.31 or newer. Interactive
commands require an event receiver. These values are request-scoped, including
nested requests, and never implicitly persist. Both current applications opt
into detailed Fetch and supply their application settings snapshot.

`projectCodeAllowed` is the workspace trust that `toolchains.catalogState` reports
(issue 2208). Every Git command reads the repository's own configuration, which can
name programs Git runs: a `core.fsmonitor` hook on each status refresh, hooks,
filters, `diff.external`. With `false`, Core starts no Git process for the request,
locally or on a remote host, and the request fails with `git_untrusted_workspace`
before anything is traced or recorded in a console. It applies to every command,
not only `git.*`: a file request such as `workspace.listDirectories` that would ask
`git check-ignore` still answers, using the native ignore rules. A request that
belongs to no workspace, such as a clone, has no trust state, so the field
defaults to `true`; a host that
tracks workspace trust sends `false` with every request of an untrusted workspace
and offers to trust it, after which the same request runs Git.

`git.fetchPlan` accepts `{ options?: GitFetchOptions, root?: string }`. Options are
`{ remote?: string | null, prune?: boolean, submodules?: "inherit" | "no" |
"onDemand" | "yes", tags?: "inherit" | "all" | "none" | "prune" }`. It returns
`{ options, arguments, commands?: string[][] }`. Without `root` the operation is
pure. With `root`, commands expand into sorted enabled remotes, using the same
resolver as detailed execution. `remote.<name>.skipFetchAll` is respected when
fetching all remotes, using Git's boolean parser: a valueless key is true, an
explicit empty value is false, and nonzero numbers are true. Invalid boolean
values fail preflight rather than silently enabling a remote. A selected name
must exist; URLs and argument text are not
accepted as remote names. An empty enabled set is an explicit error.

Defaults are all remotes, pruning enabled, and inherited submodule/tag policy.
Tag modes map to no override, `--tags`, `--no-tags`, or `--prune-tags`; tag pruning
requires `prune: true`. `git.write` with `operation: "fetch"` accepts optional
`fetchOptions`. Supplied one-time values override repository `lithe.fetch.*`
preferences, which override `gitExecution.fetchDefaults`. Unknown fields and
Fetch options supplied to another mutation are rejected. With `detailedFetch`,
individual remote errors preserve partial successes and an `operationError`
summarizes failure; legacy clients retain one `fetch --all` invocation.

All captured non-config invocations get named temporary presentation policy
through appended `GIT_CONFIG_COUNT` entries: `color.ui=false`,
`core.quotepath=false`, `log.showSignature=false`. Helper reset is appended only
when the supplied preference disables helpers or an explicit authentication
retry selected it. Config commands are exempt so provenance is not obscured.
Fetch's existing explicit flags remain in the argument vector for compatibility.
`LC_ALL=C`, pager suppression and no terminal prompting are child-local policy.
Transfer progress is requested explicitly. No config file is implicitly modified.

Because every Git child runs with `LC_ALL=C` and no terminal prompting, its
authentication diagnostics are fixed English text whatever the system language.
A failed `git.write` response (non-zero `exitCode`, or an `operationError` with
code `process_failed`) whose Git stderr shows the remote refused or lacked
credentials (`Authentication failed`, `could not read Username/Password`,
`Permission denied (publickey…)`, HTTP 401/403, GitHub `Permission to … denied
to …`) reports `operationError.code = "git_authentication_failed"`. When Core
adds that error to a response that had none, `message` is the first stderr line
and `details` the combined output; an existing message and details are kept.
Other failures keep their codes, so hosts must not match stderr themselves.
Samples: `rust/fixtures/git/authentication-failure-v1.json`.

A push runs `git push --porcelain`. When it fails and its standard output
reports a refused ref (`!\t<from>:<to>\t[<status>] (<reason>)`), the
response gets `operationError.code = "git_push_rejected"` and
`pushRejection: { reason, updatable, detail? }`. The pushed branch's line is
read, or the first refused ref when only something else, such as a tag, was
refused. `reason` is `fetchFirst` or `nonFastForward` (the remote branch has
commits the pushed commit lacks), `staleInfo` (a `--force-with-lease` push
found the remote branch elsewhere), `remoteRejected` (a hook or protection rule
refused it), or `other`. `updatable` is true only for the pushed branch with
`fetchFirst` or `nonFastForward`: the host may then offer `pushUpdate`.
`detail` is Git's or the remote's parenthesized explanation, shown as it is.
`message` is a safe English fallback and `details` the combined output.
Samples: `rust/fixtures/git/push-rejection-v1.json`.

`git.remoteUrl` accepts `{ root, remote }` and returns `{ url: string | null }`.
It uses the internal configuration-read path: a missing key is successful and
produces no command row. Invalid requests and real access/executable failures
remain structured errors. Repository discovery reads the first configured URL
before rewriting, matching Git fetch order. The query stays out of the console. See `rust/fixtures/git/remote-url-v1.json`.

`git.executionInspect` takes `{ root, scope?: "local" | "global" }`, default local.
It returns `{ executable, version, scope, entries, fields, temporaryConfig,
fetchOptions, fetchError, fetchSources, resolvedFetchBehavior, credentialHelperEnabled,
interactiveAuthentication }`. Entries are `{ key, value, scope, origin, effective }`
in Git precedence order, limited to relevant configuration and redacted. Effective
`fetch.prunetags` and `remote.<name>.prunetags` entry values use Git's boolean
parser and return canonical `"true"` or `"false"` for valid spellings (including
valueless assignments); invalid values remain inspectable as their redacted raw
text. Fields are `{ key, choices: string[], configuredValues: string[] }` from
the selected file without expanding includes. `configuredValues` retain the raw
values for optimistic edit checks, even when an effective entry is normalized.
Fetch source values are `{ scope, origin }` per preference; application sources have null origins. Invalid repository
preferences return null `fetchOptions` and a structured `fetchError`.
`resolvedFetchBehavior.tags` is `{ value, source, basis, reasonCode }`, or the
whole `resolvedFetchBehavior` is null when Fetch options cannot be resolved.
The value is `reachable`, `all`, `none`, `prune`, `custom`, `remoteDependent`,
or `unavailable`. `source` is an optional `{ scope, origin }`, `basis` is `git`
`lithe`, or `multiple` when no single source explains all remotes; `reasonCode` distinguishes `noRemotes` from
`invalidConfiguration`. Repeated `remote.<name>.fetch` entries remain additive.
Git's explicit tag refspec and `pruneTags` may fetch tags even with `--no-tags`;
partial or negative tag refspecs are reported as `custom` rather than guessed.
All occurrences of relevant boolean settings are checked with Git's parser so
an invalid shadowed value is not silently interpreted as valid. Inputs and
outputs are illustrated by `rust/fixtures/git/fetch-behavior-v1.json`.

`git.executionConfigure` adds `{ key, value: string | null, expectedValues:
string[] }` to the same request. It permits `fetch.prune`, `fetch.prunetags`,
`fetch.recursesubmodules`, `pull.rebase`, `pull.ff`, `push.default`,
`credential.usehttppath`, and local-only `lithe.fetch.prune`,
`lithe.fetch.submodules`, `lithe.fetch.tags`, using the advertised choices.
Null removes the selected file's override. An optimistic expected-values check
rejects a detected intervening edit, then one Git config transaction runs under
Lithe's repository write lease. It is not an atomic CAS against external writers.
The returned snapshot reflects the saved state. No arbitrary script/argument
setting is editable through this command.

`git.authRespond` takes `{ requestId: string, answer: string | null }` and returns
`{ accepted: boolean }`. Opaque IDs are invocation-owned, unguessable and single
use; stale or invalid answers return false. Answers are bounded to 8 KiB without
NUL/newlines. Null cancels the challenge: the helper fails, Git ends with its
authentication failure, and Core returns that failure without asking whether to
retry, as it does when a challenge expires unanswered. Hosts therefore need not
cancel the owning operation when the user dismisses the dialog. An event with
`retry: true` follows only a failed attempt in which no challenge was cancelled
or expired; it requires the exact answer `"retry"` to repeat the failed transfer
with helper bypass, at most three total attempts. The AskPass C ABI is called only in the child app's early helper
mode. Credential answers are never copied into events or settings.

The helper reaches its invocation's session over a channel that only the same
account can open: on Unix, a socket (mode 0600) in a fresh owner-only directory,
with both ends also checking the peer's user ID; on Windows, a named pipe that
refuses remote clients, whose protected DACL admits only the current user, and
whose owner the helper verifies before writing. Each request also carries a
256-bit session token taken from the child's environment. Core drops a request
before any prompt reaches the host when it comes from another account, carries
another token, is malformed or longer than 16 KiB, asks a prompt longer than
8 KiB, does not arrive within 10 seconds of connecting, would be the session's
seventeenth distinct prompt, or repeats one prompt a fourth time. Each such
drop is logged as `vcs.authentication.request_rejected` with only its `reason`.
A session serves four helpers at a time; later ones wait to be accepted. A
prompt the host leaves unanswered for 180 seconds expires and its helper exits
with status 1, as after a cancel. Core zeroes the token, request frames and
answers when it drops them; copies outside Core, such as the child environment,
the host's JSON strings and operating system buffers, are not covered.

See `rust/fixtures/git/{fetch-plan,execution-events,execution-policy}-v1.json`
and [Git execution and project console](https://github.com/1lck/Lithe-IDEA/blob/main/.agents/notes/implemented/architecture/2026-09-12-git-execution-and-project-console.md).

The additive `lithe_core_execute_json_with_events(request, callback, context)`
C ABI and Rust `execute_json_with_events` API deliver sanitized Git diagnostics
while the existing synchronous request runs. Event strings are borrowed only
for the callback; clients must copy them before returning. Callbacks are serial
on the caller's worker thread and complete before the final response returns.
Callbacks may synchronously call Core, for example to answer `git.authRespond`.
Nested requests do not inherit the outer observer; they can install a separate
observer explicitly. Returning from a nested request restores the outer request's
event identity, cancellation registration, and absolute deadline.
No arbitrary environment values, authentication answers or command stdin are emitted.
The named nonsecret temporary configuration is explicit diagnostic metadata.

Each event has `operationId` and `type`:

| Type | Additional fields |
| --- | --- |
| `requestStarted` | none; cancellation is registered before delivery |
| `started` | `invocationId`, `workingDirectory`, `arguments`, nullable resolved `executable`, `temporaryConfig` key/value pairs, `displayArguments`, `globalArguments`, `source`, `query`, and a query's `queryCategory` when it has one |
| `output` | `invocationId`, `stream` (`stdout`/`stderr`), `text`, `progress`, `truncated`, optional `progressDetails` (`stage`, nullable `percent`, `completed`, `total`) |
| `finished` | `invocationId`, nullable `exitCode`, monotonic `durationMilliseconds`, nullable `error`, `expectedExit` |
| `requestFinished` | nullable `error`, including failures before a child started; `unconfirmedInvocations`, the started records without `finished`; `failureRecord`, true when `error` is set, is not a cancellation, and no record of the request failed or is unconfirmed, so the host shows the error as its own record |
| `authentication` | `requestId`, `prompt`, `secret`, `attempt`, optional `retry`, `workingDirectory`; for `remote.*`, `kind` and optional `keyType` and `fingerprint` (see Remote connections) |
| `remoteStage` | `stage` of a `remote.connect` (see Remote connections that stay open) |
| `remoteResult` | `remote`, `succeeded`, nullable structured `error`, updated/deleted reference lists and counts, `referencesTruncated`, `referencesAvailable` |

`invocationId` is scoped to the request. `workingDirectory` is a native
absolute-path diagnostic, not a shared workspace identifier. Arguments/output
are redacted diagnostics; preview alone is not proof of process startup. An
unknown exit status remains null. A failed start may produce `finished` without
`started`; consumers must not fabricate an executed command from that event.
Native journals track `requestStarted` separately from visible command records.
The native receiver retains the originating request directory so a failure before
`started` can be shown as an unconfirmed request with no fabricated arguments or
exit code. Successfully completed internal queries still produce no history row
unless their category is one the request's `gitExecution.consoleQueries` records.
A request that ends with the `cancelled` error before any command started was
superseded, not a Git failure, and also produces no row; a cancelled request that
had started a command keeps that command with the cancellation as its reason.
A request-start event must not allocate a placeholder or consume command-history capacity. Clearing
history suppresses late invocations from requests already in preflight, while
started operations remain cancellable until `requestFinished`, even after their
text is cleared. See `rust/fixtures/git/console-lifecycle-v1.json`.
Console presentation entries include an optional `notice`: `waitingForOutput`,
`completedWithoutOutput`, or `fetchUnchanged`. Native hosts localize this as a
status line, separate from retained Git stdout/stderr and copied command output.
Notices require empty retained output, no progress, no truncation and no failure.
`fetchUnchanged` additionally requires a completed successful Fetch and a
`remoteResult` with `succeeded: true`, `referencesAvailable: true`, and explicit
zero `updatedReferenceCount` and `deletedReferenceCount`. Missing counts must not
be treated as zero. Other successful empty results use `completedWithoutOutput`.

`git.consolePresentation` accepts `{ records, search?: string, display?: { foldShortQueries?:
boolean, showCompletedWithoutOutput?: boolean, hideTemporaryConfig?: boolean,
hideRepository?: boolean } }`. Every display choice defaults to `false`, which is IDEA's
console: a query that wrote ten lines or fewer keeps them visible, `completedWithoutOutput`
is omitted (IDEA prints nothing after an empty command; `waitingForOutput` and
`fetchUnchanged` stay), temporary `-c` configuration is folded rather than left out, and each
entry is labelled with its repository. `foldShortQueries` folds a successful query's output
at any length. `hideTemporaryConfig` leaves Core's temporary configuration out of the command
fragments; `-c` pairs in the operation's own arguments still fold in place. `hideRepository`
returns an empty `repositoryLabel` and excludes the repository from search. A host persists
these as console preferences; they never change the retained records or copied commands.

Output folds only when it is longer than ten lines: a contiguous block of Git progress lines
(IDEA's progress grammar, remote phases included) becomes one `progress` fragment once it has
more than ten lines, and shorter blocks stay `text`. A failed record folds no output. A record
whose arguments delete something folds nothing at all, neither its `-c` configuration nor its
progress nor a query's output, whatever the display choices, so the console shows everything
a deletion ran with and reported; `hideTemporaryConfig` still leaves the temporary
configuration out. Deleting means, after the global options: `rm` and `clean` (a dry-run
`clean -n` lists what a clean deletes); `branch`, `tag`, `update-ref` or `symbolic-ref` with
`-d`, `-D` or `--delete`; `push` with `-d`, `--delete`, `--prune` or a refspec without a
source (`:refs/heads/topic`); `fetch` or `pull` with `-p`, `--prune`, `-P` or `--prune-tags`;
`remote remove`, `remote rm`, `remote prune` and `remote update --prune`; `config` with
`--unset`, `--unset-all`, `--remove-section`, `unset` or `remove-section`; `stash drop`,
`stash clear` and `stash pop`; and `worktree remove` and `worktree prune`. Only options
before `--` count. See the `deletions` table of `rust/fixtures/git/console-presentation-v1.json`.

`displayArguments` and `globalArguments` are additive console projections: the
former starts at the subcommand, and the latter contains temporary configuration
as `-c key=value` pairs followed by the original global argument prefix. Consoles
fold contiguous `-c` pairs at their original positions; other global arguments
stay visible. Raw `arguments` remain authoritative for copying and diagnostics. Older events without projections retain their legacy display.
Visible workflow commands and explicit `git.command` requests produce execution
events. Internal read-only queries remain silent in the console while retaining
normal workflow capture and result semantics, unless `gitExecution.consoleQueries`
records the request's query category: then each query produces the same `started`,
`output` and `finished` events as a visible command, so the console records what the
workbench read. A query category is `references` (background branch reads such as nested
repository references), `reload` (reads after an operation completes), `diffRefresh`
(reloading an open diff after a save), `diff`, `log`, `logPathFilter` (per-commit file
reads that filter the log by path), `annotate`, `panels` (worktree, stash, remote and
similar lists), or `checks` (pre-operation checks). The category is
`gitExecution.queryCategory` when the host names one for reads the command alone does not
tell apart; otherwise Core derives it from the request command: `diff` for `git.diff`,
`git.comparison` and `git.planDiffBlocks`; `log` for history, reference, tag, commit and
graph reads; `annotate` for `git.blame` and `git.lineHistory`; `panels` for worktree,
stash, remote, pull request, untracked directory, repository setup and execution inspection
reads; and `checks` for every other Git command. Commands outside Git have no category, and
neither have the queries of a `background` request that names none. The `queryCategories`
list of the fixture below names every category; `gitExecution` rejects any other name. A
reported query's `started` event carries its `queryCategory`, so a host that stops
recording a category can drop the successful queries of it that it kept; a visible command,
and a query of no category, carries none.
A query whose category the console does not record emits no events while it succeeds, so it
never consumes the console's capacity. If it fails (an error, or a nonzero exit that does not
answer its question) in a request whose provenance is not `background`, Core sends its
`started` event (`query: true`), its stderr lines and its `finished` event together once it
ends, so the console shows the command, diagnostics and exit that failed; its stdout is not
kept, and the request then needs no `failureRecord`. A cancelled query reports nothing, and a
background request's unrecorded queries stay silent even when they fail. See
`rust/fixtures/git/console-queries-v1.json`.
A reported query's `started` event carries `query: true`; every visible command
carries `query: false`. A host passes the flag back as the console record's
`query`, and `git.consolePresentation` then folds a query's whole output into one
`query` output fragment whose `count` labels it, the way IDEA keeps silent
handlers out of sight. A failed query keeps its output visible, and so does a query
that wrote ten lines or fewer unless `display.foldShortQueries` is set, or a query that
deletes, such as `clean -n`. Search still
counts and locates every folded line, so a host opens the fold on a hit. Queries of a
request whose provenance is `background` (an automatic refresh or watcher, which runs too
often to record) stay silent unless the host names their `queryCategory`;
provenance is `gitExecution.source`, or the envelope origin when that is
unknown. Reported queries never authenticate or prompt; a query that needs
credentials fails as it does when silent. A query whose nonzero exit answers its
question, such as a missing optional config value, an absent ref or a path outside
a work tree, retains its actual exit code with `expectedExit: true`; only the
executing workflow can mark that normal result. Other nonzero exits and request
errors remain failures. Output records separated by NUL, as `-z` output is, are
published as separate lines. The
`remoteResult` event carries the transfer's `invocationId` so later inspection
queries cannot acquire its summary. Final command response semantics remain unchanged.

A complete line is redacted before publication. Native diagnostic limits are
16 KiB per line, 512 KiB raw diagnostic input and 4,096 output events per
invocation. Limits produce an omission record without suppressing completion.
Raw parser capture has an independent 32 MiB per-stream bound and fails on
overflow. See `rust/fixtures/git/execution-events-v1.json`.

`git.rollbackPlan` accepts `changes` (up to 10,000 entries, each containing a
repository-relative `path`, optional `originalPath`, and the two-character Git
`status`) and optional `deleteAddedFiles` (default false). It returns ordered
`steps` containing `operation` and literal `paths`. Added and copied destinations
are unstaged while their disk contents remain by default; renames restore both
paths. A `discardAll` step for staged renames also contains `renameSources`,
the original paths of those renames. Adjacent compatible operations are
batched, including their rename sources. Unsafe, overlapping or ambiguous
identities are rejected. `git.rollbackPrepare` also accepts `root` and checks
selected identities using bounded literal-path Git status queries. It returns
`invalid_request` with message `GIT_ROLLBACK_STALE_SELECTION` if a selected
identity changed or a staged rename's original path is occupied. This includes
replacement directories with untracked or ignored children and different
spellings that address the original path on the worktree filesystem. A
case-only rename is allowed when both paths resolve to its staged destination
entry.
Untracked directories are expanded to the untracked files observed at prepare
time; a file created later is not included in the resulting deletion steps.
The 10,000-entry limit applies to the input selection, not the number of files
inside a selected directory. Callers should prepare after confirmation and
pass each step's `paths` and optional `renameSources` unchanged, stopping on
failure and refreshing after any attempted write. This status check cannot
detect content changes that preserve the same status or lock out external Git
clients between the last check and a write.

`git.rollbackTargets` accepts `changes`, the active change list's changes of one
repository in the order the host shows them (each `{ path, staged? }`: a nonempty
repository-relative path and whether the change has something staged in the real
index; a path appears at most once staged and once unstaged, as a staged deletion
with the untracked copy `git rm --cached` leaves on disk), and an optional `selection`, the change list's row selection as
`workspace.rowSelection.reduce` returns it. It returns `{ indices }`, the
ascending positions in `changes` of the changes a toolbar rollback asks about.
Staged changes win. Without them, the scope is the changes the selection covers:
its `targets` when rows are marked, else the selected row, where a selected or
marked folder covers the changes inside it, also when it is an untracked directory
summary that ends with `/` (`src/` covers `src/a.go` but not a change at `src`). A selection that covers none of
`changes`, because its rows went away or belong to another list, counts as no
selection, and the scope is every change; the result is empty only when
`changes` is. Hosts present the changes at those positions for confirmation and
plan the rollback with `git.rollbackPlan` or `git.rollbackPrepare`; nothing reads
or changes a repository. Rows name changes by path alone, so a list that spans
repositories is sent one repository at a time: an empty path, a path staged twice
or unstaged twice, more than 2^20 changes, the selection
errors of `workspace.rowSelection.reduce` and unknown fields return
`invalid_request`. See `rust/fixtures/git/rollback-targets-v1.json`.

`git.reconcileDeletedSelection` accepts a repository `root` and the selected
pre-delete `changes` (`path`, two-character `status`). Under the repository
write lease, Core re-reads the selected literal paths and unstages only staged
additions or copy destinations that are now missing. Retained paths, tracked
deletions, unselected paths, and copy sources are not unstaged. Filesystem
operations may partially fail and external Git clients do not share this lease;
hosts must refresh after success or failure, and concurrent external modifications
are not an atomic snapshot. Up to 10,000 selected identities are accepted.

`git.prepareCommitSelection` accepts `repositories`, a nonempty list of up to
128 distinct repository roots and each root's selected identities (`path`,
optional `originalPath`, and two-character Git `status`). At least one selected
identity is required across all roots and the selection is limited to 10,000
identities. Hosts supply every repository whose index should be prepared,
including those with an empty selection, and check their own ChangeList ownership
before and after the call. Core checks every repository and selected identity
before writing, rechecks HEAD and index under the existing repository lease,
unstages other paths, stages selected paths only when not already staged, and
verifies the exact staged path set and previously staged selected object IDs
afterward. Selected untracked directories are expanded into observed files;
untracked embedded repositories and overlapping directory selections are
rejected, while tracked submodule gitlinks remain selectable. Paths are literal, including for ordinary `git.write`
staging. The call prepares indexes; it does not create a commit or replace the
subsequent workspace commit review. On cancellation or failure earlier writes
may already have succeeded, so hosts must refresh affected repositories. Git
clients outside Lithe do not share the lease; content changes that preserve the
same status and races after the last check are not an atomic snapshot guarantee.

### Local Git exclude plan

`git.localExcludePlan` takes a UTF-8 repository-relative Git `path` and optional
`existingBase64` (the standard padded Base64 encoding of the raw `info/exclude`
bytes, empty by default). Paths use Git's `/` separators regardless of the
client operating system, and a final `/` marks a directory. The caller can
supply `ignoreCase` from the target repository's effective `core.ignoreCase`
setting (omit it for case-sensitive matching). Invalid inputs return
`invalid_request`.

The response is `{ "addition": "..." }`. The text is empty when an exact
generated rule or its equivalent former desktop spelling is already present
and the last matching rule in the same file does not negate it. Both LF and
CRLF input lines are supported. Otherwise the response contains a root-anchored
literal rule ending in LF, preceded by LF if the current file has an
unterminated line.
Existing bytes, including comments and unrelated ignore rules, stay as they
are. The caller resolves the Git metadata location and owns reading, appending,
and any file-version check. The command performs no file I/O.
See the [shared fixture](../fixtures/git/local-exclude-plan-v1.json).

### Commit checks and message sources

`git.commitChecks` runs the checks IntelliJ IDEA runs before a commit that need
no language server. The request is `{ root, message?, rules?, todo?, paths? }`:

- `message`, when present, is checked against `rules`
  (`{ subjectLimit?, bodyLimit?, blankLine? }`, defaults 72, 72 and `true`; a
  limit of 0 turns its rule off). Lengths count Unicode scalar values. Body
  lines that start with `#` or hold no space (a long URL) are not measured.
- `todo: true` searches the added lines of the staged changes (`git diff
  --cached`, deletions and binary changes skipped) for the words `todo` and
  `fixme` in any case. Git detects renames across the full index before Core
  matches up to 10,000 literal repository-relative destination paths. An empty
  list selects all changes. A pure rename adds no findings. Names come from
  NUL-delimited Git metadata, preserving spaces, tabs and quotes. Only added
  lines count as findings, including lines starting with `++`. Context lines
  advance the one-based destination line number. The limit applies after filtering.

The response is `{ "findings": [...], "truncated": bool }`. Each finding has a
`kind`: `subjectTooLong` and `bodyLineTooLong` with `line`, `length` and
`limit`; `missingBlankLine` with `line`; `todo` with `path`, the new-file
`line` and `text` (the trimmed line, at most 200 characters). Message findings
come first, at most 20 body lines; at most 100 TODO findings are returned, and
`truncated` says more were found. Invalid paths return `invalid_request`.

`git.commitMessageSources` takes `{ root, limit? }` and returns `{ "template":
string | null, "recent": [string] }`. `template` is the file `git config --path
commit.template` names (relative to `root`, at most 64 KiB) without its `#`
comment lines and surrounding blank space, or `null` when none is configured,
readable or left. `recent` holds the messages of the latest non-merge commits
on HEAD by the configured `user.email` (every author when none is set), newest
first, trimmed and without repeats; `limit` defaults to 20 and is capped at 100.
An unborn HEAD gives an empty list. See the shared fixtures for
[checks](../fixtures/git/commit-checks-v1.json) and
[message sources](../fixtures/git/commit-message-sources-v1.json).

`git.stagedChanges` reads what the next commits contain, for readers outside
Core such as a plugin's `git/stagedChanges`; it never changes the index. The
request is `{ action, repositories: [{ root, paths? }], maximumCharacters?,
token? }`. `paths` are repository-relative, both names of a rename; absent means
every staged change and an empty list none. `action: "capture"` returns
`{ repositories: [{ root, branch?, files }], token }` in request order, the
files by path. A file is `{ path, originalPath?, changeKind, diff,
originalCharacters, truncated }`, with `omitted` (`binary` or `sensitive`)
instead of the last three when its contents are left out. `changeKind` is
`added`, `modified`, `deleted`, `renamed` or `copied`, read from the patch. The
diffs share `maximumCharacters` (Unicode scalars, 1,000–120,000, default
32,000). `sensitive` files are those whose name commonly holds credentials, the
rule of `lithe-core-rules` that commit generation also uses. `action: "check"`
takes the same `repositories` and the `token` and returns `{ isCurrent }`; a
repository that can no longer be read is not current. The token covers the
requested repositories and paths, branch, HEAD, the semantic index with its
flags, and the untruncated patch; it is a digest, not a lock. More than 1,000
files, more than 32 MiB of patches, a duplicate root and an unsafe path are
`invalid_request`. See the [shared fixture](../fixtures/git/staged-changes-v1.json).

`git.autoFetchPlan` takes `{ intervalSeconds?, elapsedSeconds?,
consecutiveFailures?, authenticationFailed? }` and reads no repository; the host
owns timers, focus and the fetch itself. `intervalSeconds` 0 or absent means
the default of 300; other values are clamped to 60–3600. `elapsedSeconds` is the
time since the last background fetch started, or since background fetching
began when none has run. Each consecutive failure doubles the wait, capped at
3600. `authenticationFailed` pauses background fetching until a fetch the user
starts succeeds, so refused credentials are never retried on a timer. The
response is `{ "intervalSeconds", "defaultIntervalSeconds", "choices": [u64],
"paused": bool, "due": bool, "delaySeconds": u64 | null }`: `choices` are the
intervals a settings page offers, `delaySeconds` is the time until the next
fetch is due (0 when `due`) and `null` while paused. Unknown fields return
`invalid_request`. See the [shared fixture](../fixtures/git/auto-fetch-plan-v1.json).

### Typed Git mutations

`git.write` accepts a typed mutation request. Its required `operation` values are
`stage`, `unstage`, `discard`, `discardAll`, `stageAll`, `commit`, `ignore`, `exclude`, `cherryPick`, `revert`,
`reset`, `undoCommit`, `editCommitMessage`, `deleteCommit`, `squashCommits`, `createBranch`, `publishBranch`,
`renameBranch`, `setUpstream`, `unsetUpstream`, `deleteBranch`, `updateBranch`, `merge`, `rebase`, `createWorktree`,
`removeWorktree`, `lockWorktree`, `unlockWorktree`, `repairWorktrees`, `pruneWorktrees`,
`fetch`, `pull`, `pullReviewed`, `push`, `pushUpdate`, `checkout`, `checkoutAndRebase`, `checkoutRevision`, `clone`, `stashPush`,
`stashApply`, `stashPop`, `stashDrop`, `deleteRemoteBranch`, `operationContinue`,
`operationAbort`, `operationSkip`, `createTag`, `deleteTag`, `addRemote`, `renameRemote`, `removeRemote`,
`setRemoteUrl`, `setRemoteUrls`, `setPushRemote`, and `setPushDefault`. Optional fields are `paths`, `reference`, `referenceKind`,
`gitReference`, `revision`, `revisions`, `name`, `message`, `lightweight`, `signed`, `remote`, `url`, `urls`, `pushUrls`, `destination`, `mode`,
`includeUntracked`, `checkout`, `amend`, `author`, `signOff`, `force`, `pushTags`, `expectedPush`, `autoStash`,
`worktreeMode`, `noCheckout`, `expectedBranch`, `expectedUpdate`, `expectedState`, `keepLocalCommits`, and `renameSources`.
The four history actions require the reviewed `expectedState` described below.
The remote operations edit the repository's remote configuration without touching the network:
`addRemote` takes the new `name` and `url`, `renameRemote` the existing `remote` and the new `name`,
`removeRemote` the `remote`, and `setRemoteUrl` the `remote` and its new fetch `url`. A name must form a
valid `refs/remotes/<name>/…` reference and a URL must be one line not starting with `-`; otherwise the
request fails with `invalid_request` before Git runs. Git's own refusals, such as adding a remote that
exists or renaming one that does not, come back as a non-zero `exitCode` with Git's output. Other
operations ignore `url`.
`setPushRemote` sets `branch.<name>.pushRemote` of the existing local branch `name`, and
`setPushDefault` sets `remote.pushDefault`, each in the repository configuration to `remote`,
which must be a configured remote; without `remote` they remove the repository-local value, and
removing an absent value succeeds. A missing branch or remote is `invalid_request`.

Remote names are exact identifiers, including leading and trailing Unicode whitespace.
Under the repository write lease, `renameRemote` returns `invalid_request` before
mutation if another configured remote has tracking refs beneath the old name.
`setRemoteUrl` changes the first raw `remote.<name>.url` in place before URL rewriting.
Later entries retain their order and all `pushurl` values remain intact. A first URL
from an include or another configuration scope returns `invalid_request` without
editing that file. See the [remote write fixture](../fixtures/git/remote-write-v1.json).
`setRemoteUrls` takes the `remote`, its nonempty ordered fetch `urls` and its ordered
`pushUrls`, and makes them the only raw `remote.<name>.url` and `remote.<name>.pushurl`
values in the repository configuration; an empty `pushUrls` removes every push URL, so
pushes go to the fetch URLs again. Each URL follows the `addRemote` rule, a list holds at
most 32 URLs and none twice, and the remote must be configured; otherwise the request
fails with `invalid_request` before Git runs. When any `url` or `pushurl` entry of the
remote comes from an include, another scope or a key without a value, the remote is not
`editable` and the request fails with `invalid_request` without editing any file. The
values are written one `git config` call at a time and the first refusal stops the
sequence and is returned. See the [remote URL fixture](../fixtures/git/remote-urls-v1.json).

`renameSources` is a nonempty subset of `paths` accepted only with `discardAll`.
Omission keeps the existing discard behavior. When supplied, the writer checks
staged rename source occupancy under the repository write lease before any Git
mutation. A conflicting entry aborts with `operationError.code: invalid_request`
and message `GIT_ROLLBACK_STALE_SELECTION`, preserving read-only Git invocations
in the response. A verified case-only alias is moved back before restoring the
original file from HEAD.

`pull` optionally accepts `expectedBranch` as a complete local `refs/heads/*`
identity for a background update whose host has already fetched. Core pins that
branch's fetched upstream commit and integrates it with local `merge --ff-only`,
`merge --no-edit`, or `rebase`, avoiding a second network wait in `git pull`.
It verifies symbolic HEAD under the repository writer lease before resolving the
upstream and again before integration; a different branch or detached HEAD fails
with `invalid_request` and does not integrate. Explicit source references and
auto-stash are incompatible with this guarded mode. Other operations reject this field. Omission preserves
existing clients. Hosts should also recheck the selected worktree after Fetch and
before invoking the guarded update, reporting `state-changed` if the checkout changed while
the request was waiting. The lease serializes Lithe writes, not external Git
clients; the final check reduces the gap and is not an external checkout lock.

The interactive current-branch Update uses `pullReviewed` after fetching
the tracked remote and running `git.pullPreflight` and `git.updatePlan`.
It requires `mode` (`ffOnly`, `merge` or `rebase`) and `expectedUpdate`,
the unmodified `updateTarget` from that preflight. An explicit source,
`expectedBranch` or auto-stash is invalid. Other operations reject
`expectedUpdate`. Older kernels reject this new operation. A host with
no target must stop instead of falling back to an unguarded pull.
Before Fetch, the host records `upstreamRemote`, `upstreamSourceRef`
and `upstreamRef` from the selected branch in `git.trackingOverview`.
A local upstream needs no Fetch. Before planning an integration, the
host compares all three fields with `updateTarget.upstreamRemote`,
`updateTarget.upstreamSourceRef` and `updateTarget.upstream` from
preflight. A changed source or destination requires a fresh Update.
If the exact mapping is unavailable (including with older kernels),
the host must not authorize integration by comparing display names.

Core compares the source, both full ref names and both commit IDs
under the write lease and again immediately before integration. The full
upstream ref must still exist. A tag whose short name is that entire
ref cannot stand in for a pruned upstream or select the fork point.
A changed checkout or upstream, a pending operation or tracked edits produce
`git_checkout_changed` (possibly in `operationError`). The host discards
the old confirmation. Ignored files the integration would overwrite also
block it, including file-to-directory and directory-to-file replacements.
At initial checkout Git retains its own refusal for visible untracked
files. A new base or an intermediate commit can change `.gitignore`.
Rebase therefore protects **all untracked files** at replay destinations,
including additions removed later. Git can relocate local additions
after an upstream directory move or upstream additions during a local
directory move, even if a later patch restores the original name.
During a linear replay, only patches that both remove a directory and add a
file or gitlink contribute possible local moves. A later patch that only
restores a gitlink cannot supply a destination for a separate rename.
Both directions share one bounded search for possible destinations.
A move into the repository root can retain nested directory names.
For example, moving `src/lib/file` to `lib/file` can also move `src/note`
to `note`. Moving `src/file` to `dest/file` leaves a root `note` alone.
The search includes files inside untracked nested repositories, which Git can
report as a single directory. Unrelated untracked files remain allowed.
Core checks existing entries against the index and verifies the identity
of a tracked alias before permitting a case-only rename.
The replay scan covers the entire repository, including root commits
and requests from a subdirectory, regardless of Git log preferences.
Git can skip a duplicate patch or replay parallel histories in sequence.
Core checks possible directory moves against the inverse changes of
earlier patches and the differences along each merge parent, even if
the final trees agree. On a linear branch a skipped patch can affect a
later addition, but not its own additions or those of an earlier patch.
The merge itself counts as a write only when
`rebase.rebaseMerges` asks Git to recreate it. These checks also
apply to `pushUpdate`. An ambiguous collision or incomplete scan stops
the operation.
The scan respects the Git output budget, 100,000 commit records and
a 32 MiB budget for comparisons of nested directory paths. The lease orders Lithe
writes only. Other Git clients can still race Git's own checkout and
index locks.

The integration uses the reviewed commit ID without fetching the parent
repository again. Merge honors `pull.ff`, including `false` on a linear
history. Rebase uses the upstream reflog fork point to avoid replaying
commits dropped upstream, and fast-forwards a linear history. Rebase
temporarily overrides `rebase.updateRefs` to keep all other local
branches at their existing commits. With `submodule.recurse` enabled,
a successful integration updates populated submodules recursively with
checkout or rebase. Even without recursion, a file, symlink or tree
that would replace a gitlink or one of its parent directories requires
an empty or absent checkout. Other gitlink updates and plain removals
do not trigger this restriction. A nonrecursive replay may remove and
restore a gitlink at the same path if no intermediate write replaces
the checkout. This includes inferred directory moves to the checkout,
its parent, or a path inside it. A pointer removed by the initial checkout
or by a replayed patch can leave files behind even though the parent's
untracked-file listing still omits them.

When comparing the target tree with HEAD, Core requires
UTF-8 names for writes and removed gitlinks. An ordinary file deletion
alone needs no path decoding.

Before moving the parent, Core rejects changed submodule checkouts. Each selected checkout is checked independently
for staged and unstaged edits, including changes hidden by
`submodule.*.ignore`. The same initial checkout and replay checks
protect files in active, registered submodules and their nested checkouts. The checks use the merge result tree when Git
can preview it faithfully and the checkout base for rebase. A replay
that writes `.gitmodules` can restore local registrations, so the check
includes both the base and the current mappings in that case. A changed
module name cannot hide a difference between the current index gitlink
and the child HEAD. A registration without a populated checkout needs
no initialization. Core skips inactive and unregistered modules. Git on
the execution host evaluates the complete `submodule.active` pathspec
list, limited to 16 KiB including separators. Configuration keys, refs,
index entries and tree paths retain their stored Unicode spelling during
these queries, even on macOS. Worktree checks and writes keep Git's
normal filesystem behavior. A first gitlink or a rule that depends on
changing attributes can require a conservative check.
Safety checks read settings in the same scope as the Git command they
guard. On both local and SSH hosts, `GIT_CONFIG` remains in effect for
ordinary queries. Only the relevant child process drops it for explicit
`--local` and `--global` configuration reads and saves (including
repository Fetch preferences), configuration blobs,
named Fetch validation, and the settings Git uses during integration,
including `pull.ff` and `submodule.recurse`. The SSH login environment is
unchanged. A named Fetch still requires a configured, nonempty URL.
If a needed submodule commit is unavailable locally, its destinations
and registrations are unknown. Core checks every populated index gitlink
below it even when its current registration is missing or inactive.
Ignored files in these checkouts block the update until the commit is
fetched. For submodule rebase any untracked file there can be at risk
and blocks the update. A scan exceeding 10,000 submodules stops. Locally recorded submodule changes block recursive
rebase. A failed submodule update is reported even though the parent
may have advanced. See the
[write fixture](../fixtures/git/write.json).

`pushUpdate` updates the checked-out branch whose push was rejected as
`updatable`, then pushes it again, all under one writer lease. It requires the
local branch as `gitReference` and `mode` `merge` or `rebase`, and accepts
`autoStash`, `pushTags`, `pushTarget`, `checkSubmodules`, and
`keepLocalCommits`. Core fails with `invalid_request` before changing anything
when `mode` is missing or another value, when `keepLocalCommits` is set with
`rebase` (another repository's unpushed commit records the local commits, which
a rebase would replace), when the branch is not checked out, when a merge,
rebase, cherry-pick, or revert is in progress, or when a divergent destination
has no `pushTarget`. It then resolves the push destination like `push` and
fetches only that branch into its remote-tracking ref
(`fetch --no-tags --no-prune --no-prune-tags --no-write-fetch-head <r> +refs/heads/<b>:refs/remotes/<r>/<b>`),
so no tag is followed and `fetch.prune` or `fetch.pruneTags` cannot remove
local refs. Unless the branch already contains the fetched commit, it runs
`merge --no-edit --no-overwrite-ignore` (titled `Merge remote-tracking branch '<r>/<b>'`)
or `rebase` onto that remote-tracking ref, which conflict markers then name.
Before integrating it stops with `invalid_request`, changing nothing, when
local tracked changes exist without `autoStash`; when the integration would
write a path the checked-out branch does not track over an ignored file in the
working tree (`details` lists the paths); or when the checked-out branch or the operation
state changed after the request was checked, for example by Git in a terminal
during the Fetch. Git would overwrite those ignored files without asking (a
merge commit ignores `--no-overwrite-ignore`) and autostash never saves them.
For `rebase` every path the remote branch tracks counts, because Git checks
that branch out before replaying local commits. For `merge` only the paths the
merge result adds count, computed with `merge-tree --write-tree`, so a file a
local commit stopped tracking is kept unless the remote changed it too.
The preview passes simple `-X` strategy options in
`branch.<name>.mergeOptions` to `merge-tree` and includes the remote
tree as an additional candidate when branch options are set.
A custom `pull.twohead` strategy, options that cannot be interpreted
safely, or an older Git may prevent a faithful preview. In that case
an update over ignored files or with recursive submodules stops before
integration. The same preview rules apply to `pullReviewed`.
`autoStash` passes Git's `--autostash`, so Git keeps the stash
through a conflict and restores it when the operation is continued or aborted.
A failed Fetch or integration returns Git's own result and exit code, including
an integration Git refuses before any conflict, such as one that would
overwrite an untracked file. An integration stopped by conflicts
returns `pushUpdate: { outcome: "conflicts", operation }` with the
`git.operationState` shape, and nothing is pushed. The host lets the user
resolve them and complete the operation with `operationContinue`, then sends the
same `pushUpdate`, which finds the fetched commit already contained and only
pushes. Nothing is pushed either while paths are unmerged outside an operation:
Git completes a merge or rebase and then may fail to restore the autostash,
exiting zero with the user's changes conflicted and the stash entry kept. That
returns a nonzero `exitCode` with `pushUpdate: { outcome: "unresolvedConflicts",
operation }` (an empty `kind`), plus `stashRestore` naming the kept entry when
this request's autostash produced it; once the paths are resolved, the same
`pushUpdate` pushes. A successful push returns `pushUpdate: { outcome: "pushed" }`; a push
refused again returns `git_push_rejected`, and the host asks before trying
again rather than looping.

The core validates pathspecs, revisions, branch names, references, reset modes,
stash references, and operation-specific required fields before invoking Git.
`setUpstream` requires a typed remote `gitReference` and passes its complete
`refs/remotes/*` identity to Git, so a same-named local branch cannot make the
upstream ambiguous. `createWorktree` accepts `worktreeMode` values `newBranch`
(the backward-compatible default), `existingBranch`, and `detached`.
`newBranch` requires `name` and a typed `gitReference`, with an optional
`revision` override. A remote base without a revision override uses one
`git worktree add --track -b` mutation so creation and tracking have one Git
outcome. Explicit revisions resolve to immutable OIDs and use `--no-track`;
local and tag bases also use `--no-track`, independently of
`branch.autoSetupMerge`. `existingBranch`
requires a typed local branch and rejects `name` and `revision`; it passes the
validated branch identity without `-b`, leaving Git to reject an already
occupied branch. `detached` rejects `name` and requires a typed reference or
`revision` (the latter takes precedence), resolves it to an immutable commit,
and uses `--detach`. Independent `noCheckout: true` adds `--no-checkout` in
every mode; its default is false, and legacy `checkout` does not control
worktree file population. Examples are in
`rust/fixtures/git/worktree-creation-v1.json`. Worktree mutations re-read Git's
registered list before invoking Git, and each refusal has its own
`operationError.code`, so hosts explain it without matching messages:

| Code | Operations | Meaning |
| --- | --- | --- |
| `git_worktree_not_registered` | `removeWorktree`, `lockWorktree`, `unlockWorktree` | `destination` is not a registered worktree; the host's list is stale and should be re-read |
| `git_worktree_primary` | `removeWorktree`, `lockWorktree`, `unlockWorktree` | `destination` is the primary worktree, which Git can neither remove, lock nor unlock; checked before the next two |
| `git_worktree_current` | `removeWorktree` | `destination` is the worktree the request was made from; another worktree of the repository can remove it |
| `git_worktree_locked` | `removeWorktree` | the worktree is locked; unlocking it first allows the removal |
| `git_worktree_has_changes` | `removeWorktree` without `force` | Git refused because the checkout has modified or untracked files; `force: true` removes them with the checkout |

`git_worktree_has_changes` is recognised from Git's fixed C-locale refusal
(`contains modified or untracked files`) on a failed, unforced removal; its
`message` is the first stderr line and `details` the combined output. Other Git
refusals, such as a worktree containing submodules, keep the plain process
failure. A malformed `destination` (empty, starting with `-`, or containing
control characters) stays `invalid_request`.
`repairWorktrees` refreshes administrative links after a repository or worktree
has moved. `pruneWorktrees` removes registrations whose checkout is already missing and
does not recursively delete an arbitrary directory.

`updateBranch` requires a typed, non-current local `gitReference`. Core resolves
that branch's configured remote upstream and performs an atomic Fetch that
refreshes the remote-tracking ref and fast-forwards the local branch without
switching HEAD; it leaves `FETCH_HEAD` untouched. Git rejects diverged branches and branches checked out by any
worktree, so the operation cannot discard local commits or mutate another active
checkout.
Successful process launch returns `{ "arguments": string[], "output": string,
"stdout": string, "stderr": string, "exitCode": number, "invocations":
GitCommandInvocation[], "operationError": CoreError?, "stashRestore":
GitStashRestore?, "historyRewrite": GitHistoryRewriteResult?, "warnings": GitOperationWarning[] }`
even when Git exits non-zero.
`GitOperationWarning` is `{ "code": string, "message": string, "details"?: string }`
and reports a non-fatal follow-up failure after the requested mutation already
succeeded. Platform clients must retain the successful operation outcome while
presenting the warning. The top-level process fields
normally describe the final subprocess, and `output` is that subprocess's
`stdout` followed by `stderr`. `invocations` records every Git subprocess for
composite operations such as `discardAll` and Smart Checkout in execution
order; each item contains the exact argument vector (excluding the executable
name), separate streams, and exit code. A follow-up validation or probe failure
after Git has started is returned in `operationError` alongside the retained
trace. A stash restore conflict is a logical operation failure represented by
`stashRestore`, even when a later diagnostic invocation exits successfully.
Consumers must therefore consider `operationError` and `stashRestore` in
addition to the compatibility `exitCode`. The shared compatibility fixtures are
`rust/fixtures/git/command-response-v1.json` and
`rust/fixtures/git/command-error-response-v1.json`. Invalid arguments found
before any Git subprocess use the standard `invalid_request` error envelope.
`checkout` uses `referenceKind` values
`local`, `remote`, or `tag`. A remote checkout creates its tracking local branch
when missing, or fast-forwards an existing matching tracking branch to the selected
fetched remote commit. This also updates an already-current local branch and
succeeds when it is already aligned. It does not Fetch again or create merge
commits. Local-only commits (ahead or diverged) block the operation before a switch
or automatic stash; `force` discards working changes, never committed history.
Blocking working changes and another worktree's branch ownership remain protected.
The selected remote commit is pinned and branch identity is rechecked before
integration. A composite checkout may switch successfully before a later integration
or stash restore fails, so consumers refresh repository state after either outcome.
Local checkout and `checkoutAndRebase` retain their existing policies. Scenarios are
in `rust/fixtures/git/remote-checkout-v1.json`.
`clone` uses `remote` as its source and
`destination` as its target path. `publishBranch` validates `name`, creates
and checks out that branch at a detached HEAD when needed, then pushes it with
an upstream. If the push fails, the local branch is intentionally retained so
the user can fix credentials or connectivity and retry without losing commits.

`git.pushPreview` accepts `root`, an optional complete local `gitReference` or
legacy `reference`, an optional bounded `limit`, `pushTags`, and an optional
`pushTarget`. It returns `localBranch`,
`localHead`, `remote`, `remoteBranch`, `targetKind`, `createsRemoteBranch`,
nullable `remoteTrackingOid`, nullable `upstream`, exact reviewed `tags`,
`commits`, and `hasMore` using `rust/fixtures/git/push-preview-v1.json`.
`targetKind` describes how `remoteBranch` relates to the local branch:
`tracking` when both names match, `publish` when the branch has no upstream on the
selected remote and will be published under its own name, and `divergent` when the
upstream branch has a different name. `createsRemoteBranch` reports whether
`remoteBranch` is still absent on the remote. The push destination follows
`branch.<name>.pushRemote`, then `remote.pushDefault`, the configured upstream
remote, `branch.<name>.remote`, and finally `origin` or the first configured
remote. An upstream only names the destination when it lives on the selected
remote, so a `pushRemote` or `remote.pushDefault` override falls back to the
same-named branch on that remote. A destination without a fetched tracking
reference previews commits not reachable from that remote. A reviewed `push`
mutation sends these resolved fields back as `expectedPush`; Core rejects a stale
local tip, destination, or tracking OID before starting Git. An optional
`expectedPush.targetKind` is compared only when the caller supplies it, so a
caller that predates target kinds keeps its previous behaviour instead of being
rejected as stale.

A `divergent` destination is never pushed implicitly. `pushTarget` accepts
`publish` (send the branch to its same-named remote branch and repoint the upstream
there after a successful push) or `upstream` (keep the differently named upstream
branch, which is the only case allowed to update it, and leave the tracking
configuration untouched). `git.pushPreview` and `push` resolve the destination
through the same function with the same `pushTarget`, so the preview describes the
branch, tracking OID and commits that choice would update, and a reviewed push is
validated against exactly that destination. A client therefore previews with the
choice, shows the result, and pushes with the same `pushTarget` and the
`expectedPush` taken from that preview; a tracking configuration that moves in
between is rejected as stale. Without `pushTarget`, a `divergent` preview reports
the same-named destination and `push` rejects the request with `invalid_request`.
`pushTarget` is ignored for branches that are not `divergent`.
`force` binds
`--force-with-lease` to the reviewed destination OID when `expectedPush` is
present, and Core also validates the reviewed tag identities; `pushTags` accepts
`none`, `all`, or `reachable` and maps to no tag option, `--tags`, or
`--follow-tags` respectively. Legacy push callers may omit `expectedPush`. A
reviewed push uses the preview's immutable `localHead` OID as the refspec source,
so a repository change after validation cannot add unreviewed commits to the
operation. Because Git cannot infer an upstream from an OID source, Core
explicitly configures the reviewed local branch after a successful first push.

`git.workspacePushPreview` reviews pushing several repositories at once, like
IntelliJ IDEA's Push dialog, which lists every repository of a project with what
it would push. It accepts `repositories: [{ id, root }]` (the bindings
`git.workspaceCommitPrepare` takes, at most 10,000, IDs unique), an optional
`limit` (default 100) and `pushTags` applied to every preview, and optional
`pushTargets: { <repository-id>: "publish" | "upstream" }` for divergent
upstreams. It returns `{ repositories: [{ id, state, branch?, preview?,
needsTarget, records, detail? }] }` with one entry per binding. `state` is
`ready` (commits to send, or the remote branch does not exist yet), `upToDate`,
`noRemote` (no remote configured), `emptyRepository` (the branch has no commit),
`detachedHead`, or `failed` (the root is not a readable repository, or Git could
not resolve the destination; `detail` carries Core's message and Git's output).
`branch` is the checked-out branch's short name, absent when HEAD is detached or
the repository could not be read. `preview` is present for `ready` and
`upToDate` and is exactly the `git.pushPreview` of that branch with the same
`limit`, `pushTags` and `pushTarget`; a client pushes a repository with `git.write`
`push`, that preview as `expectedPush`, the same `pushTags` and `pushTarget`, and
`checkSubmodules: true`. `needsTarget` is true when the upstream has a different
name (`targetKind: divergent`) and `pushTargets` gave that repository no
destination; such a push is refused until the client previews again with one.
The list is in push order: a repository comes after every listed repository it
records as a gitlink, otherwise in request order, using the relations
`git.workspaceCommitPrepare` orders commits by. `records` names those listed
submodules, so a client skips a parent whose submodule push failed instead of
letting `--recurse-submodules=check` refuse it. A failed repository does not fail
the request; duplicate IDs, more than 10,000 repositories, an unsupported
`pushTags`, a `pushTargets` key that names no listed repository, unknown fields,
or a gitlink cycle return `invalid_request`. Repositories are read one after
another, nothing is fetched and nothing is written.

New reference-based workflows send `gitReference` as `{ "fullName": string,
"shortName": string, "kind": "local" | "remote" | "tag" }`. Core verifies
that all three fields describe the same namespace and validates the full ref
with Git. The legacy `reference` and `referenceKind` fields remain accepted for
existing platform calls. `checkoutAndRebase` requires a local or remote branch
reference and a completely clean worktree; Core records the current local
branch before switching and rebases the checked-out branch onto that original
branch. A dirty tree or detached HEAD is rejected before checkout begins. When
remote checkout finds an existing same-named local branch, Core uses it only if
its configured upstream is the selected complete remote reference.

`pull` without an explicit reference retains current-upstream behavior. An
explicit remote reference may use either the preferred `gitReference` shape or
the legacy `reference` plus `referenceKind: "remote"` fields. Core validates and
safely splits `refs/remotes/<remote>/<branch>` against configured remote names,
then invokes pull with the explicit remote and branch using `mode` `ffOnly`,
`merge`, or `rebase`. Platforms must not parse the remote reference or construct
these Git arguments themselves.

`deleteRemoteBranch` requires a complete remote `gitReference`. Core resolves
the configured remote with longest-prefix matching and invokes a structured
remote branch deletion; platforms must not split `shortName` themselves.

When `commit` includes `paths`, Core stages the complete working-tree state of
those paths, including untracked files and deletions, then commits only those
paths. Other paths already present in the index remain staged and are not part
of the new commit. Core checks conflict markers after preparing that final
snapshot in an isolated temporary index initialized from the operation's HEAD
tree. The real index is not changed on any
staging, validation, hook, signing, or commit failure; successful commits
reconcile only the selected paths, preserving unrelated staging created while
the operation ran. Selected paths used to prepare and reconcile the snapshot
are passed to Git over NUL-delimited stdin with `--pathspec-from-file`, avoiding
platform command-line limits and preserving rename source/destination identity.
`git.diff` accepts `worktreeSnapshot: true` to review that same complete
working-tree snapshot against `HEAD` through an isolated temporary index. This
mode includes staged, unstaged, untracked, deleted, and same-path recreated
files without reading or mutating the real index and cannot be combined with
other diff reference modes.
A `commit` request without `paths` retains
the legacy behavior of committing the existing index. `commit` also accepts
`author`, the commit's author as an exact `Name <email>` (a name without
surrounding spaces, one space and a nonempty email between angle brackets, with
no whitespace in the email and no line breaks), passed as `--author`; the
committer stays the configured identity. Any other value fails with
`git_commit_author_invalid` before Git runs, because Git would read it as a
pattern selecting an earlier author. `signOff: true` adds `--signoff`, a
`Signed-off-by` trailer for the committer. Both apply with or without `paths`
and with `amend`. Logs show the author as `--author=<author>`; the execution
events keep the actual argument. `ignore` appends root-anchored patterns to the
repository's top-level `.gitignore`; `exclude` appends the same patterns to the
worktree-aware Git metadata path for `info/exclude`. Both ignore operations
preserve existing content, escape Git pattern characters, de-duplicate rules,
and interpret a trailing `/` as a directory rule.

`cherryPick`, `revert`, and `reset` each require `revision`: a non-empty commit-ish
that does not begin with `-` and contains no NUL character, or the request fails
with `invalid_request` before Git runs. `cherryPick` runs `git cherry-pick <revision>`
and `revert` runs `git revert --no-edit <revision>`; both commit on the current
branch. `reset` moves the current branch to `revision` with `mode` `--soft`,
`--mixed`, or `--hard`; an absent `mode` means `--mixed`, and any other value fails
with `invalid_request`. All three return the normal Git process result. A
cherry-pick or revert that stops on conflicts leaves the operation active: the
result has a nonzero `exitCode`, `git.operationState` reports `cherryPick` or
`revert` with the conflicted paths, and the caller finishes it with
`operationContinue` or `operationAbort`. Hosts check `git.integrationPreflight`
before either operation to name the local changes it would overwrite.

`editCommitMessage` rebuilds the selected commit and its later first-parent
descendants with the new `message`. `squashCommits` requires at least two
distinct, contiguous `revisions`, uses the newest selected tree, and rebuilds
later descendants. Both preserve commit author and committer attribution and
atomically update the checked-out branch reference. `deleteCommit` drops a
non-root commit and replays later commits; deleting HEAD resets to its parent.
All three operations reject a dirty worktree, detached HEAD, an active Git
operation, a target outside the current branch's first-parent chain, a rewrite
range containing a merge commit, or any rewritten commit reachable from
`refs/remotes`. They also reject any signed commit in the affected range, so
the existing unsigned `commit-tree` execution cannot silently strip a signature.
Their complete messages must be UTF-8. Root-commit message edits and squash
ranges that include the root remain supported; root deletion is rejected.

`undoCommit` accepts one `revision` that must resolve to the checked-out local
branch's HEAD with exactly one parent. It atomically moves that branch to the
parent while preserving the index bytes and working files, including existing
staged, unstaged, and untracked edits. It rejects root and merge commits,
detached HEAD, unresolved conflicts, an active Git operation, and a HEAD known
to be reachable from remote-tracking refs. Undo may preserve a signed HEAD
because it moves a ref without reconstructing or modifying that commit object.

Native interactive rebases use the dedicated preview/start/session/control
contract in [git-rebase-session.md](git-rebase-session.md). The base selected
for “Rebase from Here” remains unchanged; only its successors are rewritten.

`git.historyActionCapabilities` accepts `{root, revisions}` with at most 1,000
full SHA-1 or SHA-256 commit identities and returns `head`, `canCherryPick`,
`canUndo`, and `canSquash`. It resolves actual checkout HEAD rather than a
visible or paginated row. Undo requires a checked-out branch and a HEAD with
exactly one parent; squash requires a distinct contiguous selection on that
branch's first-parent history within the latest 1,000 commits. Cherry-pick is
only offered for a different existing commit. These are structural menu hints,
not permission to mutate: `git.historyRewritePreview` still checks worktree,
operation state, unsupported commits, published history, and the reviewed
snapshot. Clients cancel and discard stale results when the menu closes,
selection or repository changes, or the history is refreshed. See
`rust/fixtures/git/history-action-capabilities-v1.json`.

`git.historyRewritePreview` accepts `{ "root": string, "operation": string,
"revisions": string[] }` for those four operations. It returns `operation`,
`allowed`, `blockers` (`{ "code": string, "message": string }[]`), nullable
`branch` and `head`, `selectedCommits`, `affectedCommits`, `suggestedMessage`,
and nullable `expectedState`. Each commit has a full `hash`, `parents`, and its
complete, untrimmed `message`; both commit lists are oldest first, independently
of UI sorting, filtering, or pagination. Squash's suggested message combines
all selected messages in that order. The preview permits at most 1000 affected
commits; an out-of-range selection is explicitly blocked rather than truncated.
`affectedCommits` covers later descendants whose OIDs change as well as the
selection. Remote reachability uses local `refs/remotes`, including descendants;
it is not a live server claim that a commit has never been published.

An actionable preview contains `expectedState` as `{ "branch": string,
"head": string, "stateToken": string, "operation": string, "revisions": string[] }`.
Callers return this object unchanged in `git.write`, using its selected full
OIDs in the normal `revision` or `revisions` fields. The optional edited
`message` is separately validated without silently trimming its contents.
Core normalizes subdirectory roots to the repository root. Its opaque token
covers checkout identity and symbolic HEAD, local/remote/tag refs, exact index
contents, working-file diffs, untracked-file contents, and active operation
state. Core repeats eligibility and snapshot checks before preparation and
again before the expected-OID ref update. Changed previews fail with
`invalid_request` and a stale-preview message. Typed Git writers, including
index patch operations, share a repository-wide in-process lease across linked
worktrees; external Git writers remain subject to snapshot and OID checks.

Before altering the branch, Core creates a persistent ref beneath
`refs/lithe/history-recovery/` at the original HEAD. Its reflog records the
operation, original branch and HEAD so the point remains attributable after a
process restart. At most the newest 20 recovery refs are retained after
successful cleanup; cleanup failure is explicit. These internal refs are
excluded from ordinary reference lists and unfiltered Git history, including
decorations. A host can use the recovery OID/ref with the existing `createBranch`
operation to preserve or inspect the old history without resetting working files.

After a recovery point exists, the response retains `historyRewrite` as
`{ "operation": string, "branch": string, "originalHead": string, "newHead":
string | null, "recoveryReference": string, "mutationApplied": boolean,
"outcomeKnown": boolean, "worktreeRefresh": "notNeeded" | "ready" | "failed" }`.
`newHead` is the prepared target when one exists, even if its installation failed.
`mutationApplied` is true only after successful installation or observation;
when interrupted outcome inspection also fails, `outcomeKnown` is false and
the user must inspect recovery before retrying. Clients must not infer that
nothing happened from a cancellation or generic error. Drop replays against an
isolated index before moving the ref; replay failure leaves real checkout state
unchanged. After a successful ref update, a guarded two-tree checkout refresh
does not move HEAD again. Refresh failure yields `git_worktree_refresh_failed`
while preserving `mutationApplied: true` and the recovery point. For these
structured responses, compatibility process fields describe the authoritative
mutation result instead of a later recovery-cleanup subprocess; diagnostics
remain available in `invocations`, `operationError`, and `warnings`.
The compatibility fixture is `rust/fixtures/git/history-rewrite-v1.json`.

`createTag` uses `name` for the new tag, `revision` as its target commit or
revision, and an optional `message`: when the field is present (including an
empty value), it creates an annotated tag (`git tag -a`); an absent field
creates a lightweight tag. UI callers trim new user-entered messages. Core
passes the supplied annotation with verbatim cleanup so restore preserves
CRLF and trailing blank lines, and an explicit empty value preserves an empty
annotated tag. Two optional typed fields refine that legacy choice:
`lightweight: true` forces a lightweight tag with `--no-sign`, overriding
`tag.gpgSign`, and rejects a non-blank `message` or `signed: true` with
`invalid_request` and the stable message
`Lightweight tags cannot include a message or signature` before any
subprocess; `signed: true` adds `-s`, which creates a signed annotated tag
when a message is present. Omitting both fields preserves the existing
behavior, so callers that predate the fields are unaffected. The argument
matrix is pinned by `rust/fixtures/git/tag-write-v1.json`.
Tag names must satisfy the `git check-ref-format` refname rules and must not
begin with a dash; `rust/fixtures/git/tag-names.json` pins the boundary cases
for Core and host-side validation. Before invoking Git, `createTag` probes the
repository so a duplicate tag (`A tag named '<name>' already exists`) and an unresolvable
non-commit target (`Could not resolve tag target '<rev>'`) fail with stable
`invalid_request` messages instead of localized Git output. `deleteTag` uses
`name` and removes `refs/tags/<name>`; a missing tag fails with
`The tag '<name>' does not exist`. On success the response carries a
structured `tagDeletion` record — `{ "name": string, "deletedTarget": string,
"kind": "lightweight" | "annotated", "message": string? }` — where
`deletedTarget` is the peeled commit the deleted ref resolved to and
`message` is the original annotation with its line breaks preserved. Hosts
can rebuild the tag by replaying `createTag` with `name`, `deletedTarget`,
and `message`; the tagger identity and timestamp are intentionally not
preserved. Deletion supplies the observed unpeeled object ID to `update-ref`,
so a concurrent force-update fails atomically instead of deleting new state and
returning a stale recovery target. `deleteBranch` applies the same expected-OID
guard after checking the branch is fully merged and not checked out. An unmerged
branch returns `operationError.code: git_branch_not_merged`; its `details` is a
JSON string `{ "name": string, "expectedTarget": string }` containing the exact
branch tip. Hosts must offer a separate explicit destructive confirmation before
retrying `deleteBranch` with `force: true` and that `expectedTarget`. Force only
bypasses merge validation: the current branch and any branch checked out in a
worktree remain protected. `expectedTarget` must be a full 40- or 64-digit hex
object ID and is mandatory with force (`invalid_request` otherwise). A changed
target returns `git_branch_changed`; hosts must discard the old confirmation and
ask the user to restart deletion. Even after validation, the atomic expected-OID
guard prevents deleting a concurrent update. Omitted `force` retains ordinary safe
deletion. The compatibility fixture is `rust/fixtures/git/branch-delete-v1.json`.
On success, deletion carries a structured `branchDeletion` record —
`{ "name": string, "deletedTarget": string }` — so hosts can offer to
recreate the branch at its previous commit; a missing branch fails with
`The branch '<name>' does not exist`. If the ref deletion succeeds but branch
configuration cleanup fails, the response contains both `branchDeletion` and a
`branch_config_cleanup_failed` warning; hosts must preserve the Restore action while surfacing the
cleanup diagnostic.

`operationContinue`, `operationAbort`, and `operationSkip` inspect Git metadata
to select the active merge, rebase, cherry-pick, or revert instead of accepting
an operation kind from the caller. Continue is rejected while conflicted paths
remain, and skip is supported only for a rebase. All three return the normal
Git process result when Git is invoked;
an absent or unsupported operation state uses the `invalid_request` envelope.

`git.checkoutPreflight` accepts `{ "root": string, "reference": string }` or
the preferred `{ "root": string, "gitReference": GitReference }` shape and
returns `{ "blockingPaths": string[] }`. The sorted, de-duplicated result
contains tracked paths that are both locally modified and different between
HEAD and the target, plus untracked paths that the target reference tracks.

`git.pullPreflight` accepts `{ "root": string }` and returns `upstream` as a
string or `null`, numeric `ahead` and `behind` counts, `diverged`, and
`hasLocalChanges`. When the current branch has a fetched upstream, it
also returns `updateTarget` with the full local `branch` and `upstream`
reference names and their respective full `head` and `upstreamHead`
commit IDs. The target's `upstreamRemote` and `upstreamSourceRef` identify
the source Git resolves for that upstream in the same form as
`git.trackingOverview`. Git reports these fields together with the
current branch and tracking ref. Core refuses undecodable identities.
The counts compare those exact commits without fetching.
`diverged` is true only when both counts are non-zero. `hasLocalChanges` checks
tracked changes and excludes untracked files. A branch with no configured
upstream returns `null`, zero counts, and `diverged: false`, and still reports
`hasLocalChanges` and `configuredStrategy`.
`configuredStrategy` is `"rebase"` when `pull.rebase` is true, `"ffOnly"` when
`pull.ff` is `only`, `"merge"` when `pull.ff` or `pull.rebase` is false, and
`null` when Git is not configured for a strategy. `branch.<name>.rebase` of the
checked-out branch replaces `pull.rebase` when set, as it does for `git pull`.

`git.updatePlan` is a pure planner; it never starts Git. `{ "stage": "route",
"branch": { "fullName", "upstream", "isCurrent" }, "worktrees": [{ "path",
"branch", "isCurrent" }] }` returns `blocked`, `fastForwardReference`, or
`inspect` with the `checkout` worktree (or `null` for the request root), the
`expectedBranch`, and whether the user may be asked. `{ "stage": "inspect",
"preflight", "interactive", "explicitSource"?, "strategy"?, "confirmation"? }`
returns `blocked` (`noUpstream`, `localChanges`, `upToDate`, `notFastForward`,
`stateChanged`), `chooseStrategy`, or `pull` with the mode for `git.write`.
When either preflight includes `updateTarget`, confirmation requires identical
targets even if a force-push or amend left both counts unchanged. Older
hosts that omit the field on both sides retain the previous comparison.
The planner also accepts older targets without source information.
They cannot confirm a target with a source or authorize `pullReviewed`.
The strategy is the user's choice, else the preflight's `configuredStrategy`,
else `ffOnly`; a diverged history that would need `ffOnly` asks when
`interactive` and is refused otherwise. `{ "stage": "defaultStrategy",
"preflight", "fastForwardPossible" }` returns the strategy a Pull dialog
preselects. `{ "stage": "pushRejected", "preflight", "branchCheckedOut",
"keepLocalCommits"?, "autoUpdate"? }` plans the Update after a push rejected as
`updatable`: `blocked` (`notCheckedOut`), `confirmPushUpdate` with the
`strategies` to offer (`merge` alone when `keepLocalCommits`), the
`defaultStrategy` to preselect (the configured one when offered, else `merge`)
and `autoStash` (tracked local changes will be stashed), or `pushUpdate` with
the strategy to run at once. It asks unless `autoUpdate` is set, and even then
when local changes would be stashed or a configured `rebase` is not offered.
`rust/fixtures/git/update-plan-v1.json` defines the rules.

`git.historyWindow` is a pure planner over commit identities in display order.
`refreshPlan` returns the first-page `limit`: with `preserveLoaded` it is at
least the loaded count, so a refresh never shrinks a deep window. `extendPlan`
returns the `extensionLimit` that keeps the previous tail loaded after new
commits appeared at the head. `mergePage` returns the `append` positions of a
page that are not yet in the window and whether `hasMore`, bounded to 5000
commits. `reconcileSelection` returns the retained `selected` identities in
window order plus `focused` and `anchor`, falling back to the first loaded
commit. `rust/fixtures/git/history-window-v1.json` defines the rules.

`git.graphProjection` is a pure projection of one loaded history window; it never
starts Git. The request is `{ "commits": [{ "hash", "parentHashes", "decorations" }],
"remoteNames"?, "repositoryCommits"?, "visibleHashes"?, "displayMode"?,
"currentBranch"?, "checkedOutHeads"? }`: `commits` are in Git's child-before-parent order, `remoteNames`
are the remote short names that type a bare remote-tracking decoration,
`repositoryCommits` is the complete repository window that fixes the permanent layout
(ignored unless it is unique and covers every scoped commit), `visibleHashes` applies
a filter (omit it to show every commit), `displayMode` is `compact` (default) or
`expanded`, and `currentBranch` asks for the ancestry of that local branch. A log that
lists the commits of several repositories (`git.workspaceHistoryMerge`) sends
`checkedOutHeads: true` instead: the ancestry starts at every commit decorated as a
checked-out branch (`HEAD -> name`), the current branch of each repository, as IDEA's
current-branch highlighter reads the branch of each commit's own root; a detached `HEAD`
starts none, even on a commit that also carries a branch. A request with both
`currentBranch` and `checkedOutHeads: true` fails with `invalid_request`. Hosts call
it once per loaded window, never per commit, and recompute the whole window when a page
is appended or the history refreshes; lanes depend on every loaded edge, and a head
fragment's color ID is the wrapping 32-bit hash `h = 31 * h + unit` over the UTF-16
units of its principal reference name (the value IDEA's `GraphColorManagerImpl` uses), so a
named branch keeps its color across pages. The response is `{ "version", "rows",
"laneCount", "recommendedLaneCount", "hasMissingParents", "currentBranchHashes" }`.
Each visible row carries `commitHash`, integer `lane` and `laneCount`, a signed
`colorId`, `layoutIndex`, `incomingLaneColors`, `parentEdges` (`id`, `parentHash`,
`targetLane`, `colorId`, `isMissing`, `isDotted`), typed `labels`, and
`printElements` (the up and down half-edges with `position`, `adjacentPosition`,
`colorId`, `isDotted`, `isMissing`, `hasArrow`, `isTerminal`, `targetHash`, and
`hoverChain`). Every half-edge in a contiguous unbranched path has the same positive
`hoverChain`, scoped to this projection. A row has that field when its commit has one
visible child and its only parent route has a loaded visible endpoint. Branch
points, merges, and endpoints split paths and omit the row field. A missing-parent
route has its own ID. Hosts own
pixels, curves, and the mapping from a color ID to a theme color; `colorId` `0` means
an unreferenced fragment. Requests over 100,000 commits, the largest Git Log a
`git.historyPage` stream reads, fail with `invalid_request`.
`rust/fixtures/git/graph-projection-v1.json` defines the rules and
`rust/fixtures/git/graph-idea/` holds the pinned IntelliJ oracles.

`git.changedFileGroups` groups the changed files of a commit, a stash or a shelf
by folder; it never starts Git. The request is `{ "paths": string[], "nest"? }`, the
repository-relative `/`-separated paths in the order Git listed them, at most
200,000. The response is `{ "folders": [{ "path", "files" }] }`: every path lands
in the folder it names before its last `/` (`""` for the top of the repository),
and `files` are indices into `paths`. Folder paths compare one segment at a time
and file names compare by name, both in the project tree's natural order
(`rust/fixtures/workspace/file-name-order-v1.json`), so a folder comes right
before the folders inside it and `v0.1.4.md` before `v0.1.12.md`; names the
natural order cannot tell apart fall back to their raw text, then to request
order. Hosts group once per loaded list and own expansion, rows and drawing.

The optional `nest: { compact? }` asks for the folders as a tree: every folder
above a changed file is listed too, with empty `files`, in the same order, and
each folder adds `depth` (how many folder rows it is under, the top of the
repository and the folders right under it being 0) and `label` (what its row
shows, `""` for the top). With `compact: true`, a folder other than the top that
holds no file and exactly one folder is left out and its row goes to that folder,
whose `label` joins the chain's names with `/`, as IntelliJ IDEA and VS Code
compact folder chains. Without `nest`, `depth` and `label` are absent.
`rust/fixtures/git/changed-file-groups-v1.json` defines the rules.

`git.worktreeCreationPreview` derives what the worktree creation dialog shows;
it never starts Git. The request has `root`, `mode` (`newBranch`,
`existingBranch` or `detached`, as `createWorktree` takes them), `kind` (the
reference kind listed, default `local`), `reference` (the held reference's
`fullName`, `""` for none), `name`, `requireName`, `revision`, `destination`,
`lastSuggestion` (the suggestion the destination last followed, `""` at first),
`references` (the `git.references` entries; fields beyond `fullName`,
`shortName`, `kind` and `isCurrent` are ignored) and `checkedOutBranches` (the
`branch` of every registered worktree); other top-level fields are
`invalid_request`. The response is `{ "choices", "reference", "branch",
"suggestedDestination", "destination", "destinationIsAbsolute", "ready" }`.
`choices` are indices into `references`: local branches no worktree has checked
out for `existingBranch`, references of `kind` otherwise. `reference` stays the
held one while it is a choice, else becomes the current local branch among the
choices, else the first, and is `null` without choices. `branch` is the
`git.branchNamePreview` response for `name` in `newBranch` mode and `null`
otherwise; a name over 1,024 characters fails the request. The suggestion sits
beside the repository as `<repository>-<leaf>`, the leaf being the last `/`
segment of the cleaned branch name, the first nine characters of the trimmed
revision in `detached` mode, or the held reference's short name, with every
character other than a letter, a digit, `-` or `_` replaced by `-`, and
`worktree` when nothing is left. `destination` is the suggestion while the
request's `destination` equals `lastSuggestion` and the typed value otherwise.
`ready` needs an absolute `destination`, plus a reference and a cleaned name
without error for `newBranch`, a reference for `existingBranch`, and a
reference or a revision for `detached`. Hosts preview when an input changes,
again with `requireName: true` on submit, and keep `suggestedDestination` as the
next `lastSuggestion`. `rust/fixtures/git/worktree-creation-preview-v1.json`
defines the rules.

`git.integrationPreflight` accepts either `reference` or `gitReference` with
`root` and `operation`, where `operation` is `merge`, `rebase`, `cherryPick`,
or `revert`. It returns sorted, de-duplicated `blockingPaths` and
`blocksEntirely`. Merge, cherry-pick, and revert report only dirty tracked paths
that overlap files the operation would write. Rebase reports every dirty
tracked path and sets `blocksEntirely` to true when that set is non-empty.

`git.conflictMarkers` accepts `{ "root": string }` and returns
`{ "paths": string[] }`. Paths are sorted and de-duplicated staged text files
whose staged content has a line beginning with an opening, closing, or diff3
conflict marker. A bare
`=======` line is not treated as a conflict marker.

`git.operationState` accepts `{ "root": string }` and returns `kind`,
`reference`, `step`, `total`, and sorted, de-duplicated `conflictedPaths`.
`kind` is an empty string when no operation is active; otherwise it is `merge`,
`rebase`, `cherryPick`, or `revert`. `reference`, `step`, and `total` are
nullable, and the progress counters are populated only for a rebase. State is
read from Git's own metadata, so operations started outside Lithe are reported.

`git.diff` accepts `root`, `pathspecs`, optional `reference`, `gitReference`,
`targetGitReference`, or `commit`, plus `emptyTreeBase` for a legacy target
reference whose comparison must begin at the repository's object-format-specific empty tree,
`staged`, `untracked`, `contextLines`, and `ignoreAllWhitespace`, and returns `{ "patch": string, "rows": [],
"hunks": [] }`. Rows contain one-based `oldLine`/`newLine` values where
available, `left`/`right` text, a `kind` (`context`, `changed`, `addition`,
`removal`, or `information`), and an optional `hunkID`. A `changed` row whose
sides differ visibly also carries `leftChanges` and `rightChanges`: the stretches
of each side that differ from the other, as ascending, non-touching half-open
`[start, end)` UTF-16 column ranges, compared word by word (runs of letters,
digits and `_`, runs of whitespace, and single other characters). They are
omitted for lines over 4096 characters and for lines with nothing in common,
which hosts show as wholly changed. For `context` and
`information` rows both sides carry identical text, so `right` is omitted and
clients must fall back to `left`. Hunk entries contain their header and the
patch text needed for partial apply; rows are not duplicated per hunk, so
clients group `rows` by `hunkID` instead.
The response also carries `hasDecodingLoss`: true when Git's output was not
valid UTF-8 and Core replaced bytes with U+FFFD while decoding `patch`. Such a
patch still renders, but it is not the file's bytes; clients must not write it
back, for example as byte-faithful rollback material.
New reference-tree workflows use `gitReference`; Core validates its full
identity before constructing the diff invocation. When `targetGitReference` is
present, Core validates both complete identities and constructs the two-ref
range. The legacy `reference` field remains available for existing revision and
range comparisons.

`git.comparison` accepts `root` plus the same `reference` or `gitReference` /
`targetGitReference` forms and returns the deterministically ordered changed
files. Optional `pathspecs` limit both sides of the comparison as literal
repository-relative paths; naming a directory covers the paths below it, `.`
names the repository root, and empty or `.` path components are normalized as
in Git. Optional `exactPaths: true` restricts each pathspec to exact entries at
that pathspec's depth (excluding descendants when the compared reference has a
directory at the same path) while preserving Git's repository path normalization
(`core.precomposeUnicode`, `core.ignorecase`); it requires at least one non-root
pathspec. They remain repository-relative when `root` is a subdirectory of the
repository, and they also limit two-reference tree comparisons in bare
repositories. Omitting the list keeps the whole-repository response. `includeUntracked: true`
adds untracked worktree files with status `A` and `isUntracked: true`,
deduplicated by path and limited by the same pathspecs; omitted or false keeps
the previous response. The flag is invalid for a two-reference range. If status
cannot be read, the request fails rather than returning an incomplete result.
See `rust/fixtures/git/comparison-untracked-v1.json` and
`rust/fixtures/git/comparison-pathspecs-v1.json`. Platforms must not construct
a two-ref range themselves.
`git.apply` accepts `root`, `patch`, and `mode`; supported modes are `stage`,
`unstage`, `discard`, `restoreIndex`, `worktree`, `restoreIndexCheck`, and
`worktreeCheck`. The two `*Check` modes only test whether the reverse patch
already applies, so Shelf restoration can be retried after a partial failure.
It returns the normal Git process result. `restoreIndex` applies a saved
index patch to both the index and worktree; `worktree` applies only to the
worktree. Pathspecs must be workspace-relative and must not contain absolute
paths or `..` components. A `discard` patch is refused with
`GIT_HUNK_ROLLBACK_UNSAFE` when Git's attributes for any touched path name a
`filter` or `working-tree-encoding`, because those can rewrite bytes the patch
never saw.

`git.diff` with `includeFileSections` and a complete-file context splits each
file's single hunk into Git-default (3 context line) hunks. Each hunk carries
its own byte-faithful `patch` plus `lineStart` / `lineEnd` (end-exclusive
indices into the file's `lines`); a section that cannot be split yields no
hunks, so no writable hunk is offered. Hosts never build patch text.

`git.planDiffBlocks` accepts `{root, path, originalPath?, staged?}` and returns
`{token, blocks, worktree, index}`. `worktree` is the HEAD to worktree (or, with
`staged`, HEAD to index) complete-file section and `index` is HEAD to index,
both without patch text. Each block is `{id, checked, indeterminate, canToggle,
canRollback, wholeFile?}`; `id` is `line-<index>` into the section's unified
lines. `token` identifies the read. `git.applyDiffBlock` accepts the same
target plus `{blockId, action, token}` where `action` is `include`, `exclude`
or `rollback`. Core rebuilds the plan under the repository write lease and
refuses with `GIT_DIFF_BLOCK_STALE` when the token no longer matches,
`GIT_DIFF_BLOCK_UNAVAILABLE` for a block that cannot take the action, and
`GIT_HUNK_ROLLBACK_UNSAFE` for a rollback blocked by attributes.
`git.stageGutterChange` accepts `{root, path, originalStart, originalEnd,
modifiedStart, modifiedEnd, originalLines, modifiedLines}` (one-based,
end-exclusive) and stages exactly that change from the original bytes, or fails
with `GIT_GUTTER_CHANGE_STALE` when the index or saved file no longer shows the
compared lines. See `rust/fixtures/git/diff-blocks-v1.json`.

`git.remotes` returns `{remotes: [{name, url, urls, pushUrls, editable}]}` for fetch
entries. `url` is the fetch URL after `insteadOf` rewriting; `urls` and `pushUrls` are
the raw configured values in order, and `editable` reports whether `setRemoteUrls` can
replace them (see the `git.write` remote operations).

`git.testRemote` accepts `{root, url}`, where `url` follows the `addRemote` rule and is
resolved from `root`, and runs `git ls-remote --heads` against it with the request's
authentication, as a fetch would. It returns `{reachable, branches, authenticationFailed,
message}`: `branches` counts the branches of a reachable URL and is `null` otherwise, and
a refusal is an answer, with `message` set to Git's first `fatal:` or `error:` line (else
its last line) and `authenticationFailed` set when that refusal is a recognized
credential failure. Only read access is tested, also for a push URL. `git.tags`
returns `{tags: [{name, objectId, targetId, message, date, isAnnotated}]}`;
names come from full `refs/tags/` identities even when a branch has the same
name, and `targetId` is the dereferenced object when Git reports one. These
commands own Git output parsing and return errors for malformed output.

`git.trackingOverview` accepts `{root}` and returns `{remotes, pushDefault?,
branches}`. `remotes` lists configured remote names and `pushDefault` is
`remote.pushDefault`. Each branch is `{name, current, state, upstreamRemote?,
upstreamBranch?, upstreamSourceRef?, upstreamRef?, upstream?, ahead, behind, pushRemote?,
effectivePushRemote?, pushSource?, candidates}`. `upstreamRemote` and
`upstreamSourceRef` preserve Git's `%(upstream:remotename)` and
`%(upstream:remoteref)` exactly, including remote `.` for a local
upstream. `upstreamBranch` omits `refs/heads/` for display. A branch
named `refs/tags/release` and the tag `release` can have the same
display value, so Update compares the exact source. This remains
aligned with Git even when `GIT_CONFIG` selects another file for
ordinary configuration reads. When Git cannot resolve the source,
`upstreamSourceRef` is absent and the raw `branch.<name>.remote`
and `branch.<name>.merge` remain the fallback for display.
`upstreamRef` is Git's full local destination (`%(upstream)`), including
for a local upstream such as `refs/heads/main`. It is present even when
the mapped ref is missing. Core omits it when Git reports no destination
or a name outside `refs/`.
`upstream` is the display name. For example, both `refs/remotes/origin/main`
and `refs/tags/origin/main` can appear as `origin/main` in the
[tracking examples](../fixtures/git/tracking-overview-v1.json).
`state` is `tracking`,
`gone` (the remote exists but its tracking branch does not), `remoteMissing`
(the configured remote is not defined), `local` (the branch tracks a local
branch), or `none`. `pushRemote` is `branch.<name>.pushRemote`;
`effectivePushRemote` is the remote a plain push uses, chosen in Git's order
and named by `pushSource`: `branch` (`pushRemote`), `default`
(`remote.pushDefault`), `upstream` (the upstream's remote), or `fallback`
(`origin`, else the first remote). Both are absent without remotes.
`candidates` lists the remotes that have a tracking branch named like the
upstream branch, or like the branch without an upstream, so a host can offer
`setUpstream` targets to repair a `gone` or `remoteMissing` upstream.

`git.reflog` accepts `{root, reference?, limit?}` and returns `{reference,
entries, truncated}`. `reference` defaults to `HEAD` and must not start with
`-` or hold whitespace; `limit` defaults to 200 and must be 1 to 1000. Each
entry is `{selector, oid, shortOid, action, description, subject, time,
referenced}`, newest first: `selector` is `<reference>@{<n>}`, `action` and
`description` are Git's reflog message split at its first `": "` (`commit
(amend)`, `reset`, `checkout`, `rebase (pick)`…), `subject` is the commit's
subject, `time` is when the reference moved in Unix seconds, and `referenced`
is false for a commit that only the reflog still keeps. A reference without a
reflog returns no entries; `truncated` is true when the reflog has more than
`limit` entries.

`git.conflictVersions` accepts `{root, path}` with a repository-relative `/`
path and returns `{base?, ours?, theirs?}`: the texts of index stages 1, 2 and
3. A side that deleted the file is absent, as is `base` when both sides added
it. A path without unmerged entries, a stage larger than 16 MiB, and a stage
that is not UTF-8 are `invalid_request`.
`git.classifyMetadataChanges` accepts `{context, paths}` with at most 256 paths
per call. The context contains `repositoryRoot`, `gitDirectory`,
`gitCommonDirectory`, optional `workspaceRoot`, and optional `ruleDirectories`.
Each non-empty path is at most 131,068 bytes. Paths use the host's native
semantics and must already have the same resolved identity as the watch roots;
Core performs no IO. The ordered `events` array returns `kind` (`context`,
`ignoreRule`, `metadata`, `ignored`, or `other`) and `indexOnly`. Hosts retain
ownership of native loss flags, watch lifetimes, and workspace visibility; on
classification failure they must conservatively rescan. Native Rust callers can
use the same typed classifier without JSON. The shared fixture is
`rust/fixtures/git/metadata-classification-v1.json`.

`git.classifyMetadataEffects` accepts `{context, paths, platform}` and returns
`{paths}`, one `{affectsRepositories, affectsIgnoreRules, matches}` per
requested path in the same order. The context carries `gitDirectory` and the
optional `gitCommonDirectory`, the administrative directories a checkout's
metadata watches observe; `platform` is `posix` or `windows`, the path syntax
and case sensitivity of the workspace that was observed rather than of the host
that observes it. `affectsIgnoreRules` is `true` when the path lies below either
administrative directory and its first entry is `HEAD`, `config`,
`config.worktree` or `info` (with nothing below it, or `info/exclude`);
`affectsRepositories` is also `true` for a first entry of `worktrees` or
`modules`. Plain index writes, refs, objects and commit logs are `false` for
both. `matches` names the entries a metadata watch observes directly, in
`gitDirectory`, `gitCommonDirectory` order: `direct` for one such entry that
changes ignore evaluation, `infoExclude` for `info/exclude`, and no entry for
every other path. A request carries at most 1024 non-empty paths of at most
131,068 bytes; more, an empty path, an empty `gitDirectory`, an unknown platform
or an unknown field return `invalid_request`. Core performs no IO, and a host
that fails to classify must conservatively rescan. Native Rust callers can use
the same typed classifier without JSON. The shared fixture is
`rust/fixtures/git/watch-path-classification-v1.json`.

`git.classifyWorkspacePaths` accepts `{paths, repositories?, platform}` and
returns `{paths}`, one `{path, effect}` per requested path in the same order.
`path` is the workspace-relative `/`-separated text once `.` and `..` segments
are resolved, and `effect` is the first rule that matches: `root` for the
workspace root itself, `ignoreRule` for a `.gitignore` file, `gitStructural`
for a `.git` entry with nothing below it or one whose first child is `HEAD`,
`config`, `config.worktree`, `worktrees`, `modules` or `info` (with nothing
below it, or `info/exclude`), `gitChurn` for every other entry below `.git`,
`repository` for a discovered repository identifier or a folder that contains
one, and `other` for everything else. `repositories` lists the identifiers Core
discovered in the workspace; an
empty, `.` or `..`-prefixed identifier is ignored. `platform` is `posix` or
`windows` and decides both the separators and the case sensitivity. A request
carries at most 1024 paths and 1024 repository identifiers of at most 131,068
bytes each; more, an unknown platform or an unknown field return
`invalid_request`. Core performs no IO. The shared fixture is
`rust/fixtures/git/watch-path-classification-v1.json`.

`git.parseCheckoutMetadata` and `git.parseGitdirPointer` each accept `{text}`
of at most 4096 UTF-8 bytes and return `{branch}` or `{path}`, respectively;
the host reads files and resolves relative paths. Examples live in
`rust/fixtures/git/remote-tag-catalog-v1.json` and `checkout-metadata-v1.json`.

`git.history` accepts `root`, an optional full `reference`, and `limit` (the
core clamps it to `1...5000`). It remains the compatibility command that
combines `git.references` with the first `git.historyPage`. New clients use
`git.references` with `{ "root": string }` and request commits separately with
`git.historyPage` using `root`, optional full `reference`, nullable opaque
`cursor`, `limit`, optional `maxCommits`, and optional `order` (`"topo"` or `"date"`). Omitted
`order` preserves the original `git log --topo-order` behavior. `"date"` uses
`git log --date-order`: committer date descending whenever the child-before-
parent constraint permits, independently of the displayed author date. macOS
and Windows Git Log request date order for their pages and repository graph;
other clients that omit the field retain topology order. A cursor is bound to its root, reference, and order;
continuations must repeat the same order. A mismatched order returns
`invalid_request` without consuming the cursor. The portable request example is
`rust/fixtures/git/history-page-date-request-v1.json`.
The first request omits `cursor`; each later request
returns the prior page's `nextCursor`. Core keeps one bounded, backpressured
`git log` stream behind that cursor and clamps the stream to the first
`maxCommits` commits, so later pages continue traversal instead of replaying earlier
commits. `maxCommits` is 1 to 100,000 and defaults to 5,000; the first page fixes it
for the cursor, a continuation omits it or repeats the same value, and a different
value returns `invalid_request` without consuming the cursor. `maxCommits` with
`offset`, or out of range, fails with `invalid_request`; the deprecated offset pages
keep the 5,000 bound.
A history page returns `commits`, nullable `nextCursor`, and `hasMore`. When the
stream stops at `maxCommits` while the history goes on, the last page also returns
`limitReached: true` with `hasMore: false`, so a client can tell a bounded log from
a finished one and offer a larger bound; the field is omitted otherwise. Clients
call `git.historyCursorClose` with `root` and `cursor` when abandoning an
unfinished stream, and discard and close a late page when its repository,
selected reference, or owning `operationId` is stale. Core also expires idle
cursors and caps the number of live streams.

Set `trackResume: true` on the first cursor request to allow recovery after a
cursor expires or leaves the registry. A tracked page with `nextCursor` also
returns an opaque `resumeToken`. Save the pair from the same page and send it as
`cursor` and `resumeToken` when requesting the next page. The token is scoped to
the Core process, repository, reference, order, and remote workspace session.
The first page's `maxCommits` applies after recovery. An invalid pair returns
`invalid_request`.

When the cursor is gone, Core starts one fresh walk and verifies the ordered
commit hashes, parent links, and decorations already returned. A deleted or
renamed qualified reference invalidates the prefix too. If the prefix still matches,
Core returns the next page and issues a new cursor and token if more commits
remain. If the prefix changed, Core closes the replacement stream and returns
`commits: []`, `hasMore: false`, and `historyChanged: true`. Replace the loaded
history with a fresh first page in that case. Recovery fields require cursor
pagination. Example requests and the changed-history response are in
[`history-page-resume-v1.json`](../fixtures/git/history-page-resume-v1.json).

Commit parents are explicit so
clients can render merge topology without re-parsing Git output. The optional
effective `userName` and `userEmail` returned by `git.references` let clients
implement a stable `me` filter without guessing from recent commits. Each
reference includes `peelsToCommit`; hosts use it to disable commit-only
actions for legal tree/blob tags before the user reaches a failing mutation.
Each local
reference with an upstream also returns numeric `ahead` and `behind` counts
against that fetched remote-tracking reference. A restricted remote fetch refspec
must not hide an explicitly configured `branch.<name>.remote` / `merge` relationship
when its conventional remote-tracking ref exists. The reference snapshot resolves
missing metadata using invocation-only Git configuration; it does not change
repository fetch settings, guess tracking from matching names, or fetch remotely.
References without an upstream,
remote references, and tags return zero for both fields. Portable examples are
`rust/fixtures/git/references-response-v1.json` and
`rust/fixtures/git/history-page-response-v1.json`.

For compatibility, a request that explicitly contains the deprecated numeric
`offset` field still uses the bounded offset implementation and returns
`nextOffset`; it honors the same optional `order`. New clients must omit
`offset`; repository size does not select
between the two protocols.

`git.historyLocate` accepts `root`, nullable `reference`, nullable opaque
`cursor`, optional `resumeToken` paired with that cursor, optional `order`
(`"topo"` or `"date"`), a complete 40-character
`target` commit hash, `limit` (`1..=500`, default `300`), and `maxPages`
(`1..=100`, default `20`). It reads pages from the platform's current window
cursor until `target` is found, the page budget is spent, or the history ends,
and returns `{ "found": boolean, "commits": GitCommitResponse[], "nextCursor":
string?, "hasMore": boolean, "pagesLoaded": number }`. `commits` lists every
commit read in reading order, including the complete page that contains
`target`, so hosts append them after hash deduplication without leaving a gap
before the returned cursor. A hit stops reading and returns that page's
`nextCursor` and `hasMore`. Exhausted history returns `found: false`, a null
cursor, and `hasMore: false`; a spent budget returns `found: false`, the last
page's cursor, and `hasMore: true` so the host can continue later. A `limit`,
`maxPages`, or `target` outside the contract fails with `invalid_request`
before any Git process starts. Git read failures keep their stable error codes
instead of becoming "not found". Core releases any intermediate continuation
when a locate fails. A request rejected before the first page is read keeps
an otherwise valid caller-held cursor available. Requests
without a cursor start at the first page and continuations must repeat the same
`root`, `reference`, and `order`. Portable request and response examples are in
`rust/fixtures/git/history-locate-v1.json`.

For a tracked stream, save the returned optional `resumeToken` with
`nextCursor` whenever a cursor remains. Core uses the same prefix recovery as
`git.historyPage` and carries the latest cursor and token through every page.
If the prefix changed, the response contains `historyChanged: true`, zero
pages, and no appended commits or continuation. The host reloads its window.

`git.repositoryColorAssignments` accepts `{ offset, totalCount, repositoryIds }`.
IDs are the host's already normalized, unique repository identities in the full
ordered workspace list, before worktree visibility filtering. Each request carries
at most 128 IDs and their global offset; IDs are nonempty and at most 4,096 bytes.
Core rejects duplicates within a page and out-of-range offsets with
`invalid_request`. The response contains ordered `{ id, slot }` assignments,
`fallbackSlot` for unknown IDs, and `showColors` for multi-repository views.
Callers must keep pages from the same list generation together, cancel or discard
stale results, and never recompute the slots per row. Color palettes remain native
presentation. See `rust/fixtures/git/repository-colors-v1.json`.

`git.workspaceRepositorySelection` is pure. It accepts `{ repositories,
selected? }`, where `repositories` are the `workspace.repositories` entries
`{ path, id, name, role }` passed back unchanged and in discovery order, and
`selected` is the ID the view acted on before. The response is
`{ active, fellBack, others }`: `active` is `selected` while it is still listed,
otherwise the entry with role `workspace`, otherwise the first entry, and `null`
for an empty list; `fellBack` is `true` only when `selected` was given and is no
longer listed, so the view drops state that belonged to it such as an open
history cursor or a reference filter; `others` are the remaining IDs in
discovery order, the groups the branch popup and the Git Log list for switching.
A view that acts on several repositories at once, such as a Git Log that shows
the histories of a chosen set in one list, sends `chosen`, the IDs it picked
before in any order, instead of `selected`; an empty list is no pick. The
response then also carries `chosen`: the listed picks in discovery order, or
`[active]` when none is listed (`[]` for an empty workspace). `active` is the
first of them, `others` are every ID outside them, and `fellBack` is `true` when
any pick is no longer listed. Without `chosen` in the request the response has
no `chosen` field.
The list holds at most 10,000 entries. An ID that is empty, longer than 4,096
bytes, starts with `/`, or contains `\` or NUL, an empty path or name, a repeated
ID or path, more than one `workspace` role, an unknown role, an empty `selected`,
both `selected` and `chosen`, a `chosen` ID that is invalid or repeated, or an
unknown field fails with `invalid_request`. See
`rust/fixtures/git/workspace-repository-selection-v1.json`.

`git.workspaceHistoryMerge` is pure. It accepts `{ repositories }`, the
repositories a log walks in the order the view lists them, each
`{ id, commits, complete }`: `id` is the `workspace.repositories` ID, `commits`
are every commit loaded so far in the order Git walked them as
`{ hash, parentHashes?, timestamp? }` (`timestamp` is the `git.historyPage`
`dateUnixSeconds`), and `complete` is `true` once no page is left. The response
is `{ entries, pending }`. `entries` is the merged list newest first, each
`{ repository, index, key, parentKeys }`: `repository` indexes the request's
`repositories`, `index` that repository's `commits`. Each repository keeps its
own order; among the next commits of the repositories the newest timestamp goes
first, a commit without one takes the timestamp placed before it in its
repository, and equal timestamps go in request order. The merge stops as soon as
a repository that is not `complete` has no loaded commit left, because its next
page may hold a newer commit than every one still unplaced; `pending` lists those
repositories' indices in request order, and is empty when every loaded commit is
placed and no page is left. A view loads the next page of each pending repository
and asks again; the earlier entries stay the same, so rows only grow at the end.
`key` is the commit's hash, except that a hash more than one repository names,
as a commit or as a parent, is keyed `<hash>@<id>` in each of them; `parentKeys`
apply the same rule, so `git.graphProjection` laid out over the keys never joins
two repositories. At most 10,000 repositories and 100,000 commits in total,
the bound of `git.graphProjection`, are accepted. An invalid or repeated `id`, a hash or parent that is not 1 to 64
hexadecimal digits, a commit repeated within one repository, a missing
`complete`, or an unknown field fails with `invalid_request`. See
`rust/fixtures/git/workspace-history-merge-v1.json`.

`git.workspaceCommonReferences` is pure. It accepts `{ repositories }`, the
repositories a branch popup lists in its order, each `{ id, references }`: `id` is
the `workspace.repositories` ID and `references` is the `references` list of that
repository's `git.references` answer, passed back unchanged. Core reads
`fullName`, `shortName`, `kind`, `isCurrent`, `upstreamShortName`, `ahead`, and
`behind`; the last four default to `false`, `null`, and `0`, and other fields are
ignored. The response is `{ local, remote }`, as IntelliJ IDEA's Common Local
Branches and Common Remote Branches: the local and remote branches every
repository has, matched by `fullName`, in the first repository's order, as
`git.references` entries a popup draws with the rows it draws for one
repository. Tags are not listed. A common local branch has `isCurrent` when every
repository has it checked out; its `upstreamShortName` is the remote branch every
repository tracks with it, `null` when one tracks nothing or they track
different branches; its `ahead` and `behind` add up every repository's counts
against that repository's own upstream, as IDEA marks a common branch with
incoming or outgoing commits when any repository has them. `peelsToCommit` is
`true`. One repository lists its own branches; an empty list has none. At most
10,000 repositories and 1,000,000 references across the request are accepted.
An invalid or repeated `id`, a missing `references`, an unknown `kind`, a
`shortName` or `fullName` that is empty, holds NUL, or is longer than 4,096
bytes, a `fullName` that is not `shortName` under its kind's namespace
(`refs/heads/`, `refs/remotes/`, `refs/tags/`), a `fullName` listed twice in one
repository, an empty or NUL-containing `upstreamShortName`, more than one
current reference or a current one that is not a local branch, or an unknown
field outside the entries fails with `invalid_request`. See
`rust/fixtures/git/workspace-common-references-v1.json`.

`git.workspaceBranchPlan` is pure and plans an action chosen on a common branch
across every repository, as IDEA's `GitBranchOperation` runs it. It accepts
`{ operation, reference, name?, checkout?, repositories }`: `operation` is
`checkout` or `createBranch`, `reference` the `fullName` of the common local or
remote branch, `name` the new branch's name for `createBranch` as
`git.branchNamePreview` cleaned it, `checkout` (default `false`) whether
`createBranch` switches to the new branch, and `repositories` the entries
`git.workspaceCommonReferences` takes, in the order the action runs. The
response is `{ steps, skipped }`. Each step is `{ repository, reference,
rollback }`: `repository` is the ID, `reference` that repository's
`{ fullName, shortName, kind }` of the common branch, which is the
`gitReference` of the step's `git.write` (`checkout`, or `createBranch` with
`name` and `checkout`). Hosts run the steps in order and stop at the first
that fails. To undo the steps that already ran, as IDEA offers after a partial
failure, they run each step's `rollback`, the last step first, the actions of one
rollback in order; each action is `{ operation, reference }` with `operation`
`checkout` or `deleteBranch`, the `git.write` operation to run with that
`gitReference`. A checkout lists in `skipped` the repositories already on the
local branch and plans no step for them; undoing it checks the previous local
branch out again, and undoing a remote branch checkout keeps the local branch it
created or moved, because the plan does not read the remotes that name it.
Undoing a new branch checks the previous branch out again when `checkout` is set,
then deletes the new branch. `rollback` is `null` when the repository's HEAD was
detached or unborn before a step that switches it, so nothing returns it. The
`repositories` validation of `git.workspaceCommonReferences` applies; an empty
list, a `reference` that one repository lacks or that is a tag, a `createBranch`
without a non-empty, NUL-free `name` of at most 4,096 bytes or whose
`refs/heads/<name>` a repository already has, a `checkout` with `name` or
`checkout: true`, an unknown `operation`, or an unknown field outside the
entries fails with `invalid_request`. See
`rust/fixtures/git/workspace-branch-plan-v1.json`.

`git.workspaceChangeGroups` is pure and validates `repositories` the same way;
each entry also carries `changes`, the `git.status` changes read for that
repository, passed through unchanged. Core reads `path`, `originalPath`,
`staged`, `worktree`, `canToggleStaging`, `submodule.commitChanged`, and
`untrackedFileCount`; other change fields are accepted and ignored. At most
1,000,000 changes are accepted across the request, and an empty change path or
original path fails with `invalid_request`. The response is `{ groups,
fileCount, stagedCount, allStaged, stageAll? }`. `groups` lists the repositories
that have changes in discovery order, each `{ id, name, role, fileCount,
stagedCount, allStaged, toggleable, staging?, parentReference? }`. `fileCount`
counts each file of a summarized untracked directory. `allStaged` is `true` when
every change with `canToggleStaging` is staged with nothing left in the
worktree and at least one exists. `staging` is `{ operation, paths }` and is
absent when the checkbox writes nothing: `unstage` takes the staged changes that
can toggle when `allStaged`, and `stage` otherwise takes the changes that can
toggle and are unstaged or still changed in the worktree. Paths are
repository-relative in change order, with both sides of a rename. `stageAll`
is the workspace line's checkbox: one `operation`, chosen from `allStaged`
across every repository, applied to every repository with something to write,
as `{ operation, repositories: [{ id, paths }] }`. `parentReference` is present
when the deepest listed ancestor's status lists the repository as a gitlink:
`moved` when its recorded commit changed and `unchanged` when only the child's
content did. An independent repository the ancestor tracks as untracked or
ignores has none. Ancestry is compared on host paths, so a remote workspace's
enclosing repository and its nested ones still relate. Views own folding,
drawing, and running the staging writes. See
`rust/fixtures/git/workspace-change-groups-v1.json`.

`git.branchNamePreview` is pure: it never starts Git and only reads the
reference facts the host already loaded. It accepts `rawName` (at most 1,024
characters; longer input is `invalid_request`), `requireName` (`true` on submit,
where an empty name is an error, and `false` while typing), `references`
(loaded `{ "kind": "local" | "remote" | "tag", "shortName": string }` facts),
and an optional `reference` describing the base reference. The response is
`{ "typingCleanedName": string, "cleanedName": string, "initialName": string,
"error": null | { "code": string, "name"?: string, "branch"?: string } }`.
`typingCleanedName` mirrors IDEA's `GitRefNameValidator` typing cleanup: it
drops characters that cannot appear in a branch refname, drops a leading `.`,
`-`, or `/`, drops one slash of a doubled slash, keeps only the last dot of a
dot run, drops dots next to slashes and `@{` sequences, and replaces space runs
and ASCII control characters with `-`. `cleanedName` is the submit-time form:
the same cleanup plus removal of one trailing `.`, `/`, or `.lock`, trimmed at
the edges. `initialName` is the loaded base reference's short name, or that name
without its first remote segment when the reference is remote; it is empty
without a reference. `error.code` is one of `empty`, `head`,
`clashesWithRemote`, `clashesWithDirectory`, `alreadyExists`, or
`clashesWithBranchPrefix`, checked in IDEA's order; `empty` appears only when
`requireName` is true. The conflict codes carry the candidate `name`, and
`clashesWithBranchPrefix` also carries the existing local `branch` that occupies
one of the candidate's slash prefixes. Refname validity itself stays with
`git check-ref-format` when the branch is created. Portable examples are in
`rust/fixtures/git/branch-name-preview-v1.json`.

`git.commit` accepts `root` and a revision, returning one `commit` object with
the same fields as a history page entry and a `body` string. `body` is the
message after the subject paragraph (Git `%b`), keeps internal line breaks and
indentation, has trailing whitespace removed, and is empty for a subject-only
message. History pages carry only `subject`; a commit detail view reads the
body on demand with `git.commit`. See
`rust/fixtures/git/commit-lookup-response-v1.json`.
`git.blame` accepts `root` and a workspace-relative `path`; its line numbers
are one-based and author timestamps are Unix seconds.

`git.lineHistory` accepts `root`, a workspace-relative `path`, the editor
snapshot `content`, a one-based inclusive `startLine`/`endLine` range
addressing that snapshot, and an optional `limit` (default 50, capped at 200;
snapshots above 8 MiB are rejected). The snapshot is mapped onto the pinned
`baseCommit` through an isolated platform-temp comparison, so unsaved edits
stay answerable. A line edited but not committed is traced through the committed
line it replaced when each is clearly the other's best match; duplicates and
split or joined statements are never matched by position. The response echoes
`baseCommit`, lists these edits as `rewrittenLines` (`line` in the snapshot,
`revisionLine` in `baseCommit`) and every line without a history as
`unmappedLines` (`kind` `new` for provably inserted lines, `unreliable` for
rewritten ones, whose `reason` is `ambiguous` or `dissimilar`). `localChanges`
holds the uncommitted changes of the queried lines as `rows` (the `git.diff` row
shape without context rows) and `truncated`; beside an `unreliable` line it also
lists the replaced lines nothing matched, as removals. It then returns `commits`
newest first with `hash`, `kind` (`commit` or `merge-first-parent`), `authorName`, `authorTime` (Unix seconds), `subject`,
`pathAtCommit`, optional `previousPath` on renames, `compareBase` (the parent
the metadata diff was taken against; empty for the root commit whose base is
the empty tree), `relevantRanges` hunks intersecting the traced lines, and
`changes`, the changed lines of those hunks in the shape of `localChanges`. Each
`rows` list holds at most 40 rows. When one line was traced, `changes` also has
`primaryRow`, the index of the row that holds it: Git traces a block that was
rewritten at once as a whole, so the other rows may be its neighbours.
Queries walk the first-parent chain only: branch-internal commits of a merge
are not listed separately, pure renames are not listed as content changes,
and `truncated` reports entries beyond the limit. Pure-deletion sides report
the boundary position as both start and end.

`workspace.search` accepts `maxResults` for a total result cap. Callers that
need separate buckets may also provide `maxFileResults` and
`maxContentResults`; each category is capped independently and the total cap
still applies.

Content search, index warming/updating and replacement previews accept optional
`maxFileBytes` (default 16 MiB, valid 1–64 MiB). Index variants include this budget
and `includeIgnored`; changing either cannot reuse incompatible postings. Text is
decoded with `file.read`'s detection. NUL and binary controls are skipped, while
ANSI escape is allowed as source text. Lines split on `\n`; a CRLF line's `\r`
is excluded from matching and retained in replacement output.

`workspace.searchPreferences` accepts optional `maxFileBytes` and
`replacementMaxFileBytes`. It returns those effective byte budgets and
`maximumFileBytes` (64 MiB). Search defaults to 16 MiB; replacement inherits the
search budget when absent. Zero or values above the maximum return
`invalid_request` with `details: invalid_file_budget`. The native settings source
is owned by the host; resolving preferences performs no writes.

`workspace.search` additionally accepts `projectPage: true`, `pageSize` (1–200,
default 50) and `cursor`, returning `{ matches, nextCursor }` content-only pages.
Without `projectPage`, its original capped literal-search response is unchanged.
Project pages use path/line continuation inside matching, including across pages
within one file; options and immutable `textOverrides` bind the cursor. There is
no 200-result total ceiling. Each page observes current files; edits before a
cursor require a fresh query. Like Search Everywhere text queries, project pages
reuse ready content postings or search the names-only inventory directly; they
never synchronously build a full content index before returning the first page.

`workspace.search` with `countOnly: true` scans the same query, scope, decoding,
visibility and unsaved snapshots independently of the loaded page. It returns
`{ files, lines, occurrences, fileOccurrences }`: files with at least one content
match, matching lines, and every non-overlapping occurrence (including zero-width
regex matches). `countPaths` selects at most 200 loaded paths for per-file totals;
the map contains only selected matching paths, while the three totals cover the
entire query. No previews are retained or returned. The host publishes its first
page before starting this cancellable scan, labels counting/failure distinctly,
and discards totals when the query, snapshots or watched files change.

`workspace.search` with `languageSources` discovers relevant language providers
without opening documents. Each source has opaque `languageId`, optional
`fileExtensions` (with or without a dot) and `fileNames` (including project
markers). Core matches case-insensitively against the workspace name inventory
and returns sorted unique `{ languages }`. Sources are limited to 1024, each ID
to 256 bytes, each source to 1024 selectors and each selector to 1024 bytes.
The host reads enabled manifests, starts only relevant servers when symbol
search is requested, and queries their standard `workspace/symbol` capability
as readiness arrives. Core does not duplicate a language parser or semantic index.

Search, Search Everywhere and replacement accept query-local
`includeGenerated` and `followSymlinks`. Generated output declarations can be
included without overriding explicitly hidden names/globs or manual indexing
exclusions. Internal links retain lexical result paths; canonical targets must
stay inside the workspace and respect target exclusions and delegated roots.
Canonical ancestor checks stop cycles. External roots must be opened as workspace
roots rather than traversed implicitly. Link-aware indexes are rebuilt on native
file events and invalidated on saves, so a physical target change cannot leave
an alias stale. Replacement previews deduplicate canonical files to avoid writing
one file twice. Directory listings expose internal aliases and `linked`; hosts
refresh expanded linked listings when recursive physical-target events arrive.

Search and replacement accept `scopeExpression`: comma-separated relative paths,
include globs and `!`-prefixed exclude globs. `scopePaths` remains supported.
`includeIgnored: true` bypasses Git ignore exclusions for that request, preserving
manual exclusions, delegated roots and structural visibility rules. It does not
make every hidden/generated folder visible. `textOverrides` maps relative paths
to unsaved Unicode snapshots; they replace disk content and join candidates even
when disk postings do not match. Queries never persist those snapshots.

`workspace.searchPresentation` accepts `{ paths, collapsed }`, one path per loaded
matching line, and returns `{ rows, files, lines }`. A heading row has `path`,
loaded `count`, and `matchIndex: null`; match rows have an index into the supplied
paths and zero count. Groups sort by path; match indices retain source order.
Counts describe loaded matching lines, not all occurrences or a complete total
while a cursor remains. Input is bounded to one million paths of at most 32768
bytes each. Examples are in `rust/fixtures/search/idea-search-v1.json`.

Search index enumeration skips inaccessible or vanished descendant directories,
logging workspace-relative diagnostic paths without discarding unrelated results.
Workspace-root failures, cancellation, deadlines, and other errors still propagate.
This applies to both the content and file-name indexes.

macOS Search Everywhere funnel exclusions reuse `hiddenFilePatterns` only on
Search Everywhere requests. They are remembered across popup openings, have no
General Settings entry, and have a separately remembered enable toggle. Editing
happens in a dialog; saving does not enable a disabled rule. They do not affect
sidebar search, project replacement,
Agent completion, or workspace tree visibility. The existing
case-insensitive `*`/`?` matcher applies to a basename or root-relative path (`*`
can span `/`). A trailing `/` explicitly marks a root-relative directory glob:
match it before descending into a directory and against ancestors of directly
reported file updates. A leading `**/` stands for zero or more folders in the
matcher itself, so `**/dist/` covers a root-level `dist` as well as nested ones
(no client has to add the root form). An entry ending in
`/*` or `/**` is the same folder rule as one ending in `/`, so `.lithe/*` hides the
folder and everything below it rather than leaving an empty folder; ordinary file globs
and plain names (such as `.lithe`) retain their file-only semantics. macOS hides the
workspace-root `.lithe` folder by default with the built-in entry `.lithe/**`, like IDEA's
`.idea`; deleting that line (stored as `!.lithe/**`) shows it again. The macOS file
watcher is the one place that does not follow the hiding rules for the workspace-root `.lithe`
folder: hiding it removes it from the tree and listings, but its file events are still
delivered (except built-in noise such as `.lithe/run/local.yaml`) because editing its
files reloads project services. Empty user exclusions preserve the
normal visibility rules. Search settings changes invalidate only the search
cache, not the workspace tree. Each root retains at most one content and one
names-only rule variant; superseded allocations are released when active
requests finish. Watcher updates refresh the retained variants.
Agent file completion uses project visibility and leaves generated names disabled;
only the Search Everywhere UI explicitly enables them. Directory-versus-file
matching examples are shared in `rust/fixtures/search/exclusions.json`.

`workspace.searchEverywhere` takes an optional `context: { openPaths, recentPaths }` (paths relative to `root`, `/` separators, recent first). It only breaks ties between equal file-name matches (open first, then recent by recency) and scales the returned `matchingDegree` by 1024 plus the tie-break, using the same code as `workspace.rankNames`; omit it and results are unchanged (fixture `rust/fixtures/search/search-everywhere-context-v1.json`).

`workspace.searchEverywhere` uses the same query options and visibility fields,
and additionally accepts `maxSymbolResults` and optional
`includeGeneratedFileNames` (default `false`). Ordinary name queries match
case-insensitive contiguous fragments, camel/word humps and lower-ranked arbitrary
letter subsequences. Whitespace and `*` split ordered fragments; this is not full
glob or IntelliJ MinusculeMatcher equivalence. A positive `:line` suffix on name
queries returns that one-based target line; content queries keep literal semantics. Each file/type/symbol bucket is ranked before its requested cap;
the total cap still applies to the file, type, symbol, then content buckets.
A zero `maxFileResults` skips file-name result collection. Text-only queries use
a ready content index, or a names-only inventory with the content visibility rules
and the existing exact matcher while the content index is cold or warming.
Symbol queries still require the content/symbol index. All three zero caps produce
no index builds. Omitted caps retain their
existing defaults. macOS forwards the selected workspace sources through these
existing caps: Actions-only stays local, Text-only requests contents, Files and
Agent completion request names, and Classes/Symbols share the symbol index.
Search module activation does not eagerly build a content index.

Optional `pageSize` (1–200 per source), `cursor`, and `resultKinds`
(`file`, `type`, `symbol`, `content`) enable bounded keyset pages. The response
adds nullable `nextCursor`; absent/null means exhausted. macOS uses 50 per source
and loads another page near the scroll edge, with no 200-result total ceiling.
The opaque cursor binds the workspace/remote identity, query, options, source caps,
visibility rules and page size; clients must resend the same request options.
Each source retains at most pageSize + 1 ranked candidates, using the extra item
to detect exhaustion. No all-matches array or retained search session is created.
Name/symbol continuation scans the existing index to select the next ranked page;
text pages follow path/line order and stop after the lookahead match. Pages observe
the live index: edits inserting a match before the cursor require a fresh query.
Requests without pageSize retain the legacy capped response and schema.
Optional `includePathPatterns`, `excludePathPatterns`, and `pathFilterPrefix`
filter paths before the page limit. Patterns are case-insensitive glob fragments:
`*` excludes separators, `**` crosses them, and `?` matches one non-separator.
When `includeContentRanges` is true, content matches also return the original
`sourceLine` and `contentMatchRanges` in UTF-16 units, and `preview` becomes the
result row's line with `previewRanges` (UTF-16 `{ start, length }` inside
`preview`): indentation and line break dropped and, when the first match starts
more than 32 units in, the front cut and replaced by `…`, the same rule
`lsp.references.lines` applies. Existing callers keep the trimmed `preview`
and do not pay for those fields.

Observed `workspace.searchEverywhere` calls may emit
`{ "type": "searchResults", "operationId": "…", "results": { "matches": […] } }`
on the existing request event channel. Each event replaces the previous snapshot;
never append its matches. File-name candidates are searched and published before
building the content/symbol index. The first candidate is sent immediately;
subsequent name/type/symbol candidates are merged for approximately 100 ms,
with a flush at source boundaries. Each snapshot keeps the same ranked per-source
and total caps as the final response, so a later better candidate may replace an
earlier one. Content matches and Git ignore metadata arrive with the authoritative
final response. A partial snapshot's absent `isIgnored` means unknown, not false.
Callbacks remain request-scoped, use the existing cancellation registration, and
finish before the final JSON returns. Calls without an observer retain the same
complete response schema. Cold name-index enumeration and pending index update/
invalidation barriers still precede candidates; this is not a 100 ms end-to-end
latency guarantee.

macOS consumes replaceable snapshots with a newest-only buffer, checks query
generation and cancellation for every update, and keeps selection by result ID
when ranking changes. Closing/resetting or replacing a query cancels its Core
operation; late callbacks cannot overwrite the next query or its loading state.
First-page snapshots remain replaceable; completed continuation pages append with
ID deduplication. macOS keeps each loaded page's order, including actions after the
first names page, so later pages do not insert above the visible viewport. Repeated
cursors or pages with no new IDs stop loading. Failure preserves rows/cursor and
pauses automatic loading until Retry. The input debounce remains 180 ms. Windows
continues to consume the legacy final response; this change does not claim
incremental or automatically paged Windows presentation.
Basename matches rank above relative-path fallback matches, even when the query
contains no slash (for example `src` matches `src/Foo.swift`). Path-only matches
have `matchingDegree: -1` and no basename ranges; literal basename hits use degree
zero when there is no fuzzy degree. See `rust/fixtures/search/path-fallback.json`.

Name matches include optional `matchingDegree` and `nameMatchRanges` entries
`{ start, length }`, measured in UTF-16 units in the displayed basename or
`symbolName`. Clients must not recompute different highlight fragments. Path-qualified
queries may have no basename fragments. Explicit case/whole-word/regex options and
content matches keep their literal search semantics.
Case-insensitive contiguous fallback preserves whole-string Unicode lowercase
matching, including expansions such as `İ` to `i` plus a combining dot. A partial
match inside an expansion highlights the complete original character, not folded
offsets. See `rust/fixtures/search/unicode-contiguous.json` (also used by Agent
completion regressions).

Returned Everywhere matches additionally expose optional `isIgnored`, resolved
by one read-only Git `check-ignore --stdin -z` call for the bounded result set.
`true` means ignored; `false` means Git answered but did not ignore this path;
absence means Git is unavailable, the workspace is not a repository, or the query
failed. Tracked files are never inferred ignored from a matching ignore pattern.
Git owns rule precedence, nested rules, negations, info/exclude and global excludes.
Clients may use this status for filename foreground; it does not change matching,
ranking, UTF-16 match backgrounds, or visibility. macOS uses the Islands editor
scheme's ignored-file color; Windows tolerates the optional status but does not
currently render this foreground.

`includeGeneratedFileNames` opts into a separate in-memory names-only index:
the folders enabled plugins declare as generated output (a build system's
`layout.hiddenDirectoryNames`, such as `target`) do not suppress names, even when
callers also pass them. VCS metadata, Core's own folders and nested worktrees remain
excluded; other custom directory names and file/path globs still apply. It does not enable generated-file content or symbol
indexing and does not change `workspace.search`, tree, watcher, or replacement
visibility. Names share index invalidation and reported file updates; changes
inside unwatched generated directories require workspace/index refresh. No index
files or resources are written to disk. macOS Search Everywhere requests pages of
50 matches per source; legacy synchronous consumers retain their requested caps.
Name search does not read language syntax: language-provider workspace-symbol
integration and external-library search are not implied.
The shared name/range examples are in `rust/fixtures/search/name-matching.json`.

`workspace.replacePreview` accepts `root`, `query`, `replacement`, the same
query options, optional workspace-relative `paths`, optional `textOverrides`
keyed by relative path, and visibility fields. It returns `{ "files": [] }`
where each file contains replacement matches and the complete
`replacementText` to write and nullable `sourceIdentity` (SHA-256 of exact disk
bytes; absent for editor overrides). All automatically decoded text encodings
are eligible under `maxFileBytes`. Hosts verify that identity and preserve the
original encoding and BOM through `text.decode`/`text.encode` before a guarded
write. The command never writes files; callers can record
history before using `file.write` for the selected files.

`workspace.replaceText` accepts a host-captured `text`, `query`, `replacement`,
the same case, whole-word and regex options, and an optional one-based `{line,
column}` UTF-16 `from` position. It returns `{text, count}` after replacing all
matches or the first match at or after that position. Matching is per line, and
the command never writes. The host must verify the captured workspace and buffer
or disk identity before publishing a result. `workspace.searchTextBatch` applies
the same matcher to at most 32 host-read `{path, text}` snapshots (at most 2 MiB
per file and 16 MiB in total) and returns
unmodified paths, matching lines, UTF-16 ranges and requested surrounding lines.
The host owns provider I/O and controls continuation between batches.
Examples for these commands and filtered content pages live in
`rust/fixtures/search/text-snapshot-v1.json`.

`lsp.applyTextEdits` accepts `{ "text": string, "edits": [] }`, where each edit
has an LSP range with zero-based `line` and UTF-16 `utf16Column` fields plus
`newText`. Ranges are validated and overlapping edits return
`invalid_request` with details `overlappingEdits`; invalid positions return
details `invalidRange`. Successful responses return `{ "text": string }`.

Windows workspace edits and formatting use this command instead of calculating
text offsets locally. The cross-platform cases in
`rust/fixtures/lsp/text-edits-v1.json` use LSP wire `character` fields; the
Windows adapter maps those fields to Core `utf16Column` without changing their
zero-based values. Core retains its existing normalization: columns beyond a
line clamp before its line ending, and positions inside a UTF-16 surrogate pair
resolve to the character start. Missing/negative lines, negative columns,
reversed ranges and overlapping replacements are rejected.

The line index and batch rules are shared with `editor.planTextEdits`: `\r\n`,
`\n` and a lone `\r` each end one line (as in the LSP specification), and a
batch is applied in a stable order by start, end and then caller order.
Insertions at the same position keep the caller's order, and an insertion at
the boundary of a replaced range is adjacent regardless of where it appears in
the batch.

`lsp.plainSnippet` accepts `{ "value": string }` and returns `{ "text": string }`
after removing LSP tab stops and replacing simple placeholder defaults such as
`${1:name}` with `name`.


`editor.planTextEdits` accepts `{ text, edits, positions? }`. Each edit is
`{ range: { start, end }, text }` with one-based `line` and one-based UTF-16
`column`; `positions` lists extra one-based positions that must exist (for
example reported selection endpoints). It returns `{ lineEnding,
lineSeparator, edits, rejection }`. `lineEnding` is `lf`, `crlf`, `cr` or
`mixed`; `lineSeparator` is the text's first terminator, LF when there is
none. On success `edits` is the stable application order with `index` (caller
order), `utf16Offset`, `utf16Length`, `text` (line breaks rewritten to
`lineSeparator`) and `normalizedText` (LF), and `rejection` is null. Unlike
`lsp.applyTextEdits`, positions are strict: a missing line, column zero, a
column past the line content or a position inside a surrogate pair rejects the
batch. A rejected batch returns empty `edits` and `rejection: { reason,
editIndex, otherEditIndex }` with `reason` `rangeOutOfBounds`, `reversed`,
`splitsSurrogatePair` or `overlappingRanges`, or `{ reason, positionIndex }`
for a failed extra position. An empty batch still reports the line ending.
Malformed payloads return `invalid_request`. The host keeps document versions,
undo grouping and the editor surface. See
`rust/fixtures/editor/text-edit-plan-v1.json`.

`lsp.planWorkspaceEdit` accepts `{ platform, workspaceRoot, changes,
openDocuments? }`, where `changes` maps a file URI or absolute native path to
its text edits and `openDocuments` lists `{ path, isReadOnly? }` for open
editor documents. It returns `{ rejection, targets }`. Every target must be a
workspace file; otherwise `rejection` is `{ code: "outsideWorkspace" |
"readOnlyDocument", path }` and `targets` is empty. On success `rejection` is
null and each target is `{ path, relativePath, effect, edits }` with `effect`
`writeFile` (closed files first) or `updateDocument` (open documents), each
group ordered by `relativePath`; keys naming one file merge. The host reads and
writes files, owns buffers, stale-input checks and rollback, and applies each
target's edits with `lsp.applyTextEdits`. See
`rust/fixtures/lsp/workspace-edit-plan-v1.json`.

`lsp.classifyNavigationTarget` accepts `{ platform, workspaceRoot?,
resolvedWorkspaceRoot?, path, resolvedPath?, sourceLanguageID?, languageID?,
resolvedLanguageID?, isReadOnly? }`; the host supplies symlink resolution and
the path-to-language lookup as facts. It returns `{ classification,
isReadOnly }` where `classification` is `workspace`, `externalReadOnly` (a
source file of the language that produced the jump, opened read-only) or
`rejected`. See `rust/fixtures/lsp/navigation-target-v1.json`.

`lsp.declarationOrUsages` accepts `{ uri, position, definitions }`: the
document and zero-based `{ line, utf16Column }` of a go-to-declaration gesture
(caret or clicked character) and the definition answer received for it, each
`{ uri, range }` (at most 100). It returns `{ action }`: `usages` when every
definition location is the gesture's own place, otherwise `definitions`,
including an empty answer, which hosts report as no definition. A location is
the gesture's own place when its `uri` equals `uri` and its range contains the
position, end included, because an editor resolves the identifier left of the
caret. This is IntelliJ IDEA's Go to Declaration or Usages: on `usages` the host
asks for `references` with `includeDeclaration: false`, opens a single usage
directly, lists several and reports none. Every gesture that goes to a
declaration (Cmd/Ctrl+B, Cmd/Ctrl+click, F12, the editor menu) uses this
decision. See `rust/fixtures/lsp/declaration-or-usages-v1.json`.

`lsp.implementationOrDeclaration` accepts `{ uri, position, implementations }`:
the document and zero-based `{ line, utf16Column }` of a go-to-implementation
gesture (caret or clicked character) and the implementation answer received for
it, each `{ uri, range }` (at most 100). It returns `{ action }`: `declaration`
when the answer is empty, or when every location is the declaration whose header
the gesture was made in; otherwise `implementations`. A location is that
declaration when its `uri` equals `uri`, its range starts on the gesture's line
and it does not contain the position (end included). This covers a class without
subclasses and `class AA extends A` with the gesture on `A`, where presenting
the answer would leave the caret on the same line and look like a dead shortcut.
On `declaration` the host asks for `definition` at the same position and applies
`lsp.declarationOrUsages` to that answer: `definitions` with at least one
location opens the declaration (several are listed); `usages` or no location
means the gesture is on the declaration itself, so the host presents the
original implementation answer, reporting an empty one as no implementations.
A location counts only when the host can open it, and a failed `definition`
request presents the original answer as well. A host whose answer holds more
than 100 locations presents it without asking. URIs are compared as given, so
two spellings of one file are different places and the answer is presented.
A header that puts the supertype on a later line than the declaration's name is
not recognised, because a location carries only the name's range. See
`rust/fixtures/lsp/implementation-or-declaration-v1.json`.

`editor.parseNavigationInput` accepts `{ text }` and returns `{ target }`.
`target` is null for invalid input, otherwise `{ line, column, selectsWholeLine }`
contains zero-based line and UTF-16 column. One-based positive decimal line and
optional column may have surrounding horizontal whitespace; line terminators,
extra characters, zero, negatives and values above JavaScript's maximum safe
integer are invalid. Text over 128 UTF-8 bytes is invalid. A line-only input
selects its content without the terminator; an explicit column places the caret.
Hosts clamp against the current document, not an old snapshot. See
`rust/fixtures/editor/navigation-input-v1.json`.

`editor.navigationHistory.reduce` accepts `{ state, event }` and returns
`{ state, destination }`. `state` is `{ back, forward }`, each ordered oldest
first, and each location is `{ document, line, column, context? }`. Identity is
`document`, `line` and `column`; coordinates are opaque to Core and `context` is
platform data (pane, scroll, read-only presentation) carried unchanged. Events
are `record { departure, destination? }`, `back { current }` and
`forward { current }`. Recording pushes the departure unless it equals the
destination and clears the forward branch; a repeated position replaces the top
entry so the newest context wins. Back and forward discard entries equal to the
live `current` location, return the next distinct one as `destination`, and
push `current` onto the opposite stack so caret movement since the last jump
survives a return trip. Each stack keeps the newest 100 entries. Platforms
decide which gestures record history and restore their previous state when the
destination cannot be opened. See
`rust/fixtures/editor/navigation-history-v1.json`.

`editor.lineEdit` applies one deterministic line-level transform. All offsets
are UTF-16 code units so hosts can feed the result straight into their
text engines. The payload is `{ "operation": "toggleLineComment" |
"duplicateLine" | "deleteLine" | "moveLineUp" | "moveLineDown" | "copyLineUp" |
"copyLineDown", "source": string, "selectionStart": 0, "selectionLength": 0,
"commentToken": "//" }`. `selectionStart` and `selectionLength` are clamped
into the document. `commentToken` is required by `toggleLineComment` and
rejected with `invalid_request` otherwise. The response is
`{ "applied": true, "text": "...", "replacedStart": 0, "replacedLength": 9,
"selectionStart": 8, "selectionLength": 0 }` where `text` replaces
`[replacedStart, replacedStart + replacedLength)` and `selection` is the range
to restore. `applied: false` with every other field omitted marks a legitimate
no-op such as moving the first line up; callers must leave their text view
unchanged and must not consume the keyboard shortcut.

For a local edit the host may send a window of complete lines as `source`.
Include the covered lines and one neighbor on each side when present,
including the last neighbor's entire line separator. Dropping its separator
can hide an empty neighbor at a false EOF. All offsets are relative to the
window. Apply the replacement once as one undoable edit, adding the window
origin to both output ranges only if the document revision is still current.

`editor.canApplyLineEdit` accepts the same inputs for a window of at most
1 MiB of UTF-8. Supply the text exactly once, either in `source` or through
the borrowed document ABI with `source` omitted. It returns
`{ "applicable": true | false }` using the same selection and line rules as
`editor.lineEdit`, without constructing a replacement. If false, propagate
the key. Otherwise dispatch the edit asynchronously on that same snapshot.
The original command still accepts full documents.

Core does not know which token a language uses: the host resolves
`commentToken` from its language registry, where every language — bundled or
contributed by a plugin through `languages[].configuration.lineComment` —
declares its own comments. Deterministic cases are pinned by
`rust/fixtures/editor/line-edit-v1.json`.

`network.proxyPolicy` normalizes the stored proxy settings into the policy a
network stack must apply. It accepts `{ "mode": "system" | "direct" |
"custom", "proxyType"?: "http" | "socks5", "host"?: string, "port"?: number,
"username"?: string, "password"?: string, "passwordIdentity"?: {
"proxyType": "http" | "socks5", "host": string, "port": number,
"username": string }, "exclusions"?: string[] }` (`port` must fit in 16 bits,
otherwise the request is rejected with `invalid_request`) and returns
`{ "policy": "system" | "direct" | "custom", "proxyType", "host", "port",
"username", "password", "exclusions", "exclusionRules", "invalidExclusions",
"configured" }`.

An optional `passwordIdentity` binds a restored password to its saved proxy
type, host, port and username; a mismatch removes the password. Host matching
is ASCII case-insensitive after trimming; usernames are case-sensitive after
trimming. Omit the identity only for a password explicitly entered for this
candidate, never for a restored secret. Hosts persist the identity together
with the secret in the OS credential vault, not as independently mutable
preferences. Legacy unscoped saved passwords require re-entry rather than
being rebound to the current endpoint.

Hosts and usernames are trimmed, empty exclusion entries are
dropped, and passwords keep every character. A custom server without a host
or port normalizes to `policy: "system"` with `configured: false`; system and
direct never carry credentials, so hosts can forward the plan to their network
stack without a second credential-scoping decision. Deterministic cases are
pinned by `rust/fixtures/network/proxy-policy-v1.json`.

Core alone reads what an exclusion entry means. For a custom policy,
`exclusionRules` lists the entries as `{ "kind", "value" }` in entry order, a
repeated rule once, and `invalidExclusions` lists the trimmed entries that have
none of the forms below; both are empty for system and direct. Entries are
compared lowercase and without one trailing dot:

| Entry | `kind` | `value` |
| --- | --- | --- |
| `<local>` | `local` | empty |
| `address/prefix` with a valid prefix length | `cidr` | network address with the host bits cleared, `/`, prefix length |
| an IPv4 or IPv6 address, IPv6 optionally in brackets | `ip` | canonical address |
| `*.domain` or `.domain` | `suffix` | `domain` |
| any other name | `host` | the name |

A name must not be empty or contain white space, `*`, `/`, `:`, brackets,
angle brackets, or an empty label; an entry such as `*`, `*.`, `10.0.0.0/33`
or `example.com:8080` is invalid and sends no host direct.

A request goes direct when its host, lowercase and without one trailing dot,
matches any rule; an empty host never does. `host` matches an equal host;
`suffix` matches the domain itself or a host ending with `.` and the domain;
`ip` matches a host that is an equal address of the same family; `cidr`
matches a host that is an address of the same family inside the block, so an
IPv4-mapped IPv6 host matches neither an IPv4 address nor an IPv4 block; an
IPv6 host may carry a non-empty `%zone`, which is not compared; `local` matches
a host that is not an address and contains no dot. Network stacks apply exactly this comparison
and replay `rust/fixtures/network/proxy-bypass-v1.json`, whose cases list the
rules of each exclusion list and which hosts go direct.

The `debug.*` commands are the shared Debug Adapter Protocol boundary. Rust
owns DAP framing, request sequences, response correlation, initialization and
execution state, deterministic breakpoint sets, and normalized thread, stack,
scope, variable, evaluation, output, stop, continue, and termination events.
Platforms own adapter discovery, sockets or process pipes,
native process termination, persistence, and UI rendering.

`debug.validateAdapterEndpoint` accepts exactly `{ host, port }`. `host` is a
bare IPv4, unbracketed IPv6, or DNS name, not a URL, authority, credential,
path, or scoped address; `port` is an integer from 1 through 65535. It returns
`{ host, port, remote }`, preserving the input. `localhost` (case insensitive),
127.0.0.0/8 and `::1` are loopback; every other spelling requires remote
consent, without resolving DNS. Invalid inputs return `invalid_request`.
Compatibility cases live in `rust/fixtures/debug/adapter-endpoints-v1.json`.
The platform obtains approval before connecting a non-loopback endpoint, once
per connection with no remembered approval, and warns that plain TCP provides
neither authentication nor encryption. This endpoint is the **IDE-to-adapter**
address, not a `targetBindings.connection` debuggee address.

The macOS launch envelope may carry optional `adapterEndpoint: { host, port }`
beside `arguments`. Its session manager selects an already-running DAP server
instead of starting a local adapter. Missing platform support fails without a
local fallback. This host-only field is not forwarded as DAP arguments: Core's
launch configuration ignores it. `request` still independently chooses `launch`
or `attach`. The provider's language-server port source remains loopback-only.
Closing the byte stream never terminates the external server, shared language
server or user-managed tunnel. DAP disconnect retains its request-specific
ownership: an `attach` sends `terminateDebuggee: false`, while a `launch` can
terminate the debuggee it launched. On user stop, the TCP host makes a
bounded best-effort drain of queued frames (including disconnect) for up to one
second before closing; this is local write completion, not a remote acknowledgement.
Failure and explicit transport abort close immediately. There is no automatic reconnect or request
replay. Proxy/tunnel implementations and plugin `tcpPort` / `tcpAnnounced`
process hosting are not enabled by this API; `tcpAnnounced` hosting reads its
endpoint through `debug.adapters.readAnnouncement`.

The `debug.transport.*` commands hold the lifecycle rules of that byte stream
so every platform network layer shares one rule set. They are separate from the
DAP session state: Core never opens a socket, resolves DNS, reads a clock or
sees the bytes. The platform keeps the socket, the DNS and system timers, and
the queued frames; only byte counts cross the JSON boundary.

`debug.transport.policy` ignores its payload and returns `{ limits,
initializationMilliseconds }`. `limits` holds `discoveryMilliseconds` (10000,
endpoint discovery such as a cold language-server start), `connectMilliseconds`
(10000), `writeMilliseconds` (10000, one stalled write, never the length of a
session), `bufferedBytes` (8 MiB), `bufferedWrites` (1024) and
`drainMilliseconds` (1000). `initializationMilliseconds` is the connect budget
plus 10000, the window a DAP `initialize` round trip gets, so a session never
gives up before its transport does.

`debug.transport.handle` accepts exactly `{ transportId, event }` and returns a
step `{ generation, phase, outcome, effects }`. `transportId` is a host-chosen
non-empty identifier of at most 512 bytes. Only a `start` event creates a
transport. A callback for an unknown or released one is `ignored`, and `send`
to it is `rejectedNotRunning`. `event.type` is one of:

- `start { limits?, directStream? }` begins a lifecycle; `limits` overrides any of the six
  defaults with an integer from 1 through 2147483647, otherwise
  `invalid_request`. A repeat while running is `ignored`. A `start` while the
  previous lifecycle is draining replaces it. With `directStream: true`, the
  connect deadline starts immediately and Core asks the host to open a stream.
- `send { bytes }` queues one frame of that size. The host keeps the bytes in
  first-in, first-out order. An empty frame is accepted and queued as nothing.
- `stop {}` is a user cancel: silent teardown, no termination.
- `finishSendingAndStop {}` flushes queued frames of a ready stream for at most
  `drainMilliseconds`, then closes silently; with nothing queued or before the
  stream is ready it closes at once. While draining, new `send` is
  `rejectedNotRunning`, received data is `ignored` and any failure is silent
  because the owner already released its session.
- `endpointResolved { generation, host, port }`, `connectionReady`,
  `dataReceived`, `peerClosed`, `failed { message }`, `writeCompleted {
  writeId }` and `timerFired { timerId }`, each carrying the `generation` the
  host captured when it started the work being answered. `port` is a signed
  integer so that an out-of-range provider value fails the transport
  (`invalidEndpoint`) instead of the request.

Every event field is checked strictly: an unknown event, an unknown field or a
missing field is `invalid_request`.

`generation` rises whenever outstanding work is invalidated (a start, a finish,
a stop). A callback whose generation is not the live one, or that arrives in
the wrong phase, is `ignored`. Timer and write ids are unique per transport and
never reused, so a timer the host failed to cancel and a write completion from
a replaced write are `ignored` too. `phase` is `stopped`, `discovering`,
`connecting`, `ready` or `draining`. `outcome` is `applied`, `ignored`,
`rejectedNotRunning` or `rejectedBufferLimit`. The last one means the queue went
over its byte or count budget: Core has already failed the transport and the host
rejects that one `send`.

`effects` is an ordered list the host runs top to bottom:

- `discoverEndpoint` asks for the endpoint and reports `endpointResolved` or `failed`.
- `armTimer { timerId, purpose, afterMilliseconds }` and `cancelTimer { timerId }`.
  `purpose` is `discovery`, `connect`, `write` or `drain`. The host reports
  `timerFired` when an armed timer elapses.
- `connect { host, port }` opens the socket; `port` is already 1 through 65535.
- `openStream` opens a direct byte stream, such as a workspace process's stdio.
  It reports `connectionReady`, `dataReceived`, `peerClosed` and `failed` as a socket does.
- `write { writeId, bytes }` sends the oldest queued frame, which has that size,
  and reports `writeCompleted` or `failed`. At most one write is in flight.
- `deliverData` forwards the received bytes to the owner.
- `close` cancels pending discovery, unhooks and stops the socket and drops
  queued frames.
- `reportFailure { reason, message? }` shows the failure on the owner's error
  output. `reason` is `startupTimedOut`, `writeTimedOut`, `bufferLimit`,
  `invalidEndpoint` or `host`. The platform owns the localized text of the first
  four; for `host` the message is the host's own upstream diagnostic, echoed
  back unchanged.
- `notifyTermination { exitCode }` ends the owner's session: 0 for a clean peer
  close, 1 after a failure. It comes last, after `reportFailure`.

A host that re-enters Core while it runs a step's effects, for example an error
observer that restarts the transport, compares the live generation with the
step's and abandons the remainder of the older step. `debug.transport.release`
accepts `{ transportId }` and returns `{ released }`; hosts call it after `stop`
once they dropped the socket. Releasing a registration resets its generation,
timer and write counters. A host that restarts after releasing Core state must
use a fresh `transportId` and reject callbacks from the previous registration
before dispatching them or touching native timer handles. Host-side Core call
failures must tear down native resources for `send` as well as callback events;
an error observer restarting the stream invalidates the old termination too.
Scripted scenarios, with the exact steps expected,
live in `rust/fixtures/debug/transport-lifecycle-v1.json`; platform adapter
tests can replay them.

`debug.createSession` accepts `{ sessionId, adapterId, rootPath,
supportsRunInTerminalRequest, disabledCapabilities? }`.
`disabledCapabilities` carries the plugin adapter's `capabilities.disabled`
from the launch plan; Core forces those DAP capabilities off in the session's
published capabilities, and a host that omits the field disables nothing. It does not
open a socket or launch a process. It returns a session update in
`initializing` state with an ordered `outboundFrames` array. Each frame is a
complete Content-Length-framed byte sequence encoded as base64. Every Debug
command returns the same update shape: `{ sessionId, state, outboundFrames,
events }`. The platform writes frames in array order and feeds received chunks
back through `debug.receive` as `{ sessionId, dataBase64 }`; partial and
consecutive messages are buffered and reduced in Rust.

A host running the adapter on a remote workspace supplies the request
envelope's `remoteWorkspace` on `debug.createSession`, with `rootPath`
equal to its native document root. Core retains that mapping with the
debug session. It projects outbound breakpoint sources, `program` and
`cwd` into the host namespace and adapter source locations back into
document paths. Further requests use the debug session ID, including when
the original remote attachment has disconnected.

When `supportsRunInTerminalRequest` is true, the initialize frame advertises
the native host's terminal capability. An adapter `runInTerminal` reverse
request becomes a deterministic `runInTerminalRequested` event containing a
Core-generated `requestId`, terminal kind, title, working directory, ordered
argument vector, sorted environment changes, and shell-interpretation flag.
The platform launches the process through its PTY/ConPTY adapter and calls
`debug.runInTerminalResponse` with `{ sessionId, requestId, success, processId?,
shellProcessId?, message? }`. Core validates process identifiers, emits the DAP
response, ignores duplicate or expired completions, and fails pending terminal
requests when the session disconnects. The shared compatibility cases are in
`rust/fixtures/debug/run-in-terminal-v1.json`.

`debug.launch` accepts an `operationId` and a language-neutral configuration
containing `name`, request kind (`launch` or `attach`), provider arguments, and
optional portable `steppingFilters`.
Test launches are not a Core command: a debug adapter plugin resolves test
selections to launch arguments in its own backend and submits them through
`debug.launch` like any other configuration.
Launch submitted during initialization is retained until the initialize
response. Core projects the stepping filters into the launch argument the
adapter declared in its `stepFilters` feature unless the provider arguments
already contain an explicit value; an adapter without that declaration never
receives invented launch arguments.
`debug.steppingFilters` accepts `{ adapterId, filters? }`; omission of `filters`
returns an unfiltered policy, while a supplied value is trimmed,
sorted, de-duplicated, and validated before persistence or launch. Omitted
fields inside a supplied value are empty or false, so adapters never inherit
another adapter's policy. Adapter defaults come from the plugin's declared
debug-adapter defaults, and class patterns are passed through to the adapter
unchanged, so an adapter may use its own placeholder and wildcard syntax.
The portable cases are in
`rust/fixtures/debug/stepping-filters-v1.json`.

Normalized stack frames include `isFiltered`. Core derives it from the active
class filters using the DAP frame name, source path, presentation hint, and
session root. This classification is presentation metadata only: Core returns
the complete ordered stack, while native UIs may collapse consecutive matching
frames and must allow users to expand them. `debug.setBreakpoints` accepts
one-based line and optional column,
enabled state, condition, hit condition, and log message values. Rust sorts and
de-duplicates the complete source set, retains disabled entries without sending
them to the adapter, waits for the DAP `initialized` event, then sends all
sources in deterministic path order followed by `configurationDone` when the
adapter supports it. This allows native products to mute or restore breakpoints
without maintaining a second protocol representation.

`debug.setExceptionBreakpoints` accepts adapter-defined filter identifiers,
enabled state, and an optional condition. Rust trims, sorts, and de-duplicates
the complete selection, retains disabled filters without sending them, and uses
DAP `filterOptions` only when the adapter negotiated that capability. Before a
native client has configured a selection, Rust adopts the adapter's declared
defaults so the first `initialized` flow sends exception filters before source
breakpoints and `configurationDone`.

`debug.setFunctionBreakpoints` accepts a method or function name, enabled
state, condition, and hit condition. Rust retains the complete sorted set,
omits disabled entries, and sends DAP `setFunctionBreakpoints` before source
breakpoints only when the adapter negotiated function-breakpoint support.

Data breakpoints use DAP's required two-step flow. The native client first calls
`debug.dataBreakpointInfo` with the selected variable name plus its parent
`variablesReference` and current frame. Rust Core correlates the response by
`operationId` and returns the adapter-owned `dataId`, display description,
allowed access modes, and `canPersist`. The client then calls
`debug.setDataBreakpoints`; Core keeps the complete deterministic set, omits
disabled entries, and sends access type, condition, and hit count only when the
adapter negotiated data-breakpoint support. Native clients must discard IDs
whose `canPersist` is false when the debug session ends.

`debug.setInstructionBreakpoints` replaces one session's instruction (address)
breakpoints. Each entry carries an opaque `instructionReference` (the address
string the adapter reported, never a JSON number, because a 64-bit address can
exceed the JavaScript safe integer range), an optional byte `offset`, `enabled`,
`condition`, and `hitCondition`. Core validates the reference text, sorts and
deduplicates by reference and offset, keeps the set in the session, and sends DAP
`setInstructionBreakpoints` only after the adapter advertised
`supportsInstructionBreakpoints` and sent `initialized`. Clients keep the set per
session and never persist or replay it: an address is only valid for one run of
one process.

`debug.setBreakpointsMuted { sessionId, muted }` mutes or unmutes every
breakpoint stored for one session and returns the session update. While muted,
Core keeps the stored source, exception, function, instruction and data sets and
keeps accepting replacements, but sends each kind empty, so the adapter stops on
none of them. Toggling resends, after `initialized`, only the kinds that hold an
enabled entry (source paths one by one); repeating the current state sends
nothing. A child session starts muted when its parent is. Clients call it for
every session, including one they start while muted, right after
`debug.createSession` and before its first breakpoint set.

`debug.execute` accepts an optional `granularity` of `statement`, `line`, or
`instruction` on `next`, `stepIn`, `stepOut`, and `stepBack`. Core forwards it as
the DAP `granularity` argument only when the adapter advertised
`supportsSteppingGranularity`; otherwise it omits the field and the adapter steps
by its default unit. Clients use `instruction` while a disassembly view is open.

`debug.inspect` also accepts the kinds `disassemble` and `readMemory`. Both take
an opaque `memoryReference` and are rejected unless the capability snapshot
reports them supported (`adapter` and registered extension and `authorized`) and
the session is paused. `disassemble` additionally takes `offset` (bytes),
`instructionOffset` (negative asks for instructions before the reference),
`instructionCount`, and `resolveSymbols` (default true), and returns
`instructions` with `address`, `instructionBytes`, `instruction`, an optional
`symbol` on the first instruction of a symbol, and an optional `sourcePath` and
`line`. `readMemory` takes `offset` and `count` and returns `address`,
`unreadableBytes`, and base64 `dataBase64`, like DAP. Core never does address
arithmetic and never opens `writeMemory`: reading is the only memory operation,
and writing would need its own authorization. Both results are tied to the
`stopGeneration` they were requested in, so a late reply after the debuggee
resumed is dropped as stale.

A stack frame without debug info has no usable file or line. When the adapter
sends neither a source path nor a `sourceReference`, Core reports
`line` 0 and no `sourcePath` for it, and carries the adapter's
`instructionPointerReference` so clients can anchor the disassembly on the frame
instead of showing a made-up file or line 1. A scope whose DAP
`presentationHint` is `registers` is passed through with that hint; the host has
no register table of its own, so register names, groups, and values are the
adapter's. The compatibility cases are in
`rust/fixtures/debug/projection-v2-examples.json`.

`debug.setVariable` accepts the selected variable's parent `variablesReference`,
name, and replacement text. Core permits mutation only while paused and after
the adapter advertises `supportsSetVariable`, then returns the adapter's
normalized replacement value and optional type through the caller's
`operationId`.

`debug.execute` covers continue, pause, step over, step in, step out, step back,
restart, terminate, and capability-gated single-thread execution. Rust Core rejects stepping unless the session is paused
and a thread is selected, and gates step back, restart, and terminate against
the adapter capabilities negotiated during initialization. Restart and
terminate are session-level requests and never receive a stale `threadId`.
Single-thread pause, continue, and stepping preserve the paused session when
the adapter reports that other threads remain stopped.

`debug.cancelOperation` removes the matching pending request before emitting a
terminal failure, so a late adapter response cannot mutate current UI state. If
the adapter advertises `supportsCancelRequest`, Core also sends DAP `cancel`
with the original request sequence. Native hosts own monotonic deadlines and
invoke this command with `cancelled` or `timedOut`; the macOS reference product
uses a bounded 10-second deadline for interactive inspections and mutations.

Smart step into and run to cursor keep DAP's target lookup explicit. Clients
use `debug.inspect` with `stepInTargets` and a frame, or `gotoTargets` with a
source path and one-based cursor coordinates. Core normalizes the returned
targets and correlates them to the caller's operation. The selected target is
then passed as `targetId` to `debug.execute` using `stepIn` or `goto`; both
flows are rejected unless the adapter advertised the matching capability.

The successful DAP initialize response emits a normalized `capabilities` event.
It includes conditional, hit-count, log, function, data, and exception
breakpoint support; variable mutation; restart and terminate requests; step
back; exception information; request cancellation; single-thread execution;
step-in targets; goto targets; console completions; and ordered exception filters. Native UIs
must treat capability state as unknown until this event arrives and hide or
disable unsupported actions after negotiation.

`debug.execute` correlates continue, pause, next, step-in, and step-out to the
caller's `operationId`. `debug.inspect` supports `threads`, `stackTrace`,
`scopes`, `variables`, `evaluate`, and capability-gated `exceptionInfo`;
required thread, frame, variable reference, and expression fields are validated
before a request is emitted. A `variables` inspection may additionally carry
`variableFilter` (`named` or `indexed`), zero-based `start`, and positive
`count`; Core maps them to DAP `filter`, `start`, and `count` and rejects those
fields for every other inspection kind. Normalized scopes, variables,
evaluations, and variable-mutation results include non-negative
`namedVariables` and `indexedVariables` counts, using zero when the adapter
omits or reports an invalid negative value. The compatibility cases are in
`rust/fixtures/debug/variable-paging-v1.json`.

A `variables` row or the `variable` returned by `evaluate` includes `lazy: true`
only when the adapter sets `presentationHint.lazy` to true. On first expansion,
the client can request `variables` using the supplied `variablesReference` to
resolve the value. Otherwise Core omits `lazy`.

Only `variables` rows can include `editSuggestion`, a pair of strings
`[prefix, suffix]` for previewing an edit. For example, when row `0` has
`evaluateName` equal to `xs.get(0)`, the pair `["xs.set(0, ", ")"]` wraps
the proposed value. Core offers this hint only for a simple identifier
followed by `[index]` or `.get(index)` with a matching numeric row name.
Generating the hint does not execute an assignment or guarantee that the
value is writable. The debugger decides whether to accept a submitted edit.

An `evaluate` inspection may carry `context` (`watch`, `hover`, `repl`,
`clipboard`, or `variables`) and defaults to `watch`. Native consoles send
`repl`, which adapters such as lldb-dap use to run their own debugger commands
(`bt`, `p total`) and answer with plain text in the evaluation result. Other
inspection kinds ignore `context`; Core rejects any value outside that list.

A `completions` inspection asks the adapter for Debug Console proposals. It
carries the typed text in `expression`, an optional UTF-16 caret `column` that
counts from 1 and defaults to the end of the text (Core rejects a caret outside
the text), and an optional `frameId`. It is rejected unless the adapter
advertised `supportsCompletionsRequest`. The result lists items with `label`,
`text` (the label when the adapter sends none), optional `detail` and `kind`,
and an optional `start`/`length` range of the typed text the item replaces, in
zero-based UTF-16 units. Adapters such as lldb-dap send no range; the client
then replaces the word ending at the caret. Items without a label are dropped.

A normalized stack frame carries `sourceReference` when the adapter serves the
frame's source itself (a positive DAP `source.sourceReference`, for example
lldb-dap's `dyld\`start`). Such a frame has no file the editor can open, so
native clients must not treat its `source.path` as a workspace file.

Exception information is available only while
paused and normalizes the exception type, description, break mode, optional
stack trace, evaluation name, and nested exception details. An adapter that
supplies the type, description, and break mode without an expandable exception
object reference leaves native clients to inspect ordinary frame scopes for
local state.
Terminal operation events are exactly one of `operationCompleted` with a typed
result or `operationFailed` with the adapter command and safe message. Other
ordered events are `stateChanged`, `initialized`, `output`, `stopped`,
`continued`, `terminated`, and `breakpoint`. Source coordinates are one-based.
Source breakpoint confirmations include optional `requestedLine` alongside the
adapter-resolved `line`. Core retains their association by adapter breakpoint ID,
so later location-free `breakpoint` events preserve both the requested anchor and
resolved location. Responses to superseded per-file sets are discarded. Platforms
persist the requested anchor and may display the resolved line; placement alone
does not imply that bytecode was bound or that execution will suspend there.
The correlation fixture is `rust/fixtures/debug/breakpoint-binding-v1.json`.
The compatibility flow is captured in
`rust/fixtures/debug/dap-session-v1.json`; exception normalization cases are
captured in `rust/fixtures/debug/exception-info-v1.json`.

`debug.disconnect` emits the protocol handshake and enters `terminating`.
`debug.disconnect` accepts an optional `terminateDebuggee: boolean`. When it is
absent, Core derives DAP `terminateDebuggee` from the session's request kind:
`launch` uses `true`, while `attach` and a session stopped before either request
use `false`. A provided value applies to `launch` sessions only, so a user can
keep a local debuggee running. An `attach` session never terminates the external
process, even when `terminateDebuggee: true` is sent. This prevents a remote
detach from killing a process the IDE does not own.
The compatibility cases are in
`rust/fixtures/debug/disconnect-policy-v1.json`. The platform keeps the
socket or process alive long enough to flush the frame, then closes it and
calls `debug.destroySession`. A session allocates no process, socket, timer, or
background task, and no session exists until Debug is used.

A child session never outlives its parent. `debug.destroySession` removes every
descendant together with the parent and returns their IDs as
`destroyedChildSessionIds`, so the platform can close those transports instead
of leaving them attached to a session Core no longer knows.

`lsp.builtinCompletions`, `lsp.builtinHover`, and `lsp.builtinNavigation` are
the no-process lightweight language path. They accept current-file text, an
absolute `filePath`, and a zero-based LSP position. Completion returns
current-file identifiers with text edits for the active prefix. Hover returns
the current identifier as markdown. Navigation returns current-file locations;
definition prefers declaration-looking occurrences, while references returns
all matching identifier occurrences. These commands are deliberately
text-level fallbacks; precise type-aware behavior belongs to a started language
server.

`lsp.mergeCompletions` accepts `{ lists: [{ labels, isIncomplete }] }` ordered
from the highest-priority provider to the lowest and returns
`{ keep: [[index]], isIncomplete }`. A provider's own candidates are never
collapsed, so overloads that share a label stay visible; a lower-priority
candidate is dropped when a higher-priority provider already offered the same
label. Only labels cross the boundary and the platform applies the indices to
its full items. A host with a single completion provider (Windows today) keeps
that provider's list unchanged and does not call the command. Cases:
`rust/fixtures/lsp/completion-merge-v1.json`.

`lsp.activationPolicy` accepts `{ state, event, nowMs }` and returns
`{ state, decision, retryAfterMs }`. `event` is `automaticStart`,
`explicitStart`, `startFailed`, or `ready`; `decision` is `allow`, `wait`, or
`explicitRetryRequired`. The platform stores the returned `state` per server
identity (language or provider plus workspace root) and passes it back
verbatim; `null` means no failure history. After each failure automatic starts
wait 5000 ms, and after 3 consecutive failures only an explicit start (restart,
retry, or repair) may run. A ready session or an explicit start clears the
history. `nowMs` must come from a monotonic clock; a reading earlier than the
stored failure restarts the cooldown. Cases:
`rust/fixtures/lsp/activation-policy-v1.json`.

`lsp.problems.query` accepts the displayed diagnostics as
`{ fileKey, displayPath, line, column, severity, message, source, code }`
together with `groupBy` (`file` default, `severity`, `none`), `sortBy`
(`severity` default, `file`, `position`), and an optional `filter`
(`severities`, `fileKey`, `source`, `query`). It returns `groups` (each with a
stable `key`, `indices` into the submitted list, and per-severity `counts`),
`files` (file summaries in file order regardless of `groupBy`),
`visibleCounts`, and `totalCounts`. `fileKey` is the platform's native file
identity; `displayPath` is the workspace-relative path and orders files with
the Project view's natural file-name order; file groups also carry `name`
(its last segment) and `folder` (the rest, empty at the root). Severity is the
LSP number; missing or out-of-range values are unknown (`0`) and rank last.
The request also carries the platform-held tree state: `collapsed` (the keys
of closed group nodes; unknown keys are ignored) and the `selected` row key.
The response lays the tree out the way IntelliJ IDEA's Problems window does:
`rows` are the rows that show from top to bottom, each with `key`, `kind`
(`group`, `diagnostic`), `depth`, `expanded` (group nodes only), `group`, and
`shows` (the diagnostic the row previews and opens: itself, or the first under
a node). Group nodes (`file:<fileKey>`, `severity:<n>`) head their diagnostics
at depth 1; with `groupBy` `none` there are no nodes and the diagnostics sit at
depth 0. A diagnostic's key is `diagnostic:<line>:<column>:<ordinal>:<fileKey>`,
where `ordinal` counts the earlier submitted diagnostics at the same file and
position, so a selection stays on a diagnostic the server republishes at
another index. `selected` and `selectedRow` name the selected row: an absent
or unknown key selects nothing, a diagnostic a closed node hides moves the
selection to that node, and a diagnostic that is gone moves it to its file's
node when the list is grouped by file and the file still shows. Cases:
`rust/fixtures/lsp/problems-query-v1.json`.

`lsp.references.query` accepts the Find Usages answer as
`{ locations: [{ fileKey, displayPath, line, column }] }` together with the
platform-held tree state: `rootCollapsed`, `collapsed` (the `fileKey`s of
closed file nodes; unknown keys are ignored), and the `selected` row key. It
returns `groups` (one per file in the natural file-name order of
`displayPath`, each with `key` `file:<fileKey>`, `fileKey`, `displayPath`,
`name`, `folder`, and `indices` into the submitted list ordered by line and
column, then submission order) and `rows`, the rows that show from top to
bottom. A row has `key` (`root`, `file:<fileKey>`, or `usage:<index>`),
`kind` (`root`, `file`, `usage`), `depth`, `expanded` (nodes only), `group`
(files and usages), `shows` (the usage the row previews and opens: itself, or
the first usage under a node), and `previous`/`next` (the usages before and
after it in tree order, counting usages under closed nodes; absent at the
ends), so the platform steps through usages without another call. `selected`
and `selectedRow` name the selected row: an unknown or absent key selects the
first usage, and a row a closed node hides moves the selection to that node.
An empty answer returns no rows and no selection. Every location is kept;
none is filtered or merged with another on the same line. The platform keeps
the tree state, focus, and file reading, and queries again after a new
answer or an expand, collapse, or selection change. Cases:
`rust/fixtures/lsp/references-query-v1.json`.

`lsp.references.lines` accepts `{ texts, usages: [{ text, line, column,
endLine, endColumn }] }`, where `text` indexes the distinct line texts (so a
long line with several usages crosses the boundary once) and positions are
zero-based UTF-16. It returns one `{ text, ranges: [{ start, length }] }` per
usage, in order. The usage is highlighted from `column` to `endColumn` on its
line, or to the end of the line when it runs onto later lines; an empty or
reversed range is not highlighted. The line is shown with the rule of search
result rows (`lithe_text::line_preview`): indentation and line break dropped,
the front cut and replaced by `…` when the usage starts more than 32 units in
(16 units stay before it), and the text bounded to 240 bytes at a character
boundary. A `text` index past `texts` is `invalid_request`. Cases:
`rust/fixtures/lsp/references-lines-v1.json`.

Core ships no built-in language-provider catalog. Every language server comes
from a plugin's `languageServers` declaration, which Core validates and plans.

The `lsp.*Server`, `lsp.*Document`, `lsp.request`, `lsp.pollEvents`, and
`lsp.waitEvents`
commands are the semantic LSP runtime boundary. `lsp.startServer` accepts the
provider ID, selected executable/arguments/environment, root URI, working
directory, initialization options, optional `locale` (a bounded well-formed RFC 5646
§2.1 BCP 47 language tag of at most 64 ASCII bytes; omitted or `null` omits LSP
`initialize.locale`, and an invalid value is rejected pre-spawn with `invalid_request`
and `details: "locale"`, tested in `rust/fixtures/lsp/initialize-locale-v1.json`), and the
optional `pluginId` of the plugin that owns the process, its optional
`workspaceConfiguration` (an object, plugin-owned sessions only), its
optional `hostServices` (the launch plan's `backend.hostServices`;
plugin-owned sessions only; legacy service grants or full public host-method names Core defines),
optional `functionRelayEnabled` (defaults to `true`; `false` keeps direct
host-to-session function calls but excludes the session from incoming and outgoing
cross-plugin routing, including the corresponding host service grants),
its optional `hostOptions` (plugin-owned sessions only; `editor:{actionIcons,
actionSourceBytes, providerTypes}` declares the icons, collector source bound and
provider types the host implements, reported through `lithe/host/getCapabilities`
to sessions granted the matching editor methods), plus
initialize, request, and shutdown deadlines. Omitted
`initializeTimeoutMilliseconds` allows 60000 milliseconds for one startup
handshake (previously 10000); cold runtime loading can exceed ten seconds.
An explicit deadline still takes precedence. Cancellation and timeout still
terminate and dispose of the owned process tree; this does not add retries or
change feature-request deadlines.
Rust owns the returned
session's child process, stdin/stdout/stderr, framing buffer, JSON-RPC request
IDs, document versions, pending deadlines, capabilities, diagnostics, and
graceful/forced termination.

For a language server declaring remote support and launched with a remote
workspace binding, `remoteCommands` can supply an ordered list of bare command
names. In this mode `executablePath` must be empty. The remote host selects the
first candidate it finds in an absolute directory on its login `PATH`.
Launch environment overrides apply to the child after that selection.

If ordinary `lsp.startServer` fails after process creation, Core retains any
incomplete disposal in an internal cleanup backlog, since no session identity
was returned to the caller. A subsequent explicit startup attempt retries at
most one bounded disposal and refuses to launch another process while cleanup
remains incomplete. The original startup error is preserved. Native owners
using the in-process registration callback retain their registered identity
even when startup returns an error and retry `lsp.destroyServer` themselves.

`lsp.stopServer` accepts `{ sessionId, waitMilliseconds? }` (rejecting unknown
fields) and returns `{ state, disposable }`, where `disposable` is `true` only
when `state` is a terminal state (`stopped` or `failed`). Omitted, `null`, or
`0` `waitMilliseconds` initiates shutdown and returns the current lifecycle
receipt immediately without blocking. The shutdown frame is queued for the
session's outbound writer instead of written on the caller's thread, and a
session that has not initialized yet is terminated by a session-owned worker
rather than on the caller's thread, so a stalled stdin or a slow remote
PROCESS_KILL never extends the wait; the shutdown deadline still terminates
the process. Positive `waitMilliseconds` values are
clamped to 60000 milliseconds, block until the session reaches a disposable
terminal state or the bound elapses, honor cooperative cancellation, and never
drain the session's event queue. Lifecycle transitions are monotonic: `stopped`
and `failed` are absorbing, `stopping` advances only to `stopped` or `failed`,
early-exit broken stdin/stdout pipes during shutdown degrade to forced process
termination and finish `stopped` rather than `failed`, and late `initialize`
replies arriving during or after shutdown never resurrect `ready`.

`lsp.destroyServer` accepts `{ sessionId }` and rejects non-disposable sessions
with `invalid_request`. For a terminal session (`stopped` or `failed`), Core
verifies process-tree disposal, flushes buffered `stderr` output within a
bounded grace window, atomically removes the session from the registry, and
returns `{ destroyed: true, state, events }` with all remaining queued runtime
events drained before removal. When a child keeps the pipe open, the final
drain includes the partial line already buffered at the end of the grace window.
For remote processes the receipt means the forced kill was acknowledged, the
resource was already gone, or the connection closed and the remote session
assumed cleanup. A pending request or an error on a live connection leaves
the session available for another destroy attempt. Committed `lsp.stopServer`, `lsp.destroyServer`,
`lsp.waitEvents`, and `lsp.pollEvents` successes are preserved across late
mid-flight cancellation so callers never lose drained events or a disposal
receipt. See `rust/fixtures/lsp/session-stop-destroy-v1.json`.

`lsp.documentIdentity` accepts `{ workspaceRoot, input, platform }` with the same
`posix | windows | auto` path syntax. It returns `{ document: { path, relativePath } | null }`.
`input` may be a file URI, native absolute path, or workspace-relative path.
Core reuses URI normalization and workspace containment; `path` uses the native
separator and `relativePath` uses `/`. File URIs decode percent escapes and
`localhost`; Windows drive/UNC aliases use existing case rules. Empty identities,
non-file URIs, URI queries/fragments, drive-relative/rooted-without-drive Windows
paths, the workspace root itself and outside targets return null. Native roots
must be absolute; invalid requests return `invalid_request`. This is lexical
placement only: it performs no I/O and grants no symlink or file access permission.
See `rust/fixtures/lsp/document-identity-v1.json`.

`lsp.documentUri` accepts `{ path, platform }` and returns `{ uri }`. `platform`
is `posix`, `windows`, or `auto`; `auto` recognizes drive and UNC paths and
otherwise treats an absolute path as POSIX. Paths must be absolute, contain no
NUL and fit within 131,068 UTF-8 bytes. Windows extended drive and UNC prefixes
are accepted. Core resolves lexical dot segments, preserves a trailing directory
separator, and percent-encodes reserved characters and UTF-8. Invalid paths
return `invalid_request`. See `rust/fixtures/lsp/document-uri-v1.json`.

`lsp.documentPath` accepts `{ uris, platform }` and returns `{ paths }`.
`platform` is `posix` or `windows`, the path syntax of the host that opens the
answers; unlike `lsp.documentUri` it takes no `auto`, because a URI does not
say which machine will open it. `paths` has one entry per URI, in the same
order: the native absolute path, or `null` when the URI names no local file
there. A request carries at most 1024 URIs; more, an unknown platform or an
unknown field return `invalid_request`. Only a `file:` URI with an empty or
`localhost` authority, no userinfo and no port resolves. Percent escapes are
decoded before the path is read, so `file:///D%3A/x` is `D:\x` on Windows; a
malformed escape, bytes that are not UTF-8 and a NUL in the decoded host or path resolve
to `null`. A `?query` or `#fragment` is not part of a path and is ignored.
POSIX answers keep `/` and refuse every other authority. Windows answers write
`\` for `/`: a drive path keeps its letter and loses the leading slash of
`file:///D:/…`, and a remote authority must name a UNC share whose host
carries no `:`, `/` or `\` and whose share is neither empty, `.`, `..` nor a
drive. This is lexical: it reads no file and grants no access to one.
See `rust/fixtures/lsp/document-path-v1.json`.

The `rootUri` of `lsp.startServer` and the `uri` fields of `lsp.syncDocument`,
`lsp.saveDocument`, `lsp.closeDocument`, `lsp.request`, and each
`lsp.workspaceFilesChanged` change accept
either an existing URI string or `{ path, platform }`. The related diagnostic
location URIs in `lsp.request` accept the same shape. Core converts path inputs
inside the existing request; virtual URI strings and opaque server data are not
rewritten. This does not add an IPC request for each document edit. When
matching published diagnostics, Core normalizes escape spelling and Windows
drive letters without treating an encoded `#`, `?`, or `/` as a URI separator.

`lsp.syncDocument` accepts `{ sessionId, uri, languageId, text?, contentChanges? }`.
The first sync emits `didOpen` at version 1. Later syncs emit `didChange` with
increasing versions. `contentChanges` follow LSP `didChange` semantics: they
apply in array order and each range is relative to the result of the previous
change, so a host that accumulates edits between syncs appends them in the order
they happened and sends the ranges of one simultaneous edit end to start.
Core replays them over the text it holds. `text` may be omitted alongside
`contentChanges`, which keeps a large document off the wire for every keystroke;
when it is present and disagrees with the replay, `text` replaces the document
and the notification is a full-text replacement. When the server advertised
incremental `textDocumentSync`, a successful replay is sent as range-based edits;
otherwise the replayed text is sent whole. Ranged edits without `text` fail with
`InvalidRequest` when they cannot be replayed, and with details
`documentNotSynchronized` when Core has never received the document; the host
then resends the full text. The response is `{ documentVersion, changed, uri }`;
`uri` is the exact resolved document identity used by the session.
submitting identical full text returns `changed: false`, preserves the version,
and emits no LSP notification.

`lsp.saveDocument` accepts `{ sessionId, uri, text }` after a successful native
save and returns `{ sent }`. The text is the exact saved snapshot, not the latest
possibly dirty buffer. Core sends `textDocument/didSave` only for an open,
ready document when the server advertised `textDocumentSync.save`; it includes
text only when `includeText` was requested. Unsupported saves, unopened documents
and snapshots superseded by newer synchronized edits return `sent: false` without
changing the document version or contents. Failed native saves never call this
operation. The host flushes current editor text before the save, including
edits made while the native write was in flight. Before launch, hosts retry
save notifications for clean open buffers and propagate transport failures
instead of treating disk persistence alone as launch readiness.
This is distinct from `didChange`: a server that keeps on-disk working copies
reloads them on save, so a later build observes the saved edits.
Shared cases: `rust/fixtures/lsp/document-save-v1.json`.

`lsp.workspaceFilesChanged` accepts a session ID and ordered file URI changes
whose `kind` is `created`, `changed`, or `deleted`. It emits one
`workspace/didChangeWatchedFiles` notification. Open documents remain owned by
versioned `lsp.syncDocument`; adapters must not duplicate those edits as watcher
events.

`lsp.buildRequest` accepts `{ sessionId, operationId?, method, params,
timeoutMilliseconds? }` and returns `{ operationId }`. `method` and `params`
are the `provider` field of a `build.modelPlan`, `build.dependencyPlan` or
provider-sourced `build.taskPlan`/`build.testPlan`, `build.testDiscoveryPlan`,
`build.prepareRunPlan`, `build.prepareDebugPlan`, `build.configurationPlan` or
`build.configurationEditPlan` result. It accepts `lithe/build/model` and
`lithe/build/dependencies`; `lithe/build/execute` and `lithe/build/test` with the
same bounded execution lifecycle; `lithe/build/discoverTests` with the raw result
lifecycle; `lithe/build/configuration` and `lithe/build/editConfiguration`; and
`lithe/build/prepareRun`, with execution progress but a raw launch
plan passed to `build.decodeRunPreparation` before native process startup.
`lithe/build/prepareDebug` also reports progress: raw native executable facts
pass through `build.decodeDebugPreparation` and the existing DebugAdapter
Registry, not private functions or a second DAP engine.
Typed `launchOptions` belong to the run method alone, together with host-owned
service/task preparation; any other method carrying them is `invalid_request`.
The decoder accepts a workspace cwd outside the instance
only when it matches the same host-validated explicit option. Native debug
preparation takes no launch options.
Other methods are `invalid_request`.
Every session offers
`capabilities.experimental.litheBuild: { versions: [0] }` in `initialize`; a
session whose process did not answer a version the host offered rejects the
request with `not_supported`, so a shared provider that does not speak the
protocol still serves its language. `timeoutMilliseconds` replaces the session's request
timeout for this request and is capped at one hour. The `requestCompleted`
event carries the provider's reply unchanged as `result.value`, which the host
passes to `build.decodeModel` or `build.decodeDependencies` as `result`;
cancellation and late results follow `lsp.cancelOperation`. Execution replies
are validated as `{exitCode: Int32, output: string}` and progress is mapped
from a Core-owned wire request ID to `requestProgress` for the still-pending
operation. See the [provider execution contract](../../shared/plugins/contract/v1/README.md#provider-task-execution).

`lsp.toolchainRequest` accepts `{ sessionId, operationId?, params,
timeoutMilliseconds? }` and returns `{ operationId }`. `lsp.startServer` takes
`toolchainProviders`, the manifest's provider IDs; only a plugin-owned session
with some offers `capabilities.experimental.litheToolchains: { versions: [0, 1],
providers }`. A backend answers
`{ version, providers }` with its manifest's `toolchainProviders` version. A non-empty,
duplicate-free subset of the offer emits a `toolchainProviders` runtime event
with `result: { providers }`; an unsupported version or invalid subset enables none. A request whose
`params.providerID` was not negotiated is `not_supported` with details
`plugin.toolchain.providerUnavailable`, and nothing is written. The
`requestCompleted` event carries `result.value: { id, response }`: the JSON-RPC
ID and the complete, unvalidated response, error replies included, which the host
passes to `toolchains.decodeReply` with the same `params`. The timeout is capped
at 60 seconds; cancellation and late results follow `lsp.buildRequest`.

`lsp.vcsRequest` accepts `{ sessionId, operationId?, vcs, operation, root,
tool?, arguments?, timeoutMilliseconds? }` and returns `{ operationId }`.
`operation` is a [VCS provider contract](vcs-provider-v1.md#lspvcsrequest)
operation name, never a method; Core checks `arguments`, adds the absolute
`root` and `tool` paths, and writes the operation's `lithe/vcs/*` request.
Only plugin-owned sessions offer `capabilities.experimental.litheVcs:
{ versions: [0] }`; a session whose process did not answer with a VCS ID and
every required capability, or answered another VCS than `vcs`, refuses the
request with `not_supported` and details `vcs.provider.unavailable`, and an
operation whose capability was not negotiated is `not_supported` with details
`vcs.capability.unsupported`. A successful negotiation emits a `vcsProvider`
runtime event whose `result` is `{ vcs, capabilities }`. The
`requestCompleted` event carries the provider's reply as `result.value`, which
the host passes to `vcs.decodeReply`; a failed request carries a `vcs.*`
`error.code` (the provider's own code only when the contract lists it).
Timeout, cancellation, and late results follow `lsp.buildRequest`.

A plugin-owned session started with `workspaceConfiguration` answers each
`workspace/configuration` item from it by `section` (an exact key wins over
a dotted path; no section returns the whole object, a missing one `null`) and
sends `workspace/didChangeConfiguration` with it after `initialized`.
`lsp.updateWorkspaceConfiguration` accepts `{ sessionId, configuration }`
(an object) and returns `{ sent }`: the new value replaces the stored one,
and is announced at once when the client is initialized or with
`initialized` otherwise. Host-owned sessions and stopping, stopped, or failed
sessions refuse it with `invalid_request`.

`lsp.functionRequest` accepts `{ sessionId, operationId?, function: { pluginID,
functionID }, params?, context?, timeoutMilliseconds?, nativeView? }` and returns `{ operationId }`.
Only the desktop host sets `nativeView: true` for native view business calls.
These have no deadline and reject a simultaneous `timeoutMilliseconds`. The host
cancels on request cancellation or view disposal. Normal completion, revocation
and session termination still retire the operation. The marker is not forwarded
to the backend. Ordinary calls retain their session default or explicit timeout.
It sends `lithe/function/invoke` to a session started with
`lsp.startServer.pluginId` equal to `function.pluginID` that negotiated
`capabilities.experimental.litheFunctions` and registered the function.
`params` must be a JSON object and defaults to `{}`. Refusals are
`invalid_request`, `not_supported`, or `permission_denied` with a
`plugin.function.*` code in `details`, in the order the
[plugin contract](../../shared/plugins/contract/v1/README.md#plugin-functions) defines. The
`requestCompleted` event carries the backend result as `result.value`; a
failed call carries `error.code` `plugin.function.failed`, `invalidResult`, or
`revoked` and, when the backend supplied one, `error.pluginErrorCode`.
Timeout, cancellation, and late results follow `lsp.buildRequest`. Core gives
each backend invocation a unique, opaque `operationID`; the backend echoes
that value in progress notifications. It is distinct from the host's
`operationId`, which may be reused after a previous call ends. Core only
forwards progress belonging to the current pending function request and
translates its ID to the host's ID: `requestProgress` has
`method: "lithe/function/invoke"` and `result: { operationID, message?,
percentage? }`, with both event and result referring to the host operation.
Every terminal path discards the function/request association, so late
progress or unregister requests cannot affect a later operation reusing that
host ID, including a build request.

A plugin-owned session publishes its initialized registry as `functionsChanged`
with `result: { functions, removed: [] }` after successful `initialize`
negotiation, including an empty negotiated registry. Subsequent register and
unregister requests publish
`functionsChanged` with `result: { functions, removed }`; the current registry
is `pluginFunctions` in the session's client state. A plugin-owned session offers
`capabilities.experimental.litheFunctions: { versions: [0] }`; a reply negotiates
the protocol only when it names a version the host offered. Sessions without
`lsp.startServer.pluginId` neither offer nor accept `litheFunctions`, retain no
registry, and publish no function-discovery events.

A session that negotiated `litheFunctions` may send the
[host-service requests](../../shared/plugins/contract/v1/README.md#host-services)
its `hostServices` grant. A session that did not negotiate it gets no host
services: its requests are answered `plugin.host.unavailable` (-32601) and its
notifications are dropped. Core checks method, grant, and params, then
publishes the runtime event `hostRequest` with `method` and `result: {
hostRequestID, service, params }`; refusals go back to the backend without an
event. `lsp.hostResponse` accepts `{ sessionId, hostRequestID, result? }` or
`{ sessionId, hostRequestID, error: { message } }`, returns `{}`, and sends
`result` (default `null`) or `-32603` with `data.code: "plugin.host.failed"`
to the backend. An unknown or already answered `hostRequestID` is
`invalid_request`. At most 16 host requests are unanswered per session; more
are refused with `plugin.host.failed`. The error may also be
`{ message, code?, details? }`: a host code reaches the backend with its own
JSON-RPC number, and `details`, an object of at most 4 KiB, as
`error.data.details`
([failure codes](../../shared/plugins/contract/v1/README.md#workspace-contexts-and-capability-discovery)).

The macOS public document/file/window adapters use method-level grants. Core
intersects grants with its method table for capability discovery; macOS first
intersects them with actual registered handlers. The `workspace` service grant
never authorizes file methods. Host request/result JSON is bounded to 1 MiB;
oversized results return `plugin.host.limitExceeded`. See the plugin contract's
public document, file and window method table for exact shapes and cancellation
semantics.

`lsp.hostNotify` accepts `{ sessionId, method, params }` for a ready
plugin-owned session and returns `{ delivered }`. Core sends the
[host notification](../../shared/plugins/contract/v1/README.md#host-notifications)
when the session negotiated `litheFunctions` and is granted its service, and
returns `delivered: false` without sending when it did not. Another method, an
ungranted service, malformed or oversized params, a session that is not
plugin-owned, or one that is not ready is `invalid_request` with the
`plugin.host.*` code in `details`.

`lsp.pluginServerRequest` accepts `{ sessionId, operationId?, pluginId,
serverID, method, params?, timeoutMilliseconds? }` and returns `{ operationId }`;
`params` defaults to `{}` and the deadline to 60000 milliseconds (at most
300000). The host resolves `{context, serverID}` of a backend's
`lithe/host/languageServer/request` to the session and calls this command; Core
checks that the session belongs to `pluginId` and `serverID` and enforces the
server's declared session policy: the `requestMethods` whitelist, the
`commands` of `workspace/executeCommand`, `serializedCommands` (a request for a
command already running joins it), and `gates` (a request waits, in order, until
every gate has seen its notification; at most 128 wait, then the request fails
as `plugin.host.busy`). The answer arrives as a `requestCompleted` event whose
`result.value` is the server's result. A failure carries its `plugin.host.*`
code as the event's `error.code` and its details as `error.details`; the host
returns both to the backend unchanged. The codes are
`plugin.host.languageServerUnavailable` (-32022: the session is not ready or
has stopped), `plugin.host.languageServerError` (-32023: the server answered
with an error, in `details.code` and `details.message`),
`plugin.host.methodNotDeclared` (-32024), `plugin.host.foreignContribution`
(-32026), `plugin.host.timeout`, `plugin.host.cancelled`, `plugin.host.busy`,
and `plugin.host.limitExceeded`. The
[plugin contract](../../shared/plugins/contract/v1/README.md#language-server-host-methods) owns their
meaning.

When initialization completes with one or more gates closed, Core queues a
host-only `pluginServerReadinessChanged` event with `result: { waiting: true }`
after `stateChanged: ready`. The protocol is connected and ordinary requests
remain available. The last gate opening emits `{ waiting: false }` once, even
when no request is waiting. The host clears the progress on failure, stop or
session replacement too. An ungated or already prepared session emits neither
event. This signal contains no upstream notification parameters.

`lsp.pluginServerNotify` accepts `{ sessionId, pluginId, serverID, method,
params? }` and returns `{ delivered }`. It sends `workspace/didChangeConfiguration`
and every declared `requestMethods` entry except `workspace/executeCommand`; a
notification is never held behind a gate. `delivered: false` means the server
was not initialized yet and receives the stored configuration with its
`initialized` notification instead. A notification the server sends and
`forwardNotifications` lists is queued as a `pluginServerNotification` event
with `result: { serverID, method, params? }` for the host to relay as
`lithe/host/languageServer/didReceiveNotification`.

`lsp.startServer` for a plugin-owned server whose manifest declares
`remote: "unsupported"` fails with `not_supported` when the workspace is
remote, before any process is started.

For a remote plugin language server, the host passes an empty `executablePath`
and either `remoteCommands` for login PATH discovery or
`remoteExecutablePath` for a POSIX executable already selected on the workspace
host. `remotePathPrepend` adds remote toolchain paths to the process environment.
These fields require the remote workspace binding and a policy that supports it.

A session that negotiated `litheFunctions` and holds the `functions`
grant may call another plugin's exported function through the
[plugin-to-plugin relay](../../shared/plugins/contract/v1/README.md#cross-plugin-calls).
Core runs the whole relay: it checks the declarations, keeps the call chain,
writes the forwarded request with the `caller` the callee receives, and answers
the caller. `lsp.configureFunctionRelay`
accepts the host's complete view and returns `{}`; every call replaces the
previous view, and a call in flight that the new view forbids ends with an
explicit `plugin.function.*` error.

The same view decides which plugins an extension point connects, and so which
[channels](../../shared/plugins/contract/v1/README.md#plugin-channels) their
backends may open. Core answers `lithe/host/channels/*` itself and carries the
text; the host sees none of it. A channel the new view forbids ends with
`plugin.channel.peerDisabled`, and a backend whose peers changed is told.

```json
{
  "plugins": [
    {
      "pluginID": "dev.example.formatter",
      "exports": [{ "id": "document.format", "version": 1, "context": "workspace" }],
      "calls": [],
      "pluginExtensions": { "points": [{ "id": "formatter.styles", "version": 1 }] }
    }
  ],
  "contexts": [{ "contextID": "w-1", "generation": 1, "authority": "local" }]
}
```

- `plugins` lists the enabled plugins that declare `pluginFunctions` or
  `pluginExtensions`. `exports` and `calls` are the normalized manifest's own
  lists and `pluginExtensions` its own section; what the manifest does not
  declare is omitted. The host copies them and does not interpret them. A plugin
  that is disabled, replaced, removed, or stopped for an unmet dependency is
  left out, which ends its calls and channels.
- `contexts` lists the live workspace contexts; `authority` is `local` or
  `remote`, and a call in a remote workspace is refused.
- A malformed snapshot (an unknown field, a bad plugin or function ID, a
  duplicate plugin, more than 4096 plugins) is `invalid_request`.
- Core publishes the runtime event `functionProviderStartRequired` with
  `result: { pluginID }` on the calling plugin's session when a call waits for
  a callee whose backend is not running. The host starts that backend as plain
  I/O; Core ends the call with `plugin.function.providerUnavailable` if the
  callee does not register the function within 30 seconds.
- Core publishes the runtime event `pluginChannelsChanged` with
  `result: { open }` on a plugin session when a channel to another plugin opened
  or ended there. `open` is how many it has open now. A host that stops idle
  backends keeps a session whose last event says more than 0.

`lsp.request` accepts a semantic `operation` plus
the operation-specific URI, position, range, diagnostics, item, action, hint, or
command fields, and returns `{ operationId }`. Supported operations include
completion and resolve, hover, signature help (`signatureHelp`), definition/declaration/type-definition, references,
implementation, rename, formatting, range formatting, document symbols, code actions and resolve, execute command,
inlay hints and resolve (`inlayHints`, `resolveInlayHint`), document highlights
(`documentHighlight`, result `{ ranges: [{ start, end, kind? }], truncated }`),
full-document semantic tokens, folding ranges, document links
(`documentLinks`, result `{ links: [{ range, target, tooltip }] }`; `target` is null
until a server supplies it, and entries without a range are dropped), workspace
symbols (`workspaceSymbols`, see below), code lens, and provider virtual documents.
Document highlight ranges preserve the optional LSP kind (`1` Text, `2` Read,
`3` Write); an absent or invalid kind is omitted. Positions use zero-based
`line` / `utf16Column`. Nonempty, valid ranges are retained in server order,
with at most 4096 returned; `truncated` is true when another valid range was
omitted. A null result returns `{ ranges: [], truncated: false }`.
When a completion provider supports resolve, candidates with non-null data and
no eager additional edits carry optional `resolvePayload`, the original LSP item.
On acceptance pass it unchanged as `completionItem` to `resolveCompletion` with the
same session and URI. Apply the returned `item`'s primary and additional text
edits together, only at the original document revision and caret. Do not send
normalized UTF-16 positions as wire positions. A changed document cancels resolve.

Static and dynamic code action registrations contribute `codeActions` and, for
explicitly listed kinds or their descendants, `codeAction.quickfix`,
`codeAction.refactor`, `codeAction.source` and `codeAction.source.organizeImports`.
No kind list means only the general chooser. Command actions must name a
registered server command. Empty actions are omitted unless they carry data
and can still be resolved. See `rust/fixtures/lsp/editor-intentions-v1.json`.

For code actions, `diagnostics` contains the original `LspClientDiagnostic`
objects returned by Core: nullable integer `severity`, `tags`, and
`relatedInformation` remain intact, and every range uses zero-based `line` /
`utf16Column` positions. Optional `codeActionContext` accepts `{ only?: string[], triggerKind?: 1 | 2 }`
(`1` invoked, `2` automatic). Disabled actions are omitted, titles are normalized
to single-line bounded text (512 bytes), each action carries a deterministic
`group` (`"quickfix"`, `"refactor"`, `"source"`, or `"other"`), and Core sorts
actions stably with `isPreferred` first and then `quickfix`, `refactor`, `source`,
`other` (up to 256 actions). `resolveCodeAction` strips Core-only `group` before
sending `codeAction/resolve`. A code action with an unsupported or stale workspace
edit is omitted. Normalized edits preserve the optional `documentVersions` map
described below. A platform's display severity or marker projection is
not a diagnostic request model. Non-LSP markers may request actions with a range
and an empty diagnostic context. The round-trip fixtures are
`rust/fixtures/lsp/diagnostic-code-actions-v1.json` and
`rust/fixtures/lsp/editor-actions-hints-v1.json`.

Deadline cancellations are written by a separate session-owned worker. The
deadline monitor never writes to stdin. A background write that exceeds
`requestTimeoutMilliseconds` fails the session with `transportFailed` at stage
`outboundMaintenance` and terminates the server to release the stalled pipe.

The `semanticTokens` operation uses the open document URI and normal version,
timeout, and cancellation rules. Its result is
`{ tokenTypes, tokenModifiers, tokens: [{ line, startChar, length, tokenType, tokenModifiers }] }`.
Token positions use zero-based LSP lines and UTF-16 columns; `tokenType` indexes
the returned legend and `tokenModifiers` is a UInt32 bitset. Core decodes the
server's relative positions with the legend captured when the request was sent.
Range-only providers are not advertised as supporting this operation. No delta
result ID crosses the boundary. See `rust/fixtures/lsp/semantic-tokens-v1.json`.
The `semanticTokensRefresh` event invalidates the host's semantic color cache
when the server requests `workspace/semanticTokens/refresh`; the request receives
a JSON-RPC null acknowledgment. Windows maps `lsp_get_semantic_tokens` to this
existing operation and forwards refresh events as `lsp://semantic-tokens-refresh`
with `{ sessionId, workspacePath }`; only the owning frontend session invalidates
its Monaco provider. The shared payload and legend remain unchanged.
The `virtualDocument` operation accepts `{ sessionId, operation,
virtualUri }` without a document `uri`. Its terminal `requestCompleted` event
returns `{ text }`, where `text` is the provider-resolved UTF-8 source for the
opaque virtual URI.

`lsp.pollEvents` drains events ordered by per-session `sequence`. `lsp.waitEvents`
accepts `{ sessionId, timeoutMilliseconds }` and waits on a session event
channel until events are queued or the timeout elapses, then drains the same
typed events. Hosts should use `waitEvents` so idle sessions do not poll.
Event types
include `stateChanged`, `featuresChanged`, `diagnostics`,
`requestCompleted`, `requestProgress`, `functionsChanged`, `hostRequest`,
`workspaceApplyEdit`, `workspaceApplyEditCancelled`, `inlayHintsRefresh`, `semanticTokensRefresh`,
`serverInfoChanged`, and `log`. Every request completes at
most once with either `result` or a structured runtime error containing
provider/session, stage, optional method/document/request, stable code, and
optional process-exit detail. Late responses after cancellation or deadline
are ignored. Diagnostics are accepted only for documents open in the current
session, and versioned diagnostics must match the current document version.

The client reducer, raw JSON-RPC message, frame, and parser functions are
internal Rust implementation seams; they are not public application commands.
Completion, hover, navigation, edit, hint, folding, and code-lens responses are
normalized by Rust before they cross the application boundary. Hover results are
`{ hover: { contents, isMarkdown, range } | null }`. LSP `MarkedString` strings
remain Markdown; `{ language, value }` entries become fenced code blocks retaining
the language identifier, with a fence longer than any backtick run in the code.
`MarkupContent` follows its explicit `kind`, so `plaintext` is not interpreted as
Markdown. `MarkedString[]` entries retain their order and are joined with blank
lines as Markdown. The host uses a block's language identifier to select an
available syntax grammar, independently of the hovered document's language.
See [hover content fixtures](../fixtures/lsp/hover-contents-v1.json).
Unknown server requests receive JSON-RPC `Method not found` instead of being
silently ignored.

The `history.*` commands accept an adapter-selected `storageRoot`; history
metadata never stores an absolute workspace or storage path. `history.record`
accepts `workspaceRoot`, a relative `path`, a `reason`, and optional UTF-8
`content`; when content is omitted the core reads the workspace file. Records
are versioned, de-duplicated against the latest snapshot, capped at 100 entries
per file, and pruned after 30 days. `history.record` and `history.entries` apply
the same `hiddenDirectoryNames` / `hiddenFilePatterns` matcher as the workspace
tree, so a hidden path (including folder patterns such as `**/generated/` or
`.lithe/*`) is neither recorded nor listed. Invalid metadata and missing snapshot files
are ignored. `history.entries` returns Unix-second timestamps and relative
`contentPath` values. `history.content` rejects traversal,
`history.relocate` updates metadata and storage paths for the exact `sourcePath`
and its `/`-delimited descendants, preserving each suffix under `destinationPath`.
It enumerates retained history metadata independently of workspace indexing and
current visibility rules; similarly prefixed siblings are unchanged. Equal paths
are a no-op; overlapping ancestor/descendant paths are rejected. `history.rename` and
`history.delete` validate both the relative file path and entry ID before
changing stored metadata.
File and subtree relocation cases are defined in `rust/fixtures/history/relocation-v1.json`.

A `hiddenFilePatterns` entry starting with `!` turns a rule off instead of
adding one: `!**/name/` or `!name` removes that hidden folder (built-in or not),
and `!pattern` removes an equal file pattern. `!` entries never match a path.

`history.record` also accepts optional `ignoreRules: { pathPatterns, pathRegexes }`
and an optional `storageLimitBytes` (default
100 MiB, clamped to 10 MiB–100 GiB); baselines stop at half of that cap.
Patterns use the hidden-path glob syntax; regexes use Rust `regex` syntax,
case-insensitive, matched unanchored against the `/`-separated relative path.
A matching file is not recorded, existing entries stay listed, and an invalid
or empty regex never matches. The default hidden folders, Core's own and the
ones enabled plugins declare (such as a build system's `target`), also apply as `**/name/`
patterns, for baselines and edits alike; a `!**/name/` or `!name` pattern turns
one off, and saving drops baselines the current rules reject. `history.ignorePreview` accepts the
same `ignoreRules`, optional `hiddenFilePatterns`, an optional relative
`path` and an optional `workspaceRoot`, and returns `regexErrors` (`{ index, message }` per rejected regex), the
built-in patterns as `builtInIgnorePatterns`, and `matched`: `null` or an object tagged by
`kind` — `hidden`, `pattern` (the matching `pattern`, built-in or the user's) or
`regex` (`index` into its list), plus `gitIgnored`: whether `git check-ignore` ignores
`path` under `workspaceRoot`, or `null` without a path, workspace or repository.
It is informational; local history does not follow Git ignore rules. `history.usage` and `history.clear` accept
`storageRoot`, and `history.usage` also the optional `storageLimitBytes` it
reports back as `limitBytes`; usage rescans the disk and returns `{ usedBytes, limitBytes }` in
allocated bytes, and clear removes every snapshot directory while keeping the
storage root, returning `{ "cleared": true }`.

`history.snapshotBatch` snapshots files before an operation that may overwrite or remove
them. It accepts `workspaceRoot`, `storageRoot`, a `reason` (`beforeDelete`,
`beforeVcsUpdate`, `beforeVcsCheckout`, `beforeVcsReset` or `beforeVcsRollback`), relative
`paths` (files, or directories that contribute their visible regular files without following
links), an optional `vcs: { repositoryRoot, target?, mergeBase?, workingChanges? }`, and the
`history.record` visibility, `ignoreRules` and `storageLimitBytes` fields. `vcs` adds the
files `git diff --no-renames --raw` reports: with `target`, between `HEAD...target`
when `mergeBase` is true (an update brings in only the upstream's changes) or between `HEAD`
and `target` otherwise (checkout, reset); with `workingChanges`, those with uncommitted
changes against `HEAD`. A `target` that is empty or starts with `-` is `invalid_request`.
An entry that only changes a submodule's commit (a gitlink on both sides, or on one side and
nothing on the other) is left out, because these operations do not change the files of the
submodule's working tree; a file that becomes a submodule, or the reverse, is kept.
Because Git removes what stands in the way of the paths it writes, a directory at a reported
path contributes its visible regular files, and a regular file at a parent directory of a
reported path is snapshotted too. Links are not followed: a reported path that is a link, or
is reached through a link at one of its parent directories, contributes nothing, because Git
replaces the link and leaves the files it points to alone. Paths outside the workspace and files that do not exist are
skipped. Above 1,000 files the batch keeps the first 1,000 in path order, whatever order the
request and Git name them in. Expired snapshots are pruned first; then each file is read from
disk and recorded like `history.record`, including de-duplication, so a file whose text
matches its latest snapshot is not stored again; one unreadable file does not fail the batch.
The storage cap runs once afterwards. The answer is `{ operationId, entries, truncated }`:
`entries` lists only the snapshots still stored after the cap, and `truncated` is true when
the 1,000-file limit left files out or the cap evicted a snapshot of the batch. Every entry it
records carries the same `operationId`, which `history.entries` and `history.record` answers
also include when set.

`history.record` and `history.snapshotBatch` accept an optional `actor: { kind, id? }`, who
caused the snapshot as the host knows it: `user` (the user's own action, such as Save, a Git
operation or a delete), `autoSave` (the editor's auto-save), `plugin` (a plugin; `id` is its
identifier, 1 to 256 characters without control characters), `externalProgram` (a program
outside Lithe changed the file on disk) or `lithe` (Lithe itself, such as the project
baseline). `id` is given exactly when `kind` is `plugin`; any other actor is
`invalid_request`. Core keeps the actor with each snapshot, a batch's on every file of it, and
`history.entries`, `history.record`, `history.snapshotBatch` and `history.directoryEvents`
entries return it unchanged. Snapshots recorded without one, including those of earlier
releases, have no `actor`.

`history.directoryEvents` accepts `workspaceRoot`, `storageRoot`, an optional relative
`directory` (absent means the whole workspace), `deletedOnly` and the visibility fields. It
returns `{ events, deletedPaths, truncated }`: `events`, newest first, are
`{ id, timestamp, reason, batch, entries }`, where a batch's snapshots form one event whose
`id` is its `operationId` and every other snapshot is its own event whose `id` is the
snapshot ID; each entry is a `history.entries` entry plus `exists`, whether the file is
still in the workspace, and entries are in path order. `projectBaseline` snapshots of files
that still exist are left out. `deletedOnly` keeps only entries whose file no longer exists.
`deletedPaths` lists, sorted, the files under the directory that have snapshots but no longer
exist. At most 500 events are returned; `truncated` reports that older ones were left out.
Restoring a deleted file is the host's write: it creates the parent folders and writes the
snapshot text.

`diff.compareTexts` accepts `{ oldText, newText }` (each at most 16 MiB of
UTF-8; larger input is `invalid_request`) and never reads files: hosts pass the
snapshot, buffer, or proposal they already hold. `\r\n`, `\r`, and `\n` all end
a line and are not part of its content, one final terminator does not add an
empty line, and empty text has no lines, so texts that differ only in line
endings compare as identical. Lines are matched with the patience algorithm;
each block of removed and added lines is then aligned by character-bigram
similarity (the same pairing `git.diff` uses), so an unrelated delete and
insert stay separate rows. The response is `{ rows, lines, oldLineCount,
newLineCount, additions, deletions }`. `rows` are side-by-side
`{ oldLine, newLine, left, right?, kind }` with one-based line numbers and
`kind` of `context`, `changed`, `addition`, or `removal`; `context` rows omit
`right` because both sides equal `left`. `changed` rows carry `leftChanges` and
`rightChanges` under the same rules as `git.diff`. `lines` are unified
`{ kind, content, oldLine, newLine }` with `kind` of `context`, `removed`, or
`added`, each changed block listing its removals before its additions. See
`rust/fixtures/diff/compare-texts-v1.json`.

`diff.compareSelection` accepts `{ oldText, newText, startLine, endLine }`
(each text at most 16 MiB of UTF-8; `startLine` and `endLine` are 1-based
inclusive line numbers in `newText` with `endLine >= startLine`; oversized
texts, invalid ranges, and unknown fields are `invalid_request`) and never
reads files. Unlike `diff.compareTexts`, both texts are split strictly at `\n`:
a `\r` immediately before `\n` is stripped as part of a CRLF terminator, while
lone `\r` bytes stay inside line content so line counts and byte offsets match
rope-based editors. One trailing `\n` ends the last line without adding an
empty line, and empty text has no lines. The full patience comparison,
similarity pairing, and UTF-16 `leftChanges`/`rightChanges` highlights are
projected onto the requested range: `context` lines stay when `newLine` is in
`[startLine, endLine]`; pure `added` blocks are filtered line by line;
replacement blocks (both `removed` and `added`) are kept atomically when any
`added` line falls in `[startLine, endLine]`, expanding the effective range to
cover the whole block; pure `removed` blocks stay when their neighboring
context anchors lie within the selected range (including file-start when
`startLine == 1` and file-end when `endLine == newLineCount`). The response is
`{ rows, lines, oldLineCount, newLineCount, additions, deletions, restore }`.
`rows` keeps every row whose `oldLine` or `newLine` was kept, preserving
original 1-based line numbers and inline highlights. `restore` is
`{ valid, changed, startLine, endLine, edit? }`: out-of-bounds selections
(including empty `newText`) return empty `rows`/`lines`, zero counts, and
`valid: false` with zeroed range and no `edit`. When valid and there are no
kept additions or deletions, `changed` is `false` and `edit` is omitted (so
mixed line endings are never rewritten solely to normalize terminators). When
valid and restoring lines back to `oldText`, the replacement line ending is
chosen locally from the effective range (strict CRLF majority uses `\r\n`,
otherwise LF if present; when no line in the range has a terminator, it falls
back to the preceding line, defaulting to `\n`). When restoring deletes only
added lines, `edit` removes the line terminators (or the preceding terminator
when deleting the final unterminated line, or the whole line when it is the
only line). `edit` (`{ startByte, endByte, text }`, UTF-8 byte offsets in
`newText`) is present only when `changed` is `true`. See
`rust/fixtures/diff/compare-selection-v1.json`.

`diff.mergeLayout` accepts `{ ours, theirs, base?, result, ignoreWhitespace? }`
(each at most 16 MiB; larger input is `invalid_request`): the complete current
and incoming texts, the common ancestor when there is one, and the result that
holds the conflict markers, usually the editor buffer. Lines are split at `\n`
with a preceding `\r` dropped, and the text after the last `\n` is a line even
when empty, so line numbers match editor lines; all line ranges are zero-based
and half-open. The response is `{ blocks, resultLineCount, ours, theirs }`.
Each block is `{ whole, ours, base?, theirs, oursLabel, theirsLabel,
resolution? }`; the ranges are `{ lines, bytes }` of the result (`whole` spans
the opening through the closing marker line, the sections exclude markers and
include their line terminators). Markers are seven characters at a line start
(`<<<<<<<`, an optional diff3 `|||||||`, `=======`, `>>>>>>>`), each optionally
followed by a space and a label; an opening marker without a complete block is
ignored. `resolution` is `{ text, kind }`, the replacement for `whole.bytes`,
present when the block does not really collide: `identical` (both sections
equal), `whitespace` (equal without whitespace, only with `ignoreWhitespace`),
`oneSided` (one section equals the ancestor), or `words` (the sides changed
different words of the ancestor; edits that touch count as colliding). The
ancestor of a block is its diff3 section, else the `base` lines both sides'
sections map to when they map to the same lines.
`ours` and `theirs` are `{ lineCount, fragments, changes, words }`. Fragments
`{ side, result, block? }` pair a range of the side with the range of the result
it corresponds to, ascending, for scroll synchronisation and connectors; a
fragment with `block` shows that block (`result` covers its `whole`), one
without is a difference the result already resolved. `changes` are
`{ lines, kind }` runs of the side that differ from `base`: `added`,
`modified`, or `removed` (an empty range marking where). `words` are
`{ line, columns }` changed UTF-16 columns, against `base`, or without `base`
between the two sides inside each block. `ignoreWhitespace` compares lines and
sections with all whitespace removed.

`runConfig.projectToolchain` reads `{root,path,localDocument?,configurationId?}` and returns
`{toolchain:{runtimeExecutablePaths},toolPreferences?,definedTools?}`, even without
generated Run configurations. `path` is the current Provider's normalized,
workspace-relative project root (`.` for the workspace). `runtimeExecutablePaths`
maps each runtime ID in the existing `.lithe/toolchains/local.json` to its saved,
non-empty `executable`; platforms resolve the selected paths through their
existing toolchain adapters. `toolPreferences` echoes the local document-level
`toolchain.preferences`. When `configurationId` is supplied, Core reuses the
existing team/local configuration merge without projecting the global defaults
as explicit configuration choices. The configuration must be enabled and, when
it carries an `extensions.build` reference, belong to the provider instance
rooted at `path`; a `build.provider` configuration then reports its active
`extensions.build-run.tools` choices as `definedTools`. Missing, disabled,
mismatched-root or malformed choices fail instead of falling back, and malformed
stored paths or documents fail without changing source bytes. The command does
not discover, probe or run any tool, inspect project descriptors, or write files.

`runConfig.inspect` also returns the local document-level `toolchain`, including
when no generated configuration exists (`status: "missing"`).
Project environment saves use the existing local `runConfig.updateOptions`
toolchain payload with an empty `configurationId`; service overrides are untouched.

The `runConfig.*` commands implement the versioned project protocol described
by the JSON Schemas in this directory. Core discovers no runnable entries
itself: every generated configuration is a run that a build provider plugin
declares (`buildSystems[].run`), and each provider names the inputs that make its
model stale through `sync.watch`. `runConfig.inspect` accepts `root` and
optional `localDocument` and `providerRuns`, and never writes files.
`runConfig.generate` accepts `root` and optional `providerRuns`, and returns
`{ generated, entryCount }`.

`providerRuns` is a complete list of `{projectPath,name,reference}`. The host
matches current model targets against enabled public run declarations;
`reference` has exactly the `extensions.build` selector shape below, with empty
model `userArguments`. Core validates at most 10,000 unique selectors,
provider-root/project containment and bounded labels, then creates
`build.provider` entries without interpreting target IDs, tool names,
frameworks, commands or debug adapters. Generating without `providerRuns` is
the same as `[]`: the generated layer is empty.
IDs hash plugin/build/root/run/project/target identity, so changed labels or execution
kind retain user overrides. Current declarations still validate the execution kind
before preparation. `generator.providerRunFingerprint` hashes the complete sorted
snapshot; when `runConfig.inspect` receives `providerRuns` and the generated layer
was made from a different snapshot, it reports `staleProviderModel`. Withdrawn
entries cannot be restored from an earlier generation; unmatched overrides stay in
their user-owned layer and are diagnosed.
See `fixtures/run-configuration/build-provider-stable-identities.json`.

Generation keeps the generated document in memory as the workspace's generated
layer for `inspect` and `resolve`; nothing is written into the workspace or a
cache, and the `.lithe/run/generated.json` that older versions wrote is not read.
`inspect` returns `requiresGeneration: true` while this process has no generated
layer. Hosts generate when this flag is true or the status is `missing`; a saved
provider task can make `status` be `ready` before generation, and must not
suppress generation of the remaining entries.

`runConfig.decideTitleAction { action, trigger, currentFileChosen, settled, configuration? }`
decides what a press on the title bar's Run or Debug button does. `action` is
`run` or `debug`; `trigger` is `press`, or `settled` when the host asks again for
a press it kept. `settled` says the configurations are read (detection answered,
no model is loading and the configurations were resolved since). `configuration`
describes the configuration the title bar shows, absent when the project has
none: `{ kind: "unsupported" }` (it does not start through a build provider),
`{ kind: "process" }` (a built-in process run, which the host starts itself),
`{ kind: "application", debuggable }` (an installed launcher without a build model),
`{ kind: "unavailable" }` (resolution gave it an `availability`),
`{ kind: "instanceMissing" }`, `{ kind: "modelNotLoaded", failed }` or
`{ kind: "modelLoaded", debuggable }` (its run declares a debug adapter). It
returns `{ kind }`: `currentFile`, `wait` (keep the press until the
configurations are read), `loadModel` (load the instance's model and keep the
press), `unsupported`, `unavailable`, `targetMissing`, `modelFailed`, `run`,
`debug` or `notDebuggable`. A process run answers `run` for Run and
`notDebuggable` for Debug. A model whose last load failed is loaded again only on a press,
so a settled answer that failed again ends with `modelFailed` instead of looping.
Hosts own the loads, the kept press and the notices.
Cases: `rust/fixtures/run-configuration/title-action-v1.json`.

`runConfig.selectContextConfiguration` accepts a provider-supplied `sourcePath`
and opaque `symbol`, a `preferredId`, platform path-comparison policy, and an
ordered list of effective candidate IDs, identities, disabled state, and
generated state. It returns `{configurationId}` (null when none match).
Disabled or differently identified entries never match; an existing preferred
match wins, followed by an edited configuration, with input order breaking ties.
Windows compares paths case-insensitively and treats both separators alike;
case-sensitive hosts compare the supplied path exactly. Discovery remains with
the provider, and clients must reject results made stale by workspace changes.

Saved configurations live in two layers, each made of one Lithe document and
one TOML document per plugin:

| Layer | Lithe document | Plugin documents |
| --- | --- | --- |
| project, shared with the team | `.lithe/run/configurations.yaml` | `.lithe/run/plugin/<plugin ID>.toml` |
| local, this machine only | `.lithe/run/local.yaml` | `.lithe/run/plugin/<plugin ID>.local.toml` |

Core reads a layer's files as one `{version, configurations, ...}` document
(version 2, `run-configuration-v2.schema.json`). A configuration belongs to the
plugin whose build run it references or whose generated entry it overrides;
every other one, the built-in process runs included, stays in the Lithe
document, so it keeps working whatever plugins are installed. A plugin document
starts with `schemaVersion = 1` and a `[plugin]` table recording the plugin's
`id`, `name`, `author` and `repository` (the owner and repository of its
`https://github.com/<owner>/<name>` source, so two plugins with the same ID
are told apart), the `version` it was last saved with, the `versionRequirement`
that can run it (a new document gets `>=` the saving version; one the user
wrote is kept), `pluginAPIVersion` and the plugin's `requires` as
`capabilities`, followed by one `[[configurations]]` table per entry. TOML has
no null, so a tool choice cleared to automatic is spelled `"automatic"`. Other
header keys are kept. The JSON documents of earlier releases
(`configurations.json`, `local.json`) are read while their YAML replacement
does not exist, and the first edit of that layer writes the YAML document and
deletes the JSON one; when both exist the YAML document wins and the diagnostic
`legacyDocumentIgnored` names the JSON one. A plugin document that cannot be
read (`invalidPluginDocument`), whose file name and `[plugin].id` differ
(`pluginDocumentMismatch`), that saves an ID another file already holds
(`duplicateConfiguration`) or beyond the first 256 (`tooManyPluginDocuments`)
is reported with its `path` and left out, so one bad file never hides the
built-in configurations; an edit that would rewrite it is refused until it is
fixed or removed.

Core never writes these files. Every edit command returns `changes`, a list of
`{path, baseSha256, content}`: `path` is workspace-relative with `/`,
`baseSha256` the lowercase hex SHA-256 of the bytes the change was computed
from (`null` when the file did not exist) and `content` the new text (`null`
deletes the file). Hosts apply a change only while the file still has those
bytes, apply all changes of one reply as one transaction, and resolve again
afterwards; a mismatch means another edit came first and is reported instead
of overwritten. `localDocument`, where a request accepts it, replaces the local
layer for a read; an edit that would write the local layer is refused while it
is supplied, because only files can be changed.

`runConfig.resolve` accepts `root`, optional `localDocument` / `teamDocument`
and optional `plugins`. A supplied document replaces that layer
for this read-only resolution; omitted layers come from the files above. Hosts
can preflight a complete two-layer transaction against the current generated
layer without publishing either file. It merges
configurations by stable ID using this precedence:
`local > project > generated layer`. Scalars and arrays are
replaced by the higher layer, while toolchain maps merge by key. It returns
effective configurations, their source, the default (the team default from
`.lithe/project.json`, else the first generated service, else the first
generated entry other than Current File), structured diagnostics for orphaned
overrides, missing working directories, disabled entries, invalid entries, the
file problems above and an unavailable
default, the effective global `toolchain`, and the machine-local
`localToolchains` document. Core does not match toolchain versions or vendors.

`plugins` lists the installed, enabled plugins as
`{id, displayName?, version, repository?, pluginAPIVersion?, requires?}`
(their `plugin.json` fields). Each configuration that needs a plugin carries
`plugin`, the dependency its document records (or only the `id` of the plugin a
build run references). A saved configuration that cannot run carries
`availability: {status: "unavailable", code, message}` instead of being
dropped: `pluginMissing`, `pluginRepositoryMismatch` (the installed plugin
comes from another repository), `pluginVersionUnsupported`,
`invalidConfiguration` (it fails validation, also reported as a diagnostic),
`unsupportedPlatform` (a built-in kind this platform cannot run, such as a
batch script outside Windows) or `missingWorkingDirectory` (its working
directory is gone; a generated entry whose directory is gone is left out
instead, with the same diagnostic).
Omitting `plugins` skips the plugin checks. Hosts show unavailable entries with
their message and do not start them; `runConfig.createLaunchPlan` and
`runConfig.providerLaunchInputs` refuse them. An `unsupportedPlatform` entry
stays editable, so a project shared with Windows keeps its batch scripts
listed and editable elsewhere.

Each configuration carries a `category` of `project` or `infrastructure`.
`infrastructure` marks the external services the project runs against, such as
a database or a message broker, rather than the project itself. Generated
provider entries are `project`; a saved configuration may declare
`infrastructure`. The field is omitted for `project`, which is the default.
Hosts present infrastructure apart from the project's own services and must not
include it in "run all services" or in the default service selection.

Display names that repeat are qualified by Core, because hosts show the name
alone: when the working directories of the repeated entries all differ and none
is the workspace root, each name gains its directory, so two modules declaring
`serve` become `serve (services/api)` and `serve (services/worker)`. Otherwise
the names stay as they are, and a name that occurs once is never decorated. Ids
are unaffected.

The document-level `toolchain` object in the local layer holds generic
`preferences`; other fields there belong to whichever host or plugin wrote them,
and Core preserves them unchanged.

Provider applications can be explicitly saved with `runConfig.createUserConfiguration`
using `{root,scope:"local",name,type:"buildProvider",build:{pluginID,buildSystemID,
root,run,projectID,targetID,userArguments?,execution?},entrypoint?}`. An entrypoint run
(`buildProviders` 1) has an empty `targetID` and names `entrypoint`, the opaque
`launchOptions.entrypoint` a provider found with `build.decodeRunEntrypoints`; Core saves it as
`extensions.build-run.entrypoint`, and the entrypoint is part of the selector identity, so each
entrypoint is its own configuration. Core upserts the existing local
reference by selector identity and retains its existing ID (new references use `user:` IDs), unrelated configurations
and project toolchain defaults. `extensions.build` in Run v2 holds the typed
reference; optional execution is application/service/task and must match the current
declaration before preparing (omitted older references mean application). The saved
configuration retains that execution kind when reopened. Process commands, toolchain
bindings and cached debug adapters are refused for `build.provider`. Generic args,
environment and cwd overrides are user choices forwarded through typed launch options;
explicit args replace older reference userArguments, including an empty array.
An implicit selector-root cwd remains omitted from launch options. Current model membership is revalidated by the
native build workflow before every preparation. No generated document is needed:
`runConfig.inspect` recognizes explicit saved team/local references and `runConfig.resolve`
merges them against an empty generated layer. A workspace without generated data
or a saved runnable entry is still `missing` for `runConfig.inspect`, while
`runConfig.resolve` returns an empty list, so the first built-in process run can be
created before any build model loads. Without generated data, overrides of generated
runs are not reported as `orphanedOverride`.
Complete saved `build.provider` entries (name, provider, selector and matching execution)
can retain any existing Run ID, including IDs imported from older formats; a prefix
does not grant launch authority. Sparse unknown-ID patches remain orphaned. Such an
entry also makes a team-only workspace runnable before generation, while still returning
`requiresGeneration: true`. Current declaration/target validation remains mandatory.
When generation contains that selector, resolution suppresses its duplicate automatic
entry, retains all explicitly saved configurations, and resolves defaults through the
same effective selector. Local selector patches update the effective claim, so an
older team target does not accidentally hide a different auto entry. The
generated layer and its fingerprint remain unchanged by user-layer resolution.
See `fixtures/run-configuration/build-provider-stable-identities.json`.

The reply is `{id, changes}`. The reference is stored in the local layer's
document of the plugin it names, `.lithe/run/plugin/<plugin ID>.local.toml`;
the optional `plugins` list supplies the identity that document records. The
platform re-reads the result after applying the changes.
`rust/fixtures/run-configuration/build-provider.json` is the canonical
persistence example.

`extensions.build-run` stores portable user choices separately from the selector:
`{runtimeArguments?: string[], entrypoint?: string, options?: object, tools?: object}`. Runtime arguments
retain exact argv boundaries (at most 1,024 elements, each at most 65,536 UTF-8 bytes).
The opaque entrypoint is at most 4,096 bytes; an empty string explicitly clears an
inherited entrypoint. `options` holds at most 64 declared Build option values, within
64 KiB of UTF-8 JSON; keys are bounded portable identifiers. Core does not interpret
the values. The native Build service validates every value against the current
selected declaration/model before preparation, including explicit `false` and `[]`.
`tools` maps at most 64 definition IDs to `{home:absolutePath}` or
`{executable:absolutePath}`, or null. Its total UTF-8 JSON is bounded to 64 KiB;
paths are at most 4,096 bytes, with the toolchain lexical path checks. Entries merge
by tool ID across team/local layers. Null clears an inherited Run choice and resumes
directory policy; omission or an empty map preserves existing tool entries. The
native host resolves each active choice against an enabled, referenced definition,
current filesystem facts and version probes. It never changes a directory pin.
Commands, cached executable evidence and debug adapters are not fields in this namespace.

`runConfig.updateOptions` and `runConfig.saveEditorChanges` accept optional
`providerRunOptions` in this shape for a `build.provider` configuration. Omission
preserves that namespace for older callers; explicit null is rejected. A supplied
snapshot replaces each of its fields in the selected layer, normalizing omitted fields
to `runtimeArguments:[]`, `entrypoint:""`, `options:{}` so reset can clear inherited
choices. `tools` instead uses the per-entry inheritance and null-clearing rules above.
Other extension namespaces and the selector remain intact. Re-saving the
same selector preserves its working-directory override and portable choices.
The production macOS store, Windows editor and preference copies carry the typed snapshot unchanged.
See `fixtures/run-configuration/build-provider-options.json`; no new Provider RPC or
SDK protocol change is needed, because preparation reuses the accepted launch options. Editor argument text uses quoting/escaping without expansion or execution; empty quoted tokens remain empty argv items. `fixtures/run-configuration/argument-text.json` is shared by Core and both editors.

`runConfig.providerLaunchInputs` takes `{root,configurationId,providerRoot,localDocument?}`
and requires a complete `build.provider` selector. Unmigrated tool-specific records are rejected; only an isolated host import may translate their retired format. It resolves the same document layers for one preparation. It returns bounded typed
`launchOptions`, explicit build-option overrides and project identity without planning
a tool command. For `build.provider`, `extensions.build-run.runtimeArguments` and its
non-empty entrypoint populate launch options, and its `options` populate optionOverrides.
Active fixed choices are returned separately in `tools`, and in `definedTools` by
`runConfig.projectToolchain` for the matching configuration/provider root. They are
host-only resolution inputs and are never forwarded as Provider launch options.
Saved selectors additionally return the exact typed `reference`; the native Build service revalidates its plugin, instance, run, project,
target and execution against the current enabled model. Parameters must be read again
before process launch, and an invalidated configuration or operation rejects late replies.


`runConfig.updateOptions` and `runConfig.createUserConfiguration` are pure
document transformations. They validate scope, paths, supported types, stable
IDs, provider run options, and argument parsing, then return the `changes` of
the files the edit touches. The platform adapter applies them as described
above; these commands never write files. An empty
`workingDirectory` removes the layer's `cwd` override. A non-empty value must
name an existing directory inside `root`, given relative to it or as an
absolute path, and is stored project-relative. Values are literal paths; editor
variables such as `${workspaceFolder}` are rejected rather than stored, because
resolution disables and omits a configuration whose `cwd` does not exist.
`runConfig.updateOptions` and `runConfig.inspect` accept the same optional
`localDocument` override, and both edit commands accept the `plugins` list of
`runConfig.resolve` so a written plugin document records the installed
plugin. When `updateOptions` carries a `toolchain` object
(`{ runtimeExecutablePaths?, preferences? }`), it replaces only the
document-level `toolchain.preferences` in the local layer instead of patching a
configuration, preserving every other document-level toolchain field; project
scope rejects this payload because toolchain choices are machine-local.

`execution.resolveSearchPath` accepts already-split `existing` directories and
`candidates` carrying `priority`, opaque `id`, and `path`; lower priority sorts
first, then ID and path. The result appends candidates after existing directories,
omits empty entries, and deduplicates exactly or with ASCII case folding when
`caseInsensitive` is true. The host owns path splitting, joining, discovery, and
filesystem trust. See `rust/fixtures/execution/search-path-v1.json`.

In the editor request only, `providerRunOptions.runtimeArgumentText` is an
alternative to `providerRunOptions.runtimeArguments`. Supply at most one of
them. The text uses the same quoting and spacing rules as program arguments.
Saved documents and provider launches still carry an exact argument vector.

`runConfig.argumentText` accepts `{ "argumentLists": [["--name", "Alice Smith"], []] }`
and returns one editor string per input vector in the same order. Quoting and escaping
are reversible by the existing run-configuration option parser; there is no shell
expansion or execution. Empty arguments remain explicit. The shared cases are in
`rust/fixtures/run-configuration/argument-text.json`.

`runConfig.saveEditorChanges` accepts the normal option-edit payload plus the
required `toolchain` object. That object may contain `preferences` and
`runtimeExecutablePaths`, keyed by stable generic toolchain ID. It
applies the global toolchain and configuration override edits together,
returning the `changes` of the local layer, of the project layer in project
scope, and of `.lithe/toolchains/local.json` when `runtimeExecutablePaths` is
not empty. That
document keeps unrelated toolchain IDs and drops an entry whose supplied
executable path is empty. Local scope combines the run-option edits in the
local layer. Project scope changes the team options and the local defaults
separately; the platform adapter applies every returned change as one
transaction with rollback.
Platform clients report the editor save as successful only after the written
documents resolve again. Failures identify whether preparation, document
writing, or post-save reload failed; a reload failure keeps the last usable UI
snapshot and states that the documents were already saved.

Automatic runtime discovery produces an effective executable path for the
current session. Platforms use that same path to resolve the launch command.
An automatic path is not a persisted user selection and is written to `.lithe/toolchains/local.json`
only after an explicit editor save.
On Windows, Node-backed commands resolve their package-manager shim from the
selected Node installation. They do not fall back to a PATH shim from another
installation, and Windows executable extensions take precedence over extensionless
shell scripts.

#### Built-in process runs

Four providers start a script or a program without any plugin, so they keep
working when no plugin is installed or a plugin fails: `process.shell` (a shell
script), `process.powershell` (a PowerShell script), `process.batch` (a batch
script run by `cmd`, Windows only) and `process.executable` (a program started
directly). Interpreters of other languages and build tools stay with the
plugins that declare them. Every `process.*` provider is reserved for Core; a
kind this Core does not know is invalid instead of belonging to a plugin.

An entry keeps its choices in `extensions.process`: `script` (a file,
project-relative with `/` or absolute) or `text` (script text), `program` (a
bare name looked up on `PATH`, a project-relative path containing `/`, or an
absolute path), `interpreter` (named like `program`; absent picks one
automatically), `interpreterArguments` (absent uses the automatic ones) and,
for PowerShell, `executionPolicyBypass` (default `true`, saved only when
`false`). Script kinds need exactly one of `script` and `text`; a program needs
`program` and allows none of the others. `args` holds the script options or the
program arguments, and `cwd` and `env` keep their usual meaning. Keys a later
release adds are kept when an older Core saves the entry.

The automatic interpreter of a shell script is its `#!` line, else `/bin/sh`;
on Windows it is the program the `#!` line names (`#!/usr/bin/env bash -e`
becomes `bash -e`), else `bash`, both looked up on `PATH`. PowerShell uses
`pwsh` outside Windows and `powershell` on Windows, with `-NoLogo -NoProfile`;
batch uses `cmd /d`. A chosen interpreter drops the automatic arguments.

`runConfig.configurationTypes` accepts `{runTypePlugins?}` and returns
`{types: [{provider, availability?}], localizations?}`, every kind a user can
create, in display order: the built-in process runs, then the types installed
plugins declare (see [Plugin-declared types](#plugin-declared-types)). Every
platform creates and edits every built-in kind; a kind this platform cannot run
carries the `availability` its configurations resolve with
(`unsupportedPlatform` for batch outside Windows), so hosts can say so before
the user saves one.

`runConfig.editorForm` accepts `{root, provider?, runType?, configurationId?,
values?, runTypePlugins?}` and describes the editor of a new configuration of
`provider` (with `runType` for a declared type) or of the saved
`configurationId` (its provider and type must match when both are given).
`values` holds the open editor's unsaved values; they replace the saved ones so
automatic values follow the edit. It returns `{formVersion, provider,
configurationId, values, fields, availability?}`. `availability` is present
when this platform cannot run the kind, as in `runConfig.configurationTypes`;
the form still edits and saves it. `formVersion` is `1`; a host refuses a newer
one. `values` maps field IDs to the current values. `fields` is the ordered list
of `{id, kind, required?, placement?, automatic?, options?, visibleWhen?,
note?, shellFamily?, label?, description?, placeholder?, optionLabels?}`:

| Attribute | Meaning |
| --- | --- |
| `kind` | `text`, `checkbox`, `choice` (one of `options`), `file`, `multilineText`, `arguments` (argument text), `directory`, `environment` (a list of `{name, value}` rows) or `executable` (a program name or path) |
| `placement` | `header` puts the field in the editor's top row, beside the name |
| `automatic` | The value used while the field is empty, shown as its placeholder |
| `visibleWhen` | `{field, equals}`: shown only while that field has that value |
| `note` | An explanation key; `windowsOnly` says the field matters only on Windows |
| `label`, `description`, `placeholder` | Text a plugin declared for its field, already translated; built-in fields have none and hosts label them from the field ID |
| `optionLabels` | On a declared `choice` field, the display title of each value that has one |
| `shellFamily` | On an `executable` field, the family of shell it takes: `posix` (sh, bash, zsh and the like), `powershell` (Windows PowerShell and `pwsh`) or `cmd`. A host that finds the installed shells may offer those of the family as choices beside the automatic value and a path of the user's own; the value is still a program name or path. The `interpreter` field of each script kind has it |

Hosts draw the fields in order, skip a field whose `kind` they do not know and
send back every value they received, including keys they do not show, so a
later Core adds fields without a host change. Every editor starts with the
header fields `name`, `storeAsProjectFile` and `allowMultipleInstances`.
Script kinds then show `source` (`file` or `text`), `script`, `text`,
`scriptOptions`, `workingDirectory`, `environment`, `interpreter`,
`interpreterArguments` and, for PowerShell, `executionPolicyBypass`; a program
shows `program`, `programArguments`, `workingDirectory` and `environment`. An
empty name saves the automatic name, the script or program file name. A saved
entry that is neither a built-in process run nor of a declared type is
`not_supported`.

`allowMultipleInstances` (IntelliJ IDEA's "Allow multiple instances") is saved
on the configuration only when `true` and resolved like any other key. While a
configuration runs, starting it again stops the running process first; with
`allowMultipleInstances` the host starts another process beside it and keeps a
console for each.

`runConfig.saveConfiguration` accepts `{root, provider, runType?,
configurationId?, values, plugins?, runTypePlugins?}`. It replies `{status: "invalid", errors: [{field, code}]}`
when a value is wrong, else `{status: "saved", id, changes}`. `code` is
`required`, `conflict`, `notAllowed`, `tooLong`, `invalidCharacter`,
`invalidPath`, `notFound`, `outsideProject` (a working directory outside the
project), `invalidName` (an environment variable name) or `duplicate` (an
environment variable given twice); hosts show the message for the code beside
the field. A new entry gets a `user:` ID from its name. The entry is saved whole
in the project layer when `storeAsProjectFile` is `true` and in the local layer
otherwise, and removed from the other layer, so it lives in one file. A path
inside the project is saved project-relative with `/`, other paths absolute; a
program in the project root gains `./` so it is not looked up on `PATH`. Keys and
extension namespaces the editor does not show are kept.

`runConfig.deleteConfiguration` accepts `{root, configurationId, plugins?}` and
returns `{changes}` that remove the saved `user:` configuration from every layer.
Generated entries cannot be deleted.

To create an editable variant of a build provider configuration in a single
operation, use `runConfig.updateOptions` with `scope: "localCopy"`,
`configurationId` set to the resolved source and a nonempty `copyName`.
The remaining fields are the ordinary launch options. The response
`{id, changes}` includes the new user ID. All changes are local, including
preservation of a generated source that the new variant would otherwise hide.
The Core validates options and steps against the staged copy before returning
any changes. `localDocument` and `toolchain` are not accepted for this operation.
Other scopes reject `copyName`. The separate scope also ensures that an older
Core cannot silently apply this edit to the original.

`runConfig.copyConfiguration` accepts `{root, configurationId, name, plugins?}`
and replies `{id, changes}`: the copy's new `user:` ID and the changes that
save it. The copy is the resolved configuration with every saved choice, its
folder included, under the new ID and `name` (trimmed, 1 to 256 bytes). It is
saved in the project layer when the original is a user configuration defined
there without a local override, and in the local layer otherwise, so local
choices never reach the team. A saved `build.provider` run supersedes the
generated run with the same selector, so copying a generated one also saves the
original whole in the local layer under its own ID; both stay listed, and the
original stops following later name changes of the build model.

#### Plugin-declared types

A build system may declare run configuration types
(`buildSystems[].runConfigurationTypes` in the plugin contract): data only,
the fields of the editor and the command line the values make, so a plugin
adds a kind such as Go Build without a backend. The editor commands take the
installed plugins as `runTypePlugins: {language?, plugins: [{manifest,
localizations?}]}`, in the order their types are listed. A manifest that does
not validate adds nothing. With a `language`, `runConfig.configurationTypes`
and `runConfig.editorForm` return `localizations`, one report per plugin that
declares a type, shaped as the report of `plugins.settings`: the host reads
the `readRequired` candidates from the package and sends them back as
`localizations` (package-relative path to text), and Core applies the first
one that fits. A file that does not fit is reported as
`plugin.build.invalidLocalization` and the manifest's wording is kept.

A declared type is listed as `{provider: "build.run-type", runType:
{pluginID, buildSystemID, type}, displayName, execution, description?,
icon?}`, with translated text. Its editor shows the header fields, the
declared fields as `field:<id>` with their translated `label`, `description`,
`placeholder` and `optionLabels`, then `programArguments` when the type's
arguments take `${userArguments}`, `workingDirectory`, `environment` and
`beforeLaunch`. A declared field's `kind` is `text`, `choice`, `checkbox`,
`file`, `directory` or `arguments`; its `visibleWhen` names another
`field:<id>`. The form of a declared type carries `runType` instead of
`availability`. A type no installed plugin declares, such as after the plugin
was removed, is `not_supported` in the editor; its saved configurations stay
in the run files.

Saving checks the visible declared fields (`required`, `notFound`,
`tooLong`, `invalidCharacter` and the path codes, keyed `field:<id>`) and
saves the entry with provider `build.run-type` in the plugin's document of
the chosen layer (`.lithe/run/plugin/<pluginID>.toml` or
`<pluginID>.local.toml`). It keeps `extensions.build: {pluginID,
buildSystemID, type, values}`, the visible fields' values by declared field
ID (a string, a boolean, or the list of arguments of an `arguments` field;
files and directories project-relative inside the project), with the
program arguments, working directory and environment in `args`, `cwd` and
`env`, and the type's `execution` (`application` or `task`). `runConfig.resolve` lists it
with the plugin it needs. `build.runConfigurationPlan` expands it into the
argv plan the host starts like a task plan.

A build system's `beforeLaunchTasks` (`beforeLaunchTasks` 0) declare kinds of
step for a configuration's Before Launch list the same way, such as Run Go
Command: an `id`, `displayName`, `description?`, `icon?`, fields and
`arguments`, translated from the `beforeLaunchTasks` section of the plugin's
localization. A task runs to completion in the working directory of the
configuration whose list names it, so it declares no `execution` and its
arguments cannot take `${userArguments}`. Tasks are not configuration types:
`runConfig.configurationTypes` does not list them; the `beforeLaunch` field
offers them (see [Steps before launch](#steps-before-launch)).

#### Folders and order

A configuration may name a `folder`, the folder it is listed in within its
kind (IntelliJ IDEA's `folderName`): 1 to 256 bytes, without surrounding
whitespace or control characters. A folder is display metadata saved in the
configuration, so a project configuration carries its folder to the team, and
a local entry `{id, folder}` overrides it like any other key; launching
ignores it. An invalid folder makes the configuration unavailable
(`invalidConfiguration`).

The order of the list and whether it is sorted by name are this machine's
choice, saved only in the local Lithe document under `arrangement:
{sortAlphabetically?: boolean, order?: string[]}`. The default sorts by name,
ignoring case. `runConfig.resolve` returns the configurations in the order the
list shows them and adds `sortAlphabetically`: by name when sorted, otherwise in
the saved `order`, with the configurations it does not name after it by name;
IDs that no longer resolve are skipped. A malformed `arrangement` is ignored
and reported as the `invalidArrangement` diagnostic.

`runConfig.arrange` accepts `{root, folders?, order?, sortAlphabetically?,
plugins?}` and returns `{changes}`. `folders` maps configuration IDs to the
folder each moves to, or `null` to take it out of its folder; each ID must
resolve. The folder is written to the layer that defines the configuration:
the project layer for a configuration saved there, otherwise the local layer,
where a generated configuration gets a sparse `{id, folder}` entry, and the
other layer's folder for it is removed. `order` replaces the whole saved order
(at most 4,096 IDs, repeats dropped) and `sortAlphabetically` the sort choice;
an omitted field keeps the saved value, and saving the defaults removes
`arrangement`. Nothing to change returns no changes.

#### Steps before launch

A configuration of any provider may name `beforeLaunch`, an ordered list of at
most 16 steps, each of which starts and must exit with 0 before the next step,
and the configuration itself, starts (IntelliJ IDEA's "Before launch"). A step
is one of:

- `{configuration}`: the ID of a built-in process run of the same project
  ("Run Another Configuration"). A shell script that compiles a module or a
  program that generates sources is saved as a process run and named as a
  step, so the step has the interpreter, arguments, working directory,
  environment and launch plan a process run already has.
- `{task: {pluginID, buildSystemID, type, values}}`: a task an installed
  plugin declares (see [Plugin-declared types](#plugin-declared-types)), with
  the values of its fields by declared field ID, saved like the `values` of a
  declared configuration. It runs in the working directory of the
  configuration whose list names it, without program arguments or an
  environment of its own.

A step has no other keys. A layer replaces the whole list: an empty list in the
local layer hides the steps the project layer names. A step that names the
configuration itself, or a task reference of an invalid shape, makes the
configuration unavailable (`invalidConfiguration`); a step whose target is
missing or cannot run, such as a task whose plugin was removed, is reported
when the configuration starts, so the list still resolves.

The commands below take the installed plugins as `runTypePlugins`, like the
editor commands of declared types; without them every task step is
`taskNotDeclared`.

`runConfig.beforeLaunch` accepts `{root, configurationId, localDocument?,
runTypePlugins?}` and replies `{status: "ok", steps, confirmation}` or
`{status: "rejected", refusal: {code, configurationId, task?}}`. `steps` are
what to start, in order: a run is `{configurationId, name, summary}`, a task
`{task, name, summary, workingDirectory}`; `summary` is one line naming what it
starts (the program or script and its arguments, or the task's visible field
values) for the confirmation. A step whose run names steps of its own starts
them first, as starting that run alone would, and its task steps run in that
run's working directory; at most 32 steps are expanded. `refusal.code` is
`notFound` (no such configuration), `notAllowed` (not a built-in process run),
`unavailable` (the run cannot start, see its `availability`), `cycle` (a step
leads back to a configuration being started), `tooLong`, `taskNotDeclared` (no
installed plugin declares the task) or `invalidTaskValues` (its saved values no
longer fit the task, such as an empty required field); `configurationId` names
the step, or for a task the configuration whose list names it, and `task`
(`{pluginID, buildSystemID, type}`) is set for the two task codes.

`confirmation` is `{fingerprint}` when the project layer names any of the
expanded lists, and `null` otherwise. Those steps run code from the repository
that nobody chose on this machine, so the host asks the user before running
them, showing each step's name and summary, and remembers the fingerprint per
project in its own storage, never in the project. The fingerprint is a SHA-256
over the lists, the definitions of the runs they start, and each task with its
values and working directory, so changing any of them asks again; it does not
cover the contents of a script file a step runs or the plugin's declaration of
a task. A list the local layer names, including one that starts runs the
project defines, was chosen on this machine and needs no confirmation. The
host runs a run step through `runConfig.createLaunchPlan` and a task step
through `build.beforeLaunchTaskPlan`, writes their output to the console of the
configuration that starts, stops them with that configuration, and does not
start the configuration when a step fails or is stopped. Run and Debug both run
the steps.

`runConfig.editorForm` adds a `beforeLaunch` field to every process run with
`candidates: [{id, name}]`, the runnable process runs other than the edited
one, and `tasks`, each task kind the installed plugins declare as `{runType,
displayName, description?, icon?, fields, values}`: `runType` is `{pluginID,
buildSystemID, type}`, and `fields` and `values` describe the task's own form,
keyed `field:<id>` like the editor of a declared type, with the defaults as
`values`. The field's value is the list of steps: a run is its configuration
ID, a task `{task, name, summary, values}` with the form values of its fields,
and a task no installed plugin declares `{task, name, summary, missing: true}`,
so the editor still shows and keeps it.

`runConfig.checkBeforeLaunchTask` accepts `{root, runType, values?,
runTypePlugins?}`, the form values of a task step being added or edited, and
replies `{status: "ok", step}` with the step to put in the field's value, or
`{status: "invalid", errors: [{field, code}]}` with the codes and `field:<id>`
keys of a declared editor. A task no installed plugin declares fails the call
with `not_supported`. Nothing is written; the step is saved with the
configuration.

`runConfig.beforeLaunchField` accepts `{root, configurationId,
localDocument?, runTypePlugins?}` and replies `{candidates, tasks, value}`:
the field of `runConfig.editorForm` for a saved configuration of any
provider, with `value` the effective list. It serves an editor that edits
the list without the rest of a form, such as the editor of a build run, which
then sends the edited value to `runConfig.updateOptions`. An unknown
configuration is `invalid_request`.

`runConfig.saveConfiguration` checks the field like `runConfig.beforeLaunch`
and reports `{field: "beforeLaunch", code}` with `notFound`, `notAllowed`,
`unavailable`, `conflict` (a cycle), `tooLong`, `taskNotDeclared` or
`invalidTaskValues`. `runConfig.updateOptions` and `runConfig.saveEditorChanges`
accept an optional `beforeLaunch` list for any configuration, in the field's
value shape, with an optional `runTypePlugins`: omission keeps the saved
steps, an empty list removes them from the edited layer (and in the local layer
hides the project's), and a list that cannot run is `invalid_request` with
`beforeLaunch: <code>` in the details.

`runConfig.createLaunchPlan` accepts `root`, `configurationId`, optional
`localDocument` and optional `inlineScriptBase`. It resolves the configuration
through the same layers and rejects a missing, disabled or unavailable one.
Core assembles only process-based plans: a
configuration with a bare program-name `command` returns
`executable: { command }`, which the host resolves on PATH; one that transfers
executable ownership to a runtime toolchain (`toolchains.runtime`) returns
`executable: { toolchain }`, which the host resolves from its toolchain
registry. Any other configuration, including a `build.provider` reference, is
`invalid_request`: ecosystem launch semantics stay with the plugin that
declared the run. The plan also returns the string argument array, the
project-relative `workingDirectory`, an empty `environment` reserved for
toolchain-derived values, and the configuration's literal `env`. All project
paths use `/`, reject absolute paths and `..` traversal, and remain relative to
`root`.

A built-in process run is planned for the host platform. `executable` is
`{command}` for a name the host looks up on the `PATH` of the launch
environment, or `{path}`, a native absolute path; `arguments` already hold the
interpreter options, the script and its options (PowerShell gains
`-ExecutionPolicy Bypass` on Windows unless turned off, then `-File`). A missing
script file, or a program or interpreter named by a path that is not a file, is
`invalid_request`. Two more keys may appear:

- `inlineScript: {path, content}` for a script saved as text. The host writes
  `content` to `path` before starting and removes it after the process exits.
  `path` is `inlineScriptBase`, an absolute path prefix in a host-owned
  temporary directory (never the application bundle or install directory),
  followed by `.sh`, `.ps1` or `.cmd`; planning such a run without it is
  `invalid_request`. The content ends with a line break, uses CRLF for batch and
  starts with a UTF-8 byte order mark for PowerShell on Windows.
- `commandLine` for a batch script: the exact Windows command line
  (`cmd /d /s /c "<script> <options>"`, each word quoted the way `cmd` reads
  it). `cmd` does not split quotes the way other programs do, so the host passes
  this line unchanged instead of quoting `arguments` itself.

Batch runs are `not_supported` outside Windows.

In a remote workspace (a request carrying `remoteWorkspace`) every
`runConfig.*` command reads and checks the host's files, and process runs are
planned for the host, which is Linux or macOS, so they never get a Windows
interpreter or a batch script even when the client is Windows. The plan's
`executable.path`, `arguments` and `inlineScript.path` are host paths, and
`inlineScriptBase` must name a host temporary directory, so the client starts
the process on the host without translating the plan. A host that cannot be
reached fails the request instead of reporting a file as missing.

`diagnostics.redactText` accepts `text` and returns `redacted` with
credentials, tokens, and home-directory paths replaced by stable placeholders
(`<redacted>` for secrets, `<HOME>` for a macOS/Linux `Users`/`home` path or a
Windows drive-letter `Users` path). Hosts run every diagnostic-bundle log
line, panic report, and other free-form text through this command before it
is staged for export; the command never reads the filesystem itself.
Re-running it over already-redacted text is a no-op.

`diagnostics.prepareLogEvent` accepts `{scope,message,fields}` and returns
`{category,scope,message,fields}`. The fixed categories are `application`,
`language`, `run`, `git`, `plugins`, and `performance`; unknown scopes route to
`application`. Recursive field redaction precedes JSON escaping, bounds nesting
and collection sizes, and excludes credential, source-content, buffer, history,
and environment fields. Hosts attach schema version 1, UTC RFC3339 timestamp,
severity, opaque process/session/operation/window identities and sequence numbers.
Native queues, filesystem access, directory fallback and write ownership remain
in platform adapters. See `fixtures/diagnostics/logging-v1.json` for budgets.

`diagnostics.queryLogs` accepts bounded `{sources:[{category,text}],category?,
minimumLevel?,sessionId?,search?,since?,until?,limit?}`. It returns
`{content,truncated,matchedLines}`: a stable merged timeline, inclusive severity
and UTC time bounds, exact session filter, case-insensitive text search, and the
last 1–10000 matching lines. Hosts resolve current/previous session selection,
apply the module/session filters before the file-count cap, read bounded file tails,
discard partial first lines, and report both native
collection truncation and Core query truncation, including files omitted by the cap.
Time comparisons use parsed RFC3339 instants, so fractional precision and equivalent
UTC offsets do not change ordering or inclusive boundaries. Missing filters include all.

Structured logging v2 adds pure opt-in commands. The v1 APIs and commands above
retain their behavior and public Rust signatures. Native adapters own writable
log roots, I/O, clocks, queues, and file lifecycle operations. Core never resolves
logs under installed application resources. Executable cases and numeric errors
are in [`logging-v2.json`](../fixtures/diagnostics/logging-v2.json).

All commands use the existing `{id?,command,payload}` Core request/response
envelope. Malformed payload shapes return outer `invalid_request` without raw
input. Channel, query, and retention domain results are the union
`data:{result:...}` or `data:{error:{code,reason}}`; callers inspect that union even
when outer `ok` is true. Batch encoding returns
`data:{results:[{line}|{error:{code,reason}}]}` in input order. Reasons are safe
parser diagnostics; hosts localize codes for presentation.

- `diagnostics.resolveEngineLogSubject` accepts
  `{role,providerId,pluginId?,logSubject?}` and returns direct
  `data:{channel,segment}` (no nested domain result). `role` is required and is
  `language_server|vcs|build|toolchain|backend`; `providerId` is a required string.
  It calls the same `SessionLogIdentity::new` as engine startup, including the
  stable `invalid-<first 32 lowercase SHA-256 hex digits>` fallback for unsafe or
  absent routing identities. This pure command does no I/O and can run before
  startup. Malformed shapes and unknown roles use outer `invalid_request`, with
  no new numeric or domain code. macOS caches its result by provider ID for
  host-owned stages, cache cleanup, degradation and issue facts; a resolution
  failure skips only that structured host fact and preserves startup/v1 behavior.
- `diagnostics.resolveLogChannel` accepts
  `{channel,rotationIndex?:0,existingChannels?:[]}` and returns
  `{result:{relativePath,category,pluginFilesPath?}}` or `{error}`. The category maps app/update/remote/agent
  and overflow to application, editor/lsp to language, vcs to git, perf to performance,
  run/debug/terminal to run, and plugins to plugins. The optional plugin files
  path is returned only for `plugins/<id>/host` using `plugin_files_path`. Roots are `app`, `editor`, `perf`,
  `lsp`, `vcs`, `run`, `debug`, `terminal`, `remote`, `agent`, `update`, `plugins`.
  Channels are `root`, non-plugin `root/segment`, or `plugins/<id>/host`. Segments match
  `[a-z0-9][a-z0-9._-]{0,63}`, excluding trailing dots and Windows device
  basenames (`con`, `prn`, `aux`, `nul`, `com1`–`com9`, `lpt1`–`lpt9`,
  including those followed by an extension). Paths are `app.log`, `vcs/git.log`, or
  `plugins/<id>/host.log`; positive rotation indices produce `git~1.log` siblings. The `~` delimiter
  cannot occur in a channel, so rotations never alias dotted channel IDs.
  After 128 admitted channels a new identity maps to `_overflow.log`; existing
  channels retain their paths. The overflow sink rotates as `_overflow~1.log`
  and its header uses the channel `_overflow`. Rust `plugin_files_path` returns
  `plugins/<id>/files/`. `session_directory_name`,
  `parse_session_directory_name`, and `session_relative_path` convert explicit
  RFC3339 start time/full UUID to `sessions/YYYY-MM-DDTHH-MM-SS_<8 lowercase
  hex>`. Native adapters join these relative paths only to platform-owned
  writable storage, never a bundle or installation directory.
- `diagnostics.encodeLogBatch` accepts `{validateCatalog?:false,deduplicate?:false,previousEvent?:event,headers?:[],events:[{ts,level,seq,event,op?,msg,
  fields?:{key:scalar}}]}`. `level` is `DEBUG|INFO|WARN|ERROR`, `seq` is `u64`,
  and `ts` is RFC3339 normalized to UTC milliseconds. Scalars become text;
  arrays and objects fail per item. Malformed event shapes also fail per item.
  Disk order is timestamp, level, `seq`, `event`, optional `op`, `msg`, then
  lexical context keys (the truncation marker is last). Keys match
  `[a-z][a-z0-9_]{0,63}` and cannot repeat or reuse reserved keys
  (`ts`, `level`, `seq`, `event`, `op`, `msg`). Event/op
  identities are nonempty bare tokens. Shared redaction runs before escaping,
  including prefixed credential-key fields such as `client_secret` and
  `auth_token`; the same structured-field redactor runs on queried v1/v2
  evidence. Bare values match `[A-Za-z0-9._:/@+-]+`;
  other values use double quotes, escaping quote, backslash, newline, carriage
  return, tab, and other controls as `\u{XX}`. Each result excludes a newline
  and reserves one byte for it within 8192 bytes. Oversized lines shorten the
  longest non-reserved context values first and append `truncated=1`.
  If needed, the message is shortened next; mandatory identity/key overhead
  that still cannot fit returns `-32046`. No context keys are silently dropped.
  Rust `encode_header`/`decode_line` support
  `#lithe-log v2 session=<uuid> pid=<u32> app=<bare version> channel=<channel> started=<UTC milliseconds>`.
  `decode_line` returns a typed header or record and rejects invalid lines with
  reasons. `repeated_event` and `dropped_event` create ordinary `log.repeated`
  records with `count,first,last,of`, and `log.dropped` records with `count`.
  With `deduplicate:true`, adjacent facts with equal event ID, fields, channel,
  level, message and op merge within a batch into `log.repeated`; structural hashing
  is followed by equality comparison. Results then correspond to retained records,
  and the repeated record uses the last omitted event sequence. Every failed header
  or event result carries `index`, the zero-based position of the rejected item in
  its input list, so hosts can name the rejected event without relying on result
  order; successful results have no `index`. `previousEvent`
  carries the prior batch’s last input for bounded cross-batch comparison; it is
  validated again and never emitted by itself.
  With `validateCatalog:true`, every ordinary event must exist in `catalog::EVENTS`;
  required/unknown/invalid fields and a mismatched level fail before encoding.
  Messages and channels are derived from the catalog, never trusted from input.
  Before strict field validation, Core redacts declared error/text messages, removes
  control characters, and truncates to at most 1024 bytes at a UTF-8 boundary.
  `catalog::validate_fields` still rejects unnormalized strings, invalid types, unknown
  keys, incomplete error components, and invalid code/domain tokens.
  Path fields are redacted before template interpolation; unrecognized absolute
  paths become `<PATH>`. Item results additionally contain `channel` on success.
  Codes: `-32053` unknown event, `-32054` missing field, `-32055` invalid field,
  `-32056` unknown field, `-32057` catalog level mismatch.
  Catalog validation rejects `event:legacy` as an unknown event. macOS collects only v2
  session files; its v1 files participate solely in age retention. The public v1
  APIs, old commands and shared v1 query compatibility remain available to Windows.
  `log.dropped` and `log.repeated` accept only their documented field shapes and
  an optional validated `channel`. No other identity bypasses catalog validation.
  Optional `headers:[{session,pid,app,channel,started}]` returns ordered `headers`
  results and `sessionPath`, using the same Core header/session grammar. These
  fields are additive; the default generic PR1 batch remains compatible.
  Overflow rotation paths are `_overflow~1.log` and `_overflow~2.log`.
- `diagnostics.queryLogsV2` accepts `{sources:[{relativePath,text,
  startsMidLine?:false,firstLineNumber?:1}],channelPrefixes?:[],minimumLevel?,levels?:[],
  since?,until?,search?,fields?:{key:value},op?,limit?,expression?,histogramBuckets?}`. The adapter marks a
  tail beginning inside a line with `startsMidLine:true`; Core discards its
  first fragment without counting it as invalid. Complete first lines stay.
  Paths are session-relative v2 paths, `sessions/<name>/<path>`, or legacy
  `<category>/lithe.*.log`. Channel prefixes match slash boundaries; severity
  and parsed RFC3339 time bounds are inclusive; `levels` is an exact severity set
  (intersected with `minimumLevel`; an empty array matches nothing); search is case-insensitive;
  field/op filters match exactly, including reserved `ts` and `level` fields. Returns `{result:{records:[{channel,
  relativePath,lineNumber,ts,level,seq,event,op?,msg,fields}],channelCounts:
  {channel:{warn,error}},truncated,skippedInvalidLines}}` or `{error}`.
  Counts reflect all filtered matches before the newest 1–10000 limit (default
  2000). Records sort ascending by parsed timestamp, seq, file, line, then
  source order. The aggregate native-tail byte budget is 10 MiB. Omitted bytes,
  partial first lines, or output limits set `truncated`. Invalid physical lines
  are skipped and counted. V1 records use `event:legacy`, preserve available
  sequence/op/context, and map application→app, language→lsp, git→vcs,
  performance→perf, run→run, plugins→plugins. Queries redact decoded evidence.
  Each returned record also includes `line`, the canonical, redacted v2 line for
  presentation and frozen export (without a newline).
- `diagnostics.planLogCollection` accepts `{files:[{relativePath,sizeBytes,modifiedAt}],
  currentSession,session,category?,recentSessions?,since?}`. Inventory is raw log-root-relative native
  metadata; no contents are read before planning. `session` is `all|current|previous`,
  and category is one of the existing six product categories. Returns
  `{result:{reads:[{relativePath,offset,maxBytes}],truncated,estimatedBytes,sessions}}` or `{error}`.
  Only validated v2 session log files are selected; plugin-owned `files/` and legacy
  files remain retention inputs. Filters run before budgets. Order is newest session,
  active before rotation 1 before rotation 2, descending native modification instant,
  then lexical path. Session ties use descending basename. Previous means the newest
  session other than current. Reads are capped at 200 files, 2 MiB per file and 10 MiB
  aggregate. Any omitted eligible bytes/files set truncated. Duplicate paths or invalid
  selections return -32058; invalid selected timestamps return -32035. Exact native
  offsets and read sizes belong to Core; adapters validate containment and report I/O errors.
- `diagnostics.planLogRetention` accepts `{sessions:[{name,files:[{
  relativePath,sizeBytes,modifiedAt}]}],legacyFiles?:[same file shape],
  currentSession,now,limits?:{maxAgeMs,totalBytes,perfBytes,pluginFilesBytes},
  startupCleanup?:false}`. Timestamps are explicit RFC3339. Defaults are 30
  days, 100 MiB combined, 20 MiB perf, 20 MiB per plugin files directory per
  session. Returns `{result:{deletions:[{relativePath,directory,reason}],
  warnings:[{session,pluginId,relativePath,sizeBytes,limitBytes}]}}` or `{error}`.
  Paths are relative to the writable log root and sorted lexically. Whole
  sessions expire first, combined pressure removes oldest whole sessions,
  then perf files are removed from oldest surviving sessions and startup
  cleanup removes oldest plugin files. Whole-session removal supersedes child
  deletion. Reasons are `expired|totalBudget|perfBudget|pluginFilesBudget`.
  The current session and all its files are always protected, even if budgets
  cannot be satisfied. Runtime plugin overages emit warnings; startup may also
  delete files in inactive sessions. Legacy files count toward the total but
  only age can delete them. `should_rotate(size)` is true above 10 MiB;
  `rotation_indices_to_delete` returns existing indices >=2 to remove before
  shifting active→1 and 1→2, retaining three segments including active;
  `rotation_paths_to_delete` resolves those indices to session-relative paths.
  Unsafe paths, duplicate inventories, and negative age limits are rejected.

#### Log-window pure APIs (PR4 stage A)

These additions do not change any v1 public item or the bytes of v1
`level/message/detail` evidence. All new request fields are optional. Standard
Core envelopes remain `{ok:true,data:...}`; domain failures of compose, format,
query and collection are `data:{error:{code,message}}`, and their successes are
`data:{result:...}`. Parse succeeds directly as `data:{terms,errors}` because an
incomplete draft is an expected editing state. Malformed JSON payload shapes use
the existing outer InvalidRequest failure.

`diagnostics.parseLogFilter` accepts `{expression}` (at most 1024 UTF-8 bytes).
Returns `{terms:[{kind,key?,value,negate,start,end}],errors:[{start,end,code,message}]}`.
Ranges are half-open **UTF-16 code-unit offsets**, including negation and quotes,
for native text highlighting. For an over-budget expression, the sole
`expressionTooLong` diagnostic has `[0,0)` to avoid scanning unbounded input.
Kinds: `level_at_least|level|op|event|channel|regex|field|text`.
All terms intersect; a leading `-` negates a term, while `-` alone is text.
Whitespace separates terms except inside quotes or `/regex/`. Quoted values
support `\\` and `\"` escapes; other quoted escapes fail. A quoted bare token
always means text, including a leading hyphen or reserved-looking syntax.

- `level>=debug|info|warn|error` is inclusive; `level:<value>` is exact.
  Aliases `dbg/inf/wrn/err` and operator names are case-insensitive. Parsed level
  values normalize to the full lowercase label. Unknown levels are errors.
- `op:`, `event:`, `channel:` perform case-insensitive string prefix matching.
  Expression channel prefixes intentionally do not require a slash boundary;
  the existing `channelPrefixes` argument retains its boundary semantics.
- `/pattern/` matches the message case-insensitively using the existing Rust regex
  engine: at most 256 Unicode characters, 1 MiB compiled size and DFA cache limits.
  Whitespace inside regex delimiters is allowed; escaped slashes remain regex text.
- `key:value` / `key=value`, for `[A-Za-z0-9_.]+` keys other than reserved
  operators above, match case-insensitive substrings in the field's string form.
  Reserved record fields `ts/seq/msg` and context fields `server/plugin` are supported.
  Keys compare case-insensitively. Reserved operators require `:`, not `=`.
- Other bare words use the existing search scope: channel/event/op/message/context.
  Empty values, malformed quotes, unsupported escapes and invalid regexes are errors.

Diagnostic codes: `expressionTooLong`, `regexTooLong`, `invalidRegex`,
`invalidLevel`, `emptyValue`, `unterminatedRegex`, `unterminatedQuote`,
`invalidEscape`, `invalidOperator`, `invalidQuote`. Messages are fixed technical
English; hosts localize by code. `queryLogsV2` rejects any erroneous expression
with **-32060, "Invalid log filter expression"**; hosts retain the prior results
and use parse diagnostics for the draft.

`diagnostics.composeLogFilter` accepts `{expression,term:{kind,key?,value,negate?:false}}`
and returns `{expression}` in `result`. Positive predicates replace all existing
positive predicates of the same kind (field predicates additionally require the
same key), placing the new token at the first replaced position. Negative
predicates append unless an identical negative predicate exists. Non-regex values
compare case-insensitively for deduplication; regex patterns compare exactly because
inline flags can affect semantics. Other source tokens, whitespace and order remain
unchanged. Values are quoted/escaped as needed; text is always quoted. Invalid drafts,
invalid terms or a composed expression over 1024 bytes return -32060.

`queryLogsV2` adds these fields in `result`:

```json
{
  "records": [{"line":"...", "channel":"app", "relativePath":"app.log", "lineNumber":1,
    "ts":"2026-11-03T00:00:00.000Z", "level":"WARN", "seq":1,
    "event":"app.failed", "op":"one", "msg":"failed", "fields":{},
    "foldKey":"c4d60ef213ff7102", "epochMs":1793664000000, "opOffsetMs":0}],
  "foldMinimumRun":3,
  "channels":{"app":{"total":1,"matched":1,"warn":1,"error":0}},
  "channelCounts":{"app":{"warn":1,"error":0}},
  "histogram":{"startEpochMs":1793664000000,"endEpochMs":1793664000001,
    "bucketMs":1,"buckets":[{"debug":0,"info":0,"warn":1,"error":0}]},
  "opSummary":{"op":"one","count":1,"firstEpochMs":1793664000000,
    "lastEpochMs":1793664000000,"durationMs":0},
  "truncated":false,"skippedInvalidLines":0
}
```

`queryLogsV2` additionally accepts optional `filterSince` / `filterUntil` RFC3339
bounds, intersected with `since` / `until`. Each pair must be ordered (-32052 otherwise);
a disjoint intersection succeeds with zero records. This lets an export range and a
window time selection share Core's exact instant comparison.

Optional `afterSequences:{sessionBasename:u64}` excludes records at or below the
specified session's sequence. Keys use the session directory grammar; the empty key
represents session-relative sources without a `sessions/<name>/` prefix. Sequences
from different sessions are never compared. The response's `sessionSequences` maps
each supplied session to its highest decoded sequence, before filters and limits.
Native live sources should carry their current session prefix so historical and
live queries use the same identity. Missing fields preserve existing queries.

`foldKey` is lowercase 16-digit FNV-1a 64 hex over channel, canonical uppercase
level, event, message in that order; each UTF-8 value is preceded by its byte length
as a little-endian u64. This encoding is stable across versions/architectures.
Hosts group adjacent equal keys and collapse only runs of at least 3.
`epochMs` parses the record timestamp; submillisecond ordering still uses the full
instant. `channels` counts all decoded records before filters, within supplied input
and its byte budget: `total`, `warn` and `error` see every decoded record. Its
`matched` counts the records past `afterSequences` that pass every predicate
**except `channelPrefixes`** (levels, op, fields, search, expression, time bounds),
before output limiting, so a channel list can show what each channel, selected or not,
would contribute. Existing `channelCounts` retains filtered-before-limit semantics.

`histogramBuckets` must be 1..240 (else -32061). Histogram uses every predicate
**except since/until**, before output limiting. `histogram` is null when absent or
empty. Exactly the requested number of buckets is returned, including empty trailing
buckets; width is `ceil((maxEpochMs-minEpochMs+1)/count)`, at least 1 ms, and end is
exclusive `start + width*count`. The maximum event is always included.
`opSummary` and per-record `opOffsetMs` appear only with the existing explicit `op`
argument. Summary includes all matches of all query predicates before limit;
offset is relative to its earliest instant. An empty op result has count/instants/
duration zero. Filtering op through expression alone does not add these fields.

`diagnostics.formatLogRecords` accepts
`{lines:[String],format:"json"|"markdown",environment?:{appVersion,osVersion,architecture,plugins:[String]}}`
and returns `{text}` in `result`. Limits: 10000 lines and 4 MiB including one separator
byte per line; environment strings total at most 64 KiB and at most 1000 plugin IDs.
Budget violations use -32062. Each line is decoded again: decoder failures keep their
precise codes, headers/noncanonical/nonredacted lines use -32063. JSON without an
environment is one pretty object for one line, otherwise an array (including empty).
With environment it is `{environment:{...},records:[...]}`. Markdown is
`**Lithe**` plus optional version/OS/architecture JSON strings separated by ` · `,
optional `Plugins: [JSON strings]`, a blank line and an `ndjson` fenced block of
unchanged canonical lines followed by a newline. The fence grows if evidence contains
backticks. The evidence grammar remains canonical v2 even though the technical fence
label is `ndjson`. Keys/headings are fixed English report syntax, not UI copy.

Collection inventory is bounded to 10000 entries. `recentSessions` must be 1..10,
otherwise -32058. It includes current (even with no eligible files or a skewed clock), then selects
the newest remaining sessions to fill N slots, **before** intersecting `session:all|current|previous`, category
and since. `since` is
inclusive RFC3339 (-32035 if invalid): a file qualifies if its session directory start
**or** its modification instant reaches the cutoff. Previous still means the newest
inventory session other than current, independent of category/time. Budgets apply last.
`sessions` lists eligible session names before read budgets, newest first, excluding
sessions with no eligible files; `estimatedBytes` sums selected `maxBytes` (already
bounded by each file size), before compression. Crash collection remains host-owned
and passes through `diagnostics.redactText`.

Each v2 numeric domain code has one meaning. Existing outer Core string codes
are unchanged:

| Code | Meaning |
| --- | --- |
| -32031 | Unknown channel root |
| -32032 | Unsupported channel shape |
| -32033 | Invalid channel/plugin segment |
| -32034 | Invalid full session UUID |
| -32035 | Invalid timestamp |
| -32036 | Invalid session directory basename |
| -32037 | Invalid context field key |
| -32038 | Reserved key reused as context |
| -32039 | Duplicate context key |
| -32040 | Invalid file header |
| -32041 | Invalid line grammar |
| -32042 | Invalid value escape |
| -32043 | Missing or misordered reserved fields |
| -32044 | Invalid unpadded u64 sequence |
| -32045 | Invalid log level |
| -32046 | Line cannot fit the byte budget |
| -32047 | Non-scalar context value |
| -32048 | Invalid event or operation identity |
| -32049 | Invalid retention inventory or limits |
| -32050 | Invalid query source path or line origin |
| -32051 | Invalid structured event JSON shape |
| -32052 | Reversed query time range |
| -32053 | Unknown catalog event |
| -32054 | Missing catalog field |
| -32055 | Invalid catalog field |
| -32056 | Unknown catalog field |
| -32057 | Catalog level mismatch |
| -32058 | Invalid collection inventory or selection |
| -32059 | Core event owner mismatch |
| -32060 | Invalid log filter expression |
| -32061 | Invalid histogram bucket count |
| -32062 | Log copy input exceeds budget |
| -32063 | Expected canonical redacted log record |
| -32064 | Invalid host plugin operation |

Diagnostic previews freeze the selected redacted bytes before confirmation.
Windows returns a `snapshotId` from `preview_diagnostic_bundle`; export consumes
that exact ID once. Discard releases it on cancel; at most four previews remain
in memory for five minutes. macOS retains the staged files until export/cancel.
Both exports include `collection-status.txt` with truncation, dropped-event and
write-failure counts. Legacy flat logs remain available with the all-session
selection; native adapters never scan arbitrary workspace or terminal files.
Detailed diagnostics are limited to the selected category and expire after
15 minutes; warnings/errors remain enabled in installed builds.

The native settings entry is Tools → Logs and Diagnostics on both platforms;
persisted category identities remain `Diagnostics` (macOS) and `logs` (Windows).
The timeline, diagnostics, locations, retention/cleanup and export sections follow
`fixtures/diagnostics/logging-ui-v1.json`. Clearing explicitly affects all managed
modules/sessions in the effective directory regardless of display filters.
Preview confirmation shows its frozen module/session/level selection. Native
views retain platform styling and present actual diagnostic scope and collection
health, rather than inferring them from the currently selected view filter.

`diagnostics.buildManifest` accepts an `environment` object
(`appVersion`, `osName`, `osVersion`, `cpuCoreCount`, `memoryRssBytes`,
`diskFreeBytes`), a `files` array of already-staged, already-redacted entries
(`relativePath`, `sizeBytes`, `description`), and
`generatedAtEpochMilliseconds`. It returns a `schemaVersion`ed manifest with
`files` sorted by `relativePath` so the listing shown to the user before they
confirm a diagnostic export — and the zip's contents — are deterministic
across runs and across platforms. Hosts gather the environment and file facts
natively; this command only shapes and sorts them. The additive top-level
`redaction:"core-v2"` identifies the shared redaction boundary; schemaVersion remains 1.
Windows consumes the original fields and may ignore this marker.

### AI configuration

These commands, like every `ai.*` command, are implemented in the `lithe-ai` crate
(`rust/crates/ai`); `lithe-core` only routes them.

`ai.configuration.sources` takes `{source, home, environment}` (`source` is
`codex` or `claude`, `home` an absolute path, `environment` only the directory
overrides `CODEX_HOME` / `CLAUDE_CONFIG_DIR`) and returns `{files}`: the native
files `{file, path}` the platform should read. `ai.configuration.parse` takes
`{source, files, environment, allowIncomplete}` with the file texts keyed
`config`, `auth`, `settings`, `credentials` and `root`, each at most 1 MiB, and
returns `null` when nothing is configured, otherwise `{model, provider, issue,
reasoningEffort, hasCredential, credential, unsupportedAuthentication}`. The
response never contains a secret: `credential` is a locator
(`{kind: "environment", name}` or `{kind: "file", file, path}`) that the host
resolves natively against the same text or environment. Malformed input returns
`invalid_request` with a fixed code (`AI_COMMIT_INVALID_CONFIG`,
`AI_CONFIGURATION_INVALID_AUTHENTICATION`, `AI_CONFIGURATION_SMART_QUOTES`,
`AI_CONFIGURATION_TOO_LARGE`) and never echoes input. `allowIncomplete: true` is
for editor drafts: it ignores the environment, accepts blank or partial text and
keeps missing endpoint/model fields empty. The shared cases are in
`rust/fixtures/ai/cli-configuration-v1.json`. It replaces the former
`agent.parseProviderConfiguration`.

### Declarative plugins

The `plugins.declarative.*` commands implement
[`plugins/v1`](../../shared/plugins/contract/v1/README.md). They are pure: they never read the
package or the workspace, so hosts pass the parsed `plugin.json` and the
relevant facts with every call.

`plugins.declarative.validate` accepts
`{ "manifest": object, "hostCapabilities"?: { "<capability>": [integer] } }`
and returns `{ "status": "ok", "plugin": object }` with the normalized
manifest (names lowercased and sorted, argument order preserved), or
`{ "status": "rejected", "error": { "code", "message", "field"? } }` with a
stable `plugin.*` code. Every manifest declares `requires`, and a `requires`
entry the Core build does not know, or whose version it does not support, is
`plugin.api.unsupported`. When the host sends the capability versions it runs,
a manifest that requires one the host lacks is `plugin.api.unsupported` too.
Launches and executable resolution belong to the base contract, not to a
capability, and are never listed in `requires`. See Capability versions in
[`plugins/v1`](../../shared/plugins/contract/v1/README.md).

`plugins.declarative.runPlan`, `plugins.declarative.discoverTests`, and
`plugins.declarative.testPlan` accept
`{ "manifest": object, "languageID": string, "request": object }` and
revalidate the manifest first. Their requests are respectively
`{ relativeFilePath, arguments? }`, `{ relativeProjectFilePaths }`, and
`{ scope: { kind: "workspace" } | { kind: "file", relativeFilePath } |
{ kind: "testCase", identifier, relativeFilePath? }, relativeProjectFilePaths }`.
Success returns `plan` (`executable`, `arguments`, `workingDirectory`, plus
`label` and `frameworkID` for tests) or `items`; refusals use the same
`rejected` shape. Only a malformed payload is an `invalid_request` failure.
`shared/plugins/contract/v1/fixtures/` holds the golden cases.

`plugins.declarative.languageServerLaunchPlan` accepts
`{ "manifest": object, "languageID"?: string, "buildSystemID"?: string,
"vcsProviderID"?: string, "backend"?: boolean, "debugAdapterID"?: string,
"request": object }` with exactly one selector: `languageID` (a language server),
`buildSystemID` (a build provider), `vcsProviderID` (a VCS provider),
`backend: true` (the plugin backend), or `debugAdapterID` (a debug adapter).
Naming none or more than one is an `invalid_request` failure. The request is `{ pluginDirectory, stateDirectory,
workspaceStateDirectory?, logDirectory?, temporaryDirectory?, architecture, settings?, projectSettings?, projectCodeAllowed? }`. The directories are absolute host paths used only
as substitution text; the command does not read or create them. `settings` maps
setting IDs to the values the user stored for every project, and
`projectSettings` to the open project's overrides; a project value counts only
for a `scope: "project"` setting, and a missing, unknown, or no longer
acceptable value falls back to the next layer and then the declared default. Success returns
`plan` with `launch`, `arguments`, `validationArguments`,
`runtimeRequirements`, `requiredDirectories`, `requiredPackagePaths`, and
`initializationOptions`, `hostIntegration`, `settings` (the effective
values), and `workspaceConfiguration` (the server's expanded
`workspaceConfiguration`) when the plugin declares them. A `buildSystemID` plan adds
`buildProvider: { buildSystemID, executesProjectCode, mayUseNetwork,
languageServer? }`; with `languageServer` the plan is that language server's
and the host reuses its session. An unknown
architecture or an empty directory is refused with
`plugin.launch.invalidRequest`; a language without a server, an undeclared
build system, and a build system without a provider with
`plugin.launch.unavailable`. `projectCodeAllowed` is the workspace trust that
`toolchains.catalogState` reports; absent means untrusted. In an untrusted
workspace a language server that does not declare `executesProjectCode: false`
(`languageServers` 1), a build provider with a process of its own that declares
`executesProjectCode: true`, and every VCS provider are refused with
`plugin.launch.untrustedWorkspace`; a build provider on a shared server follows
that server.

A backend plan additionally returns `backend.hostServices`. These are the declared grants;
the host must provide only services it actually implements and must verify the
package and approved programs before starting the plan. A VCS or debug-adapter
plan likewise includes its corresponding typed descriptor.

A language server declared with `launch.kind: "backend"` has
no command line in its manifest; the plugin's backend chooses it. The plan this
command returns is then only the first step: `launch` is `{ kind: "backend",
function, timeoutMilliseconds }` (30000 when absent) and `resolveParams` is the
params the host sends to that backend function, `{ serverID, platform: { os,
arch }, stateDirectory, workspaceStateDirectory, logDirectory,
temporaryDirectory, settings }`; the host adds `context` and, when the plugin
declares tool definitions, `tools`, and after managed-runtime preparation the
optional read-only `runtimes: {<id>:{home,version}}` map. The request must carry all four of
`stateDirectory`, `workspaceStateDirectory`, `logDirectory`, and
`temporaryDirectory`, and the plan lists them in `requiredDirectories`. Every language-server plan carries a `sessionPolicy`
(`serverID`, `requestMethods`, `commands`, `serializedCommands`,
`forwardNotifications`, `remote`, `gates`, `state`) for the engine to enforce.

`plugins.languageServers.decodeLaunch` is the second step. It accepts
`{ manifest, languageID, request, result }`, where `request` is the first
step's request and `result` is what the backend function returned, and answers
`{ status: "ok", plan }` with the plan the host starts like any other (launch
`packaged` or `tool`, `arguments`, `environment`, `writablePaths`,
`requiredDirectories`, `initializationOptions?`, `workspaceConfiguration?`, and
`sessionPolicy` with the answer's `gates`) or `{ status: "rejected", error }`.
Refusals are `plugin.launch.unavailable` (no such server),
`plugin.launch.notBackend` (the server is not launched by a backend),
`plugin.launch.invalidRequest` (a missing directory),
`plugin.launch.untrustedWorkspace` (the workspace is not trusted, checked again
because trust can be revoked between the steps), and
`plugin.launch.invalidResult`, `plugin.launch.outsidePackage`,
`plugin.launch.undeclaredTool`, and `plugin.launch.unwritablePath` for the
answer. The golden cases are
`shared/plugins/contract/v1/fixtures/languages/language-server-launch-resolution.json`.

`plugins.languageServers.stateRetention` accepts `{ retention: { maxEntries,
maxAgeDays }, nowUnixSeconds, entries: [{ name, lastModifiedUnixSeconds }],
activeNames }` and returns `{ expiredNames }`: the inactive per-workspace state
directories the host deletes. Directories used by a running session
(`activeNames`) are never listed and count against `maxEntries`; of the others,
those older than `maxAgeDays` and those beyond the newest that fit are listed.
The host lists and deletes only directories under its own state storage, never
inside an app bundle or installation directory.

The `plugins.commandInstallers.*` commands implement
[Command installers](../../shared/plugins/contract/v1/README.md#command-installers).
They revalidate the manifest, read nothing and start nothing.
`plugins.commandInstallers.requirements` accepts `{ manifest, platform?: { os,
arch } }` and returns `requirements: { consumers: [{ kind, id, commands: [{
command, installer }] }], installers: [{ id, commands, tool, minimumVersion,
download: null | { version }, mayUseNetwork, targets }] }`.
`kind` is `languageServer`, `buildProvider`, `vcsProvider`, `debugAdapter`,
`agent` or `backend`. `id` is the language, build system, VCS, adapter or agent ID, `null` for
the backend; `installer` is `null` for a command no installer provides. With
`platform`, a download installer without an archive for it is left out of
`installers` and its commands have a `null` installer.
With `commandInstallers: 1`, an installer marked `buildProvider: true` adds
one consumer per packaged build system and command after launches and agents,
in installer ID, build system ID and declared command order. Each has
`kind: "buildProvider"`, the build system ID and a singleton `commands`.
Check each independently, even when its installer is unavailable. See
[the process environment boundary](application-boundary.md#commands-for-packaged-build-providers).
`plugins.commandInstallers.plan` accepts `{ manifest, installerID, target:
"managed" | "toolDefault", installDirectory?, platform? }` and returns `plan: {
installer, target, commands, tool, minimumVersion, mayUseNetwork,
timeoutMilliseconds, arguments, environment, commandDirectory, directoryProbes:
[{ arguments }], download }`. For a tool installer `download` is `null`. A
`managed` plan needs the absolute directory the host made and expands
`${installDirectory}` in it; `commandDirectory` is that directory or the
declared path below it, and `directoryProbes` is empty. A `toolDefault` plan
takes no `installDirectory`, has a `null` `commandDirectory` and lists the
probes. A download installer's plan needs `platform`, takes no
`installDirectory`, has empty `arguments`, `environment` and
`directoryProbes`, a `null` `commandDirectory`, and `download: { installer,
version, os, arch, url, sha256, archive, stripPrefix, cacheKey,
commandDirectory, mirrors? }` for the platform's archive. `cacheKey` is the
lowercase SHA-256 of the compact JSON `{installer, version, os, arch, url,
sha256, archive, stripPrefix}`, mirrors left out; `commandDirectory` is
relative to the extracted root. `plugins.commandInstallers.defaultDirectory` accepts `{ manifest,
installerID, outputs }`, one standard output per probe in plan order (`null`
for a probe that failed), and returns `directory`: the first probe output that
names an absolute directory, its first path-list entry for a `pathList` probe,
with `append` joined; `null` when none does. Paths follow the platform Core
runs on. Refusals are `plugin.commandInstaller.unknown`,
`plugin.commandInstaller.targetUndeclared`,
`plugin.commandInstaller.directoryInvalid`,
`plugin.commandInstaller.probeOutputsInvalid`,
`plugin.commandInstaller.platformInvalid` (an unsupported `platform`, or none
for a download plan) and `plugin.commandInstaller.unavailable` (no archive for
the platform); the golden cases are
`shared/plugins/contract/v1/fixtures/command-installers/command-installer-plans.json`.

The `plugins.managedRuntimes.*` commands implement
[Managed runtimes](../../shared/plugins/contract/v1/README.md#managed-runtimes).
`plan` accepts `{manifest, platform:{os,arch}}` and returns
`{status:"ok", plan:{resolve, dependencies:[{id,version,tool?,os,arch,url,
sha256,archive,stripPrefix,home,executable,cacheKey}]}}`. The resolver is
`{function,timeoutMilliseconds}`. No declaration produces an empty dependencies
array without a resolver. Targets are exact (`macos|windows|linux`,
`arm64|x86_64`); `cacheKey` is an opaque lowercase SHA-256 of the normalized
selected dependency identity, excluding plugin version. A host uses it as given.
Optional `plan.toolDownloads` contains matching user-installable choices in
(tool, id) order, with the same artifact fields, `vendor` and `release` labels
(defaulting to ID and version, outside `cacheKey`) and opaque `approval` bound to
the supplied manifest and selected artifact. `plan.toolDownloadReleases` lists
`{tool,release,downloads:[id]}` groups: tools by ID, release lines newest first
in natural order, downloads by case-insensitive vendor then ID. Passing `confirmedDownload:approval`
on a fresh plan request returns only `{dependencies:[],download}`, or
`plugin.managedRuntime.unavailable`. Also pass `observedVersion` after staging
for exact probe equality; mismatch or evidence without confirmation gives
`plugin.managedRuntime.invalidResolution`. These choices are not resolver IDs.
`decodeResolution` accepts `{manifest, platform:{os,arch}, result}` and returns
`{status:"ok", resolution:{runtimes:[{id,home,version}],missing:[id]}}` with
both arrays sorted by ID. The arrays must partition every declared ID exactly
once; homes are bounded absolute paths for the supplied OS. Neither command
performs I/O or decides tool-specific compatibility. Refusals are
`plugin.managedRuntime.unavailable` for unsupported targets or absent artifacts,
`plugin.managedRuntime.invalidResolution` for hook output, and standard
manifest errors for declarations. The inert shared fixture is
`rust/fixtures/plugins/managed-runtimes.json`.

Hosts run the approved packaged resolver before install/update publication and
again for missing-state repair. Hooks qualify external and staged homes; native
adapters own downloads, hashing, safe extraction, process locks, integrity and
atomic publication. A backend-resolved server launch may receive the host-added
read-only `runtimes: {<id>:{home,version}}` map, and a declared tool binding is
selected only for that plugin's server session. This does not change project
toolchains or add an arbitrary absolute executable kind.

`plugins.contentProviders.decode` accepts `{ result }`, the value a plugin
function returned for a document of its content scheme, and returns
`{ content }`. `result` is a string, or an object whose only member is
`content: string`; anything else is `invalid_request`, and so is text of more
than 1 MiB (1,048,576 UTF-8 bytes). The host opens `content` as a read-only
document and never interprets it.

`plugins.searchProviders.decode` accepts `{ query, limit?, result }`, validates
the plugin search provider's `{ items }` reply (at most 100 items, safe
workspace-relative `file` targets or same-plugin `function` targets with up to
16 KiB opaque `data`), deduplicates by `id`, computes `matchingDegree` and UTF-16
`nameMatchRanges` against `query` with the shared Search Everywhere matcher
(retaining provider semantic hits at degree `1`), stable-sorts highest degree
first, and truncates to `limit` (1–100, default 50). Malformed shapes, unsafe
paths, control characters, and out-of-range limits fail with `invalid_request`
(fixture `rust/fixtures/search/plugin-search-providers-v1.json`).

A `debugAdapterID` selects a `debugAdapters[]` entry with an adapter process
or a `tcpLanguageServer` transport (naming it together with another selector is
the same `invalid_request` failure); the plan adds `debugAdapter: { id,
providerID, displayName, adapterID, requests, selectors, configurationTypes,
transport, endpoint?, disabledCapabilities }`. An adapter that starts on the
selected runtime is refused with `plugin.launch.unavailable`. A
`tcpLanguageServer` adapter has no process of its own: its plan is the launch
plan of the plugin language server that `endpoint.languageID` names, so the
host starts that server as for editing, then sends `workspace/executeCommand`
with `endpoint.command` and connects to the loopback port the server answers
with (an integer or a numeric string from 1 to 65535). When that server's
launch is resolved by the plugin backend, the plan names
only `launch: { kind: "backend", function, timeoutMilliseconds }` with empty
`requiredDirectories` and no `resolveParams`: the server's own session asks
the backend with the directories of its start, so resolving the adapter needs
no `workspaceStateDirectory`, `logDirectory` or `temporaryDirectory`. Core validates every declared
`transport`, but a host starts only the transports it implements and refuses
the others before starting the process, with `plugin.launch.unsupportedTransport`.

`debug.adapters.readAnnouncement` accepts exactly `{ endpoint, stream, line }`:
the plan's `debugAdapter.endpoint` of a `tcpAnnounced` adapter (`stream`,
`prefix`, `value`), the stream one line of the adapter's output came from
(`stdout` or `stderr`), and that line without its line break. A line on another
stream, or without the prefix, returns `{ status: "none" }`. Otherwise the line
is the announcement: the rest after the prefix's first occurrence, without
surrounding whitespace, returns `{ status: "announced", host, port }` when it is
a port from 1 to 65535 in decimal digits (`value: "port"`, host `127.0.0.1`) or
`host:port` / `[ipv6]:port` with a loopback host (`value: "hostPort"`; host as
written, without brackets). It returns `{ status: "invalid", reason:
"malformed" }` for any other text and `{ status: "invalid", reason:
"notLoopback" }` for a well-formed host that is not `localhost`, 127.0.0.0/8 or
`::1`. An endpoint that is not a valid `tcpAnnounced` endpoint, an unknown
stream or field fails with `invalid_request`. The host feeds the declared
stream to this command from the transport's `discoverEndpoint` effect until an
answer other than `none`, then reports `endpointResolved` for `announced` or
fails with `invalidEndpoint`; the discovery deadline bounds the wait. Cases
live in `rust/fixtures/debug/adapter-announcements-v1.json`.

`debug.adapters.startArguments` accepts `{ manifest, adapterID, request:
"launch" | "attach", facts: { registration: { generation, currentGeneration },
runtimeSelection?, target: { kind, path?, processID?, workingDirectory?,
executable?, host?, port?, pathMappings? } }, configuration? }`
and returns `{ status: "ok", arguments, connection? }`: the request's configured
`arguments` with each `targetBindings` name filled from the target unless the
configuration already sets it. `configuration` is a plugin backend's own DAP
arguments from `lithe/host/debug/start`, as `debug.decodeBackendConfiguration`
returned them; each of its keys replaces the argument of the same name, so the
host sends `arguments` to the adapter unchanged. A `noDebug` or `__` key there is
refused with `plugin.debug.invalidStart` and `field: "configuration.<key>"`. `program` is filled from `target.path`; from the directory
containing `target.path` when the configuration binds it to `target.directory`
(an adapter such as Delve that builds a package; a path without a directory is
`debug.target.invalid` with `field: "target.path"`); or from
`target.executable` (an absolute path the host found) when the configuration
binds it to `target.executable`. `cwd` is filled from `target.workingDirectory`,
or from the directory containing `target.path` when the configuration binds it
to `target.directory`. Each `adapterArguments` path is filled the
same way, from `target.path`, the directory containing it (`target.directory`)
or `target.workingDirectory`, after `env`, so `env.<variable>` adds a variable
to the bound environment and leaves one the target sets; a target without the
fact a `cwd` or `adapterArguments` binding reads is
`debug.target.invalid` with `field: "target.path"` or
`"target.workingDirectory"`. Refusals use the `rejected` shape with
`debug.provider.stale`, `debug.request.unsupported`, `debug.runtime.stale`, or
`debug.target.invalid`.

A target of `kind: "connection"` attaches to a debuggee on a host and port:
`host` is a DNS name or IP literal, `port` is 1–65535, and `pathMappings` is up
to 16 `{ local, remote }` source-root pairs whose `local` is an absolute path on
the host's platform. It is accepted only for `attach` and only by an adapter
whose attach configuration declares a `connection` binding; the binding names
the argument paths that receive each fact, so Core writes `hostName`,
`connect.host`, or a joined `host:port` string as that adapter reads it. A bad
`host`, `port`, or `pathMappings` entry is `debug.target.invalid` with the field
`target.host`, `target.port`, or `target.pathMappings`; so is
`pathMappings` sent to an adapter that declares no mapping argument, and a
`connection` target for a `launch` or an adapter without the binding
(`target.kind`). The response then carries `connection: { host, port, remote }`.
`remote` is `false` only for `localhost`, `127.0.0.0/8`, and `::1` read from the
text; every other host is `true`, including `0.0.0.0` and `::ffff:127.0.0.1`.
Core does not resolve names and opens no socket; the host asks the user before it
connects to a `remote` endpoint and does not remember the answer by default. The
launch plan's `debugAdapter.remoteAttach` is `{ pathMappings, maxPathMappings }`
for an adapter that takes a connection and `null` otherwise. The mappings reach
the adapter in the shape its binding declares (`objects`, `first`, `dictionary`,
or `pairs`); a shape that cannot hold them all (`first` takes one, a
`dictionary` takes each root once on its keyed side) refuses the target with
`target.pathMappings` instead of dropping some.

`debug.adapters.executablePlan` accepts `{ manifest, adapterID, settings?,
projectSettings?, workspace?, targetPath? }` and returns `{ status: "ok",
plan }`. `plan` is `null` when the adapter's launch configuration declares no
`executable` lookup; otherwise `{ setting, configured, candidates }`.
`configured` is `{ path, source }` when the lookup's `file` setting has a
non-empty effective value (`source` being `project`, `global`, or `default`)
and `null` otherwise. `candidates` are the absolute paths to try in order,
expanded from `workspace` and `targetPath`; a candidate that needs a variable
the host did not send is left out. Core never touches the file system: the host
checks `configured` first, and a configured path that is not a runnable file is
an error, not a reason to try the candidates.

`plugins.declarative.resolveSettings` accepts
`{ manifest, settings?, projectSettings? }` and returns `settings`: one
`{ id, value, source }` per declared setting, `source` being `project`,
`global`, or `default`. `plugins.declarative.workspaceConfiguration` accepts
the same payload plus a required `languageID` and returns `configuration`,
the expanded object, or `null` when that server declares none; a language
without a server of the plugin is refused with `plugin.launch.unavailable`.
Hosts never merge layers themselves.

`plugins.declarative.settingsState` accepts
`{ manifest, globalDocument?: string|null, projectDocument?: string|null,
  owner?: { pluginID, version }, language?: string,
  localizations?: { [path]: string } }`.
Send each complete captured UTF-8 document; null or omission means a missing
file. An existing empty, malformed, oversized, or duplicate-key document is an
error, not an empty layer. Native adapters must reject undecodable bytes rather
than replacing them before JSON transport. Storage remains
`{ pluginID: { settingID: value } }`, including dormant values.

For an installed package, pass its captured registration as `owner`. Core
rejects a mismatched manifest ID or version with `plugin.settings.ownerChanged`
before returning editable sources or catalog metadata. This binds native package
identity; it neither enables capabilities nor grants process execution.

`language` is the interface language as a tag such as `zh-Hans` or `en`; send
it to show the plugin's own translation of its setting text (the
`l10n/<language>.json` files of the plugin contract). Without it the state is
not translated and `localization` is null. `localizations` holds the complete
UTF-8 text of each candidate file the native adapter found in the installed
package, keyed by the package-relative path from `localization.candidates`; a
missing file is left out, and `{}` means none exists. A first call with
`language` and without `localizations` returns the candidates to read, the same
way the first call without documents returns `storage`; both reads can be
answered in the second call. Native adapters read only these paths, only from
the installed package, and never write there.

Success returns `{ status: "ok", state }`. The state contains:

- `localization`: null without `language`; otherwise `{ language, candidates,
  maximumBytes: 1048576, readRequired: bool, applied: string|null,
  rejected: [{ path, error: { code, message, field? } }] }`. `candidates` are
  `l10n/<tag>.json` for the tag and each shorter prefix, most specific first
  (`zh-Hans-CN` gives `zh-Hans-CN`, `zh-Hans`, `zh`). `readRequired` is true
  until `localizations` is sent. Core checks every supplied file, applies the
  first candidate that passes every check and names it in `applied`; a valid
  file after it is not used. Every file that fails a check, before or after
  the applied one, is listed in `rejected` with code
  `plugin.settings.invalidLocalization` and the `field` of its first problem
  (absent when the problem is the file as a whole). A refused file is never
  partly applied, and text a file leaves out stays as written in the manifest. Hosts
  should log rejections for the plugin's author; the page still shows.
- `pluginID`, `actions`, and `rows` in validated declaration order. Each row has
  `declaration`, normalized `scope` and `effect`, `global` and `effective`
  `{ id, value, source }`, and `globalStored`/`projectStored` flags. `global` is
  the value without project overrides; `effective` uses the existing resolver.
- `metadata`: `{ displayName, version, vendor }` from the validated manifest,
  for installed-plugin presentation without reinterpreting the manifest in a host.
- `sections`: `{ title, rows: number[], actions: number[] }[]`, ordered by
  the manifest's section title (the empty heading first), so a translation
  changes only the shown `title`. References are zero-based indices
  into `rows` and `actions`; declaration order is retained within each section.
- `region`: present when the plugin placed a settings region on its own
  Settings tab: `{ id, keywords, view?, nativeView? }`. `keywords` are the manifest
  keywords followed by the translated ones that differ, so both languages
  find the page. `view` is `{ function }`; the host calls it and draws each
  result through `plugins.ui.applyResult`. Each entry of `pages` carries the
  region placed on that page in the same shape. Instead of `view`, a region
  can carry `nativeView: { library, sha256, maxPending?, dependencies? }` unchanged. It is not a patch target.
- `editors`: `{ global, project }`, each an array in exactly `rows` order.
  Every entry contains `value`, `resetValue`, `source`, `editable`, `overridden`
  and `invalidStored`, plus `input`/`resetInput` native-control projections.
  These use `text` for integer/string/path fields, `on` for booleans, `selected`
  for enum option index, or `checks` in multi-select option order. Core supplies the scope-specific value, inheritance after
  reset, edit permission and invalid stored-value indication. Global-only rows
  remain visible but read-only in the project projection. Hosts select a scope
  and render this projection; they do not recompute grouping or inheritance.
- `settings` and `projectSettings`: raw stored values for declared IDs only.
  Pass these to launch planners. Do not replace them with effective values:
  executable planning must still reject an explicitly invalid stored path.
- `storage`: `{ globalRelativePath: "plugin-settings.json",
  projectRelativePath: ".lithe/plugin-settings.json", maximumBytes: 1048576,
  readRequired: bool }`. `readRequired` is false when the plugin has no setting
  declarations; no preference document is then needed for that plugin.
  Resolve these under the native application-preference and workspace roots.
  A first call with missing documents provides this bounded read plan; publish
  UI state only after the actual reads and the second checked projection.

`plugins.declarative.editSettings` accepts
`{ manifest, scope: "global"|"project", document?: string|null,
  edits: [{ id, value, text?: string|null }] }`. The batch has 1–32 unique declared IDs.
Null removes only that layer's override. Other values must satisfy the current
setting declaration; a global-only setting cannot be edited in project scope.
All edits are validated before any replacement is returned.

Native text fields may supply `text` with `value: null`. Core parses trimmed
signed decimal integer text for an integer declaration; other kinds receive a
string and still pass the ordinary declaration validator. A non-null `value`
and `text` cannot be combined. In this mode null is a transport placeholder,
not a reset; without `text`, `value: null` keeps its existing reset meaning.
Malformed integer text, overflow, range violations and unsupported shapes reject
all edits. Editor text is bounded by the document byte limit. Hosts must not
validate or clamp declaration limits in a second implementation.

Success returns `{ status: "ok", edit: { document: string, delete: bool,
changed: bool, effects: string[] } }`. `document` is complete UTF-8 JSON text.
Unrelated plugin groups and dormant settings survive; an emptied edited group
is removed. `delete` says the owned document is empty. `changed` compares stored
values; a semantic no-op returns the captured text unchanged. `effects` lists
only actually changed settings' declared effects, unique and alphabetically
ordered. The source and result must each fit the storage byte limit.

The native owner still confirms the scope, checks captured bytes and
cancellation, preserves native permissions, publishes or deletes the owned
file, and rereads that same source. A project switch cannot retarget a save.
Only after publication may the host apply the declared effects. Core performs
no file I/O, starts no process, and grants no plugin capability through these
commands. They do not alter the plugin/SDK protocol or justify advertising
`settings: 2` before its complete UI and effects are implemented.

Invalid documents use `plugin.settings.invalidDocument`; invalid batches,
values, or edit scopes use `plugin.settings.invalidEdit`, with a safe `field`.
Malformed envelopes use `invalid_request`, as do a `language` that is not a
tag, `localizations` without `language`, and a `localizations` path that is
not one of the candidates. Manifest failures retain existing
rejection codes. Rejection never includes partial replacement text. Rust and
desktop consumers share `rust/fixtures/plugins/settings-documents.json`.

`plugins.installed.select` accepts
`{ entries: [{ pluginID, version, enabled, pluginExtensions? }],
includeDisabled?: bool }`, with at most 4096 native records. It returns
`{ selected: number[], rejected: [{ index, code }], unmetDependencies:
[{ index, code, point, version, providerID, providerName, message }],
maximumEntries: 4096 }`.
Indices refer to the supplied native array; paths stay in the host. Core reuses
its existing three-component `PluginVersion` comparator (numeric u32 components)
and returns one newest valid version per opaque native identity, ordered by ID.
Equal numeric versions retain the first input record; an exact duplicate version
is rejected rather than replacing that record. Enablement filters only after the
newest version is chosen, so a disabled newer version cannot revive an older one.
`includeDisabled: true` is for settings/inventory, not permission to execute.
`pluginExtensions` is the section `plugins.installed.contributions` reports for
the same package. An enabled plugin that extends an
[extension point](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/shared/plugins/contract/v1/README.md#extension-points)
no other enabled plugin offers in that version is not selected, unless
`includeDisabled` lists it, and `unmetDependencies` says why, naming the plugin's
record by `index`. `code` is `plugin.dependency.missing`, `disabled`,
`versionMismatch` or `blocked` (the plugin that offers the point lacks a
dependency itself). Only the newest version of each plugin offers points. The
host starts nothing of such a plugin and shows the user `providerName`. A record
without `pluginExtensions` depends on nothing and offers nothing.
Invalid identity/version records and later exact duplicates use
`plugin.installed.invalidIdentity`, `plugin.installed.invalidVersion`, and
`plugin.installed.duplicateVersion` indexed diagnostics. Healthy selections remain
available; the native owner must report diagnostics and must not abandon a
successfully started session merely because other plugins failed discovery.
This is metadata selection, not manifest validation, approval or admission.
Shared cases are in `rust/fixtures/plugins/installed-versions.json`.

`plugins.installed.lifecycle` accepts `{ installed: [{ pluginID, version,
languageServers? }], choices?: [{ pluginID, enabled }], action?: { kind,
pluginID } }`, with at most 4096 installed versions and 4096 choices.
`installed` lists every installed version and `choices` every enablement choice
the user made; an empty ID or version, a repeated version or a second choice for
one plugin is `invalid_request`. `languageServers` is the `languageID` of every
language server the version's manifest declares, at most 256 non-empty IDs of at
most 256 bytes, none listed twice, or `invalid_request`. `kind` is `confirmInstall`, `enable`, `disable` or
`uninstall`. It returns `{ plugins: [{ pluginID, enabled }], changed, steps,
rejection? }`. `plugins` lists every installed plugin once, ordered by ID, with
its enablement once the steps ran; an uninstalled plugin is left out.
Enablement is per plugin, not per version, and a plugin without a choice is
disabled. One enabled plugin serves a language: a plugin whose choice enables it
is still reported disabled when a plugin before it by ID is enabled and serves
one of its languages. A plugin serves the languages of its newest installed
version, compared as `major.minor.patch`; a version that is not one ranks below
every one that is. A choice for a plugin that is not installed is kept for a later
installation. `changed` says the steps change the choice for the action's
plugin. An action on a plugin with no installed version returns
`rejection: "plugin.lifecycle.notInstalled"`, no steps and the unchanged
`plugins`.

`steps` are what the host does on the action's plugin, in order:
`{ kind: "recordChoice", enabled }` records the choice, `{ kind: "forgetChoice" }`
drops it, `{ kind: "stopPrograms" }` stops the plugin's language server and
backend and returns once they ended or gave up, `{ kind: "removeVersion",
version }` removes one installed version and then forgets that version's
approval record (the record stays when the removal failed), and
`{ kind: "removeState" }` removes the state directory the plugin's programs
wrote. `{ kind: "displacePlugin", pluginID, languageIDs }` is the one step on
another plugin: the host records the choice `enabled: false` for `pluginID`, then
stops its programs, and tells the user it turned that plugin off because the
action's plugin serves `languageIDs` too. A failed step does not stop the steps after it; the host reports every
failure. `confirmInstall` records `enabled: true` only when the plugin has no
choice, so a plugin disabled before an update stays disabled. `enable` records
`true` unless already chosen. `disable` records `false` unless already chosen
and then stops the programs, so nothing starts the plugin again while it stops.
An `enable` or `confirmInstall` that leaves the plugin enabled ends with one
`displacePlugin` for every other plugin, in ID order, whose choice enables it
and which serves one of the same languages, naming the shared languages; this is
what settles two plugins that choices made before the rule both enable. A
`disable` displaces nothing, so the other plugin's choice can take over.
`uninstall` stops the programs, removes every installed version in version text
order, forgets the choice if there is one and removes the state, so a later
installation starts as a first one. Shared cases are in
`rust/fixtures/plugins/installed-lifecycle.json`.

`plugins.nativeExecution.resolve` is a pure host command, not a plugin API. It
decides where the library behind one native surface runs and accepts
`{ manifest, surface: { kind, id }, isolable, trial?, preferences?: { plugin?,
default? }, crashes? }`. `kind` is `toolWindow`, `terminalProvider` (its sessions
and its settings page) or `settingRegion`, and `id` the identifier the manifest
declares.
`isolable` lists the kinds this host can run in a helper process on this
platform, `[]` for none. A preference is `auto`, `inProcess` or `isolated`. The
manifest only says which surfaces share a library, never which mode the plugin
wants, so a plugin cannot ask to be isolated less. `crashes` lists the crashes of
the host that happened in this plugin's native code, in any order, as
`{ version, atMs }`: the plugin version that ran and the Unix time in
milliseconds.

It returns `{ status: "ok", execution: { mode, reason } }` with `mode`
`inProcess`, `isolated` or `paused`. The first of these that applies decides, and
`reason` names it:

1. `pluginPreference`: the user's choice for the plugin, unless it is `auto`;
2. `defaultPreference`: the user's choice for plugins without one, unless it is
   `auto`. A plugin whose own choice is `auto` skips it;
3. `trial`: `trial` lists the kind of a surface that loads the library, so it is
   isolated;
4. `automatic`: libraries loaded by a `terminalProvider` run isolated whenever
   `isolable` includes `terminalProvider`; other libraries run in the host's
   process.

A library that would run in the host's process by this order is kept out of it
when the installed version crashed the host repeatedly, which is twice within
seven days; `reason` is then `repeatedCrashes`. The library runs isolated when
the surface's kind is in `isolable`, and otherwise the surface is `paused`: the
host loads nothing for it and tells the user why. This outranks a choice of
`inProcess`, which the user made before the plugin crashed, but never a wish to
isolate. It does not end by itself, because a library that is kept out cannot
show that it got better. It ends with another version of the plugin, whose
crashes are counted anew, or when the host drops the recorded crashes because the
user allows the plugin again.

The mode belongs to the library. Surfaces of the manifest that pin the same
digest, as their library or as a dependency, directly or through a third surface,
all get one answer, so a library that is isolated for one of them is never mapped
into the host by another. After repeated crashes they can differ in whether they
are isolated or paused; neither maps the library into the host.

A mode that cannot be honoured is never replaced by the other one. An isolated
library whose surface kind is not in `isolable` returns
`{ status: "rejected", error: { code: "plugin.host.unavailable", field:
"surface", message } }`, and a surface the manifest does not declare
`plugin.host.permissionDenied`. The host loads nothing then and tells the user
why. The answer is not a grant: the host still checks identity, signature,
permissions and consent, and asks again before every load.

`plugins.nativeExecution.options` tells a host what to offer the user for a whole
plugin. It accepts `{ manifest, isolable, trial?, default?, crashes? }` with the
meanings above and returns `{ status: "ok", options: { modes, automatic?,
crashesRepeatedly? } }`. `modes` is `[]` for a
plugin without a native surface, `["inProcess"]` when at least one of its surfaces
cannot run in a helper process here, and otherwise `["inProcess", "isolated"]`. A
host offers a choice only for two modes (or when `default` requires isolation for
an in-process-only plugin so the user can still override it). `automatic` is the
mode a plugin without a per-plugin choice gets across every library of the
plugin, `paused` included, taking `default`, `trial`, and `crashes` into account;
it is absent when they differ or there is none. `crashesRepeatedly` is `true`
when the installed version crashed the host repeatedly, and absent otherwise.
Shared cases for both commands are in `rust/fixtures/plugins/native-execution.json`.

`plugins.installed.contributions` accepts `{ plugins: [{ pluginID, manifest }] }`,
with at most 4096 plugins. `pluginID` is the installed identity the host keys
the package by and must not be empty; `manifest` is the package's `plugin.json`,
or `null` when the host could not read it. Either violation, or a malformed
payload, is `invalid_request`. Core validates each manifest as
`plugins.declarative.validate` does, without host capabilities, and returns
`{ plugins, toolWindows, toolCommands, agentPlugins, summaries, rejected }`.
A manifest that fails validation is listed in `rejected` as `{ index, error }`
with the usual `plugin.*` rejection and contributes nothing else; a `null`
manifest is not rejected, because the host already reported the read. Neither
affects the other plugins. Empty lists and absent optional values are left out.

`plugins[i]` answers request entry `i` in request order:
`{ pluginID, languages?, searchLanguages?, buildSystems?, debugAdapters?,
vcsProviders?, outputLinkMatchers?, terminalProviders?, functions?, pluginExtensions?, identity?, hasBackend?,
activationEvents?, languageServers?, requiresTools?, toolchainProviderIDs?,
hasManagedRuntimes?, agentTools? }`.

- `terminalProviders[]` in manifest order contains `{id,title,nativeView,candidates}`.
  Each variant becomes one exact `terminal.resolveProvider` input row, with its ID
  as `variantID` and the provider and installed IDs as `providerID` and `pluginID`.
  A provider manifest whose ID differs from the installed key is rejected at `id`.
- `pluginExtensions` is the declared section, which the host passes to
  `plugins.installed.select`.
- Only validated manifests have `identity: { id, displayName, version }`. The
  installed `pluginID` is still the host's key, even for rejected entries.
  `hasBackend` and `hasManagedRuntimes` are true only for present, non-null
  declarations. `activationEvents`, `requiresTools` and `toolchainProviderIDs`
  list the validated events, tool names and provider IDs. `languageServers[]`
  is `{ languageID, backendLaunch }` in server order; only a backend launch
  needs host resolution. `agentTools` maps each declared agent ID to its tool.

- `languages[]` is `{ id, fileExtensions?, fileNames?, configuration?, grammar:
  { path, maxBytes, required }, requiresFirstLineMatch? }`. `grammar` is the
  file the host reads and passes to `plugins.declarative.decodeGrammar`: the
  declared grammar (`maxBytes` 16 MiB, `required: true`), or else the optional
  standalone metadata `grammars/<id>.first-line.json` (4096 bytes, `required:
  false`, a missing file is not an error). `requiresFirstLineMatch: true` marks a
  language that names no file extension or file name, so it matches nothing
  unless the decoded file yields a first-line pattern.
- `searchLanguages[]` is `{ languageId, fileExtensions, fileNames }`, one per
  language server and the language it serves, in server order, with project
  file names appended to `fileNames`: the `languageSources` of `workspace.search`.
- `buildSystems[]` is `{ id, displayName, outermost?, provider?, tasks?, runs?,
  entrypointRuns?, test?, dependencies?, markers, options?, packagedProvider? }`.
  `markers` lists the validated detection markers; `packagedProvider` is true
  only for a provider with its own packaged launch. `options[]` is
  `{ id, displayName, description?, kind, choices?, toolbarIcon? }` in declaration
  order. Choices are `{ value, title }` (title defaults to value); only a boolean
  toolbar option with a package icon receives `toolbarIcon`. A task is `{ id, displayName,
  description?, group, category?, scopes?, targetTags?, requiresUserArguments?,
  fromModel?, source? }`, with `source` left out for a command task. Only provider
  runs are listed: an `entrypoints` run is in `entrypointRuns` with `execution:
  "application"`, a `fromTargets` run is in `runs` with its `tags`, and either is
  `{ id, name?, execution?, tags?, debugAdapter?, debugConfigurationType? }`.
  `test` is `{ scopes, filters?, targetTags?, source?, discovery?,
  discoveryCommand? }`, where `discovery` is true for provider or command
  discovery. `dependencies` is `{ scopes, source }` with `source` `command` or
  `provider`, present only when a scope is declared.
- `debugAdapters[]` is `{ id, displayName, adapterID, transport, requests,
  launchKind?, configurationTypes?, endpoint?, acceptsConnection?, features?,
  defaults? }`. `adapterID` defaults to `id` and `requests` to `["launch"]`.
  `launchKind` is the adapter process's `launch.kind`, absent for
  `tcpLanguageServer`, which alone carries `endpoint: { languageID, command }`.
  `acceptsConnection` says the attach configuration binds a remote host and port.
- `vcsProviders[]` is `{ id, displayName }`; `outputLinkMatchers[]` are the
  declared matchers; `functions` is `pluginFunctions` with `exports` and `calls`
  always present.

`toolWindows[]` is `{ pluginIndex, pluginID, pluginName, id, title, placement,
order, text?, web?, view?, nativeView?, processView?, header?, icon? }` and `toolCommands[]` is `{ pluginIndex,
pluginID, id, title, order, placements, toolWindowID?, windowID? }`; both are ordered by
plugin ID, then `order`, then ID. `web` is the entry document, `view` the view
function and `icon` the declared icon. `nativeView` retains the manifest
object `{ library, sha256, maxPending?, dependencies? }` and `processView` the
manifest object `{ function, protocol }`; these five bodies are mutually exclusive.
Only a `processView` tool window can project `header: "plugin"`, requesting
that the host omit the redundant title row. Absence means host-drawn.
`windows[]`, absent when no plugin declares one, lists the application windows
ordered by plugin ID, then ID, as `{ pluginIndex, pluginID, pluginName, id, title,
processView, size?, minimumSize? }`. `commitActions[]`, absent when no plugin
declares one, is ordered by plugin ID, then order, then ID, as `{ pluginIndex,
pluginID, pluginName, id, title, function, order, icon?, needsStagedChanges? }`.
`agentPlugins[]` lists, ordered by plugin
ID, each plugin that declares agents or holds `agents.usage.read` as
`{ pluginIndex, pluginID, displayName, agents, permissions?, sessionRoots?,
icons? }`: agent IDs in declaration order, session roots as written and listed
once, and each agent icon that names a package file, by agent ID. `summaries[]`
has one entry per request entry for the Installed tab, ordered by name
compared after lowercasing, then by plugin ID, where a plugin without a valid
manifest is named by its ID: `{ pluginIndex, pluginID, name?, vendor?,
permissions?, settings?, capabilities?, interfaces? }`. `settings` counts settings and
setting actions. `interfaces` names the ways the plugin draws its own interface,
each once and in this order: `nativeView` when a tool window, a settings region
or a terminal provider has a native library body, `processView` when a tool
window has a body its own process draws or an application window is declared,
`web` when a tool window has a page, and `view` when a tool window or a settings region has a plugin view. Text
windows, keyword-only regions and commands add nothing to it. `capabilities[]` is `{ kind, id, title, extensions?, commands?,
packaged?, tasks?, description? }` in this order: each `language` with its
`extensions`; each `languageServer`, titled by its language's display name,
with `commands` for a `systemCommand` launch and `packaged: true` otherwise;
each execution provider's `run` and `test`; each `buildSystem` with its `tasks`
count, followed by its `run` when it declares runs and its `test` when it
declares one; each `debugger`; each `projectTemplate` with its `description`;
each `terminalProvider`; each `toolWindow`; each `command`; each `commitAction`; each `versionControl` provider; each `agent`.
Shared cases are in `rust/fixtures/plugins/installed-contributions.json`.

`languages.matchFirstLine` accepts `{firstLine, candidates:[{languageID,
firstLineMatch}]}` and returns `{languageID}`, with `null` for no match. The
host calls it after existing explicit, file-name and extension associations
fail for a dotless basename. Send only the complete first decoded line minus
its terminator. Empty input, CR, LF, NUL and lines over 1024 UTF-8 bytes produce
no match. Never send a truncated prefix. Supply the enabled declarations in
registry precedence order, in batches of up to 64, stopping on the first match.
The result preserves the winning ID unchanged. A malformed batch, language ID
or pattern is an `invalid_request`. Core retains only bounded compiled
declarations and performs no I/O. See the shared
[ABI fixture](../fixtures/plugins/first-line-match-v1.json) and the [first-line pattern
contract](../../shared/plugins/contract/v1/README.md#first-line-matching).

`plugins.declarative.decodeGrammar` accepts `{ manifest, languageID, grammar }`,
where `grammar` is the text the host read from the language's `grammar.path`
inside the installed package, and returns `language: { id, fileExtensions,
fileNames, grammar: { kind, scopeName, source, firstLineMatch? }, configuration }`.
The editor registers the validated `textmate` JSON `source` byte for byte under
`scopeName`.
When present, `grammar.firstLineMatch` holds validated optional root-level
metadata for `languages.matchFirstLine`. For a language without an explicit
`grammar.path`, the host can instead pass the text from
`grammars/<language-id>.first-line.json` as `grammar`. Core returns a valid hint
as `language.firstLineMatch`, with `language.grammar` set to `null` so the editor
uses its existing grammar. Unsupported or malformed hints are omitted. A
standalone file with invalid JSON or above its size limit is rejected as
`plugin.grammar.invalid`.
Hosts run plugin grammars only off the editor UI thread,
with bounded backtracking and a time budget per line. A grammar Core
refuses is `plugin.grammar.invalid` with the failing `field`; a language
without static editor resources is `plugin.grammar.unavailable`. Configuration-only
languages return `grammar:null` and require no file read. Core reads no files.

`plugins.hostApi.describe` accepts `{}` and returns `{methods:[{method,service,grant,coreServed}]}`.
`grant` is null for implicit methods, a service name for legacy aggregate grants, or the
exact method for individual grants. `coreServed` identifies methods dispatched inside
Core rather than by a native handler. The host admits a requested grant only when all of
its non-Core methods have registered handlers.

`plugins.hostApi.authorize` accepts `{method,service,grants}` and returns `{allowed:true}`
or `{allowed:false,code}`. It uses Core's method catalog and capability rules; unknown or
mismatched methods return `plugin.host.unavailable`, and missing grants return
`plugin.host.permissionDenied`. This decision does not replace negotiated-version,
parameter, current-session, workspace-context, or resource-ownership checks. Hosts must
deny access if the Core call fails.
Shared cases are in `rust/fixtures/plugins/host-api-v1.json`.

`plugins.newItems.decode` takes `{ kind, result }` for a [New menu entry](../../shared/plugins/contract/v1/README.md#new-files-and-directories).
It returns `{ status: "ok", result }` for a portable path and content matching the declared kind,
or for a validation message. It returns `{ status: "rejected", error }` with
`plugin.ui.invalidNewItem` for an invalid proposal. The command performs no I/O.

`plugins.commitActions.decode` takes `{ result }`, what the function of a
[commit action](../../shared/plugins/contract/v1/README.md#staged-changes-and-commit-actions)
returned, and answers `{ status: "ok", result: { message?, token? } }`. The
message has `\n` line ends and no blank lines around it. An unknown member, a
blank or oversized message, control characters and a malformed or stray token
are `{ status: "rejected", error }` with `plugin.ui.invalidCommitResult`.

`plugins.editorActions.decode` accepts `{version,kind:"registration",value}` or
`{version,kind:"actions",value,text}` and returns `{registration}` or `{actions}`.
`version` is required; this Core accepts `0` and rejects any other request
version. Core validates literal selectors, one-based UTF-16 ranges and bounded opaque
function bindings. For `kind: "actions"` the request must carry the host's
`icons` and `sourceBytes`, which bound the icon names and the document size;
an action may carry `alternatives` that use the same icons.
`{version,kind:"invokeResult",value}` needs no `icons` or `sourceBytes` and returns `{}` or
`{reveal:{locations}}` for a clicked action. Hosts enforce
permission, live document versions and session ownership; HTTP/SQL business
semantics stay with plugins. See the plugin contract's independent editor
actions section.

`plugins.editorProviders.decode` accepts `{kind:"registration",value,types}`
(the provider types the host routes) and returns `{registration}` with
lowercased literal selectors and Core's per-type `budgetMs`; a type outside
`types` is `not_supported` with details `providers.<type>`. It also accepts
`{kind:"result",type,value,legend?,colorLegend?}` (one provider function's
result; semantic tokens need the registered token legend and color decorations
need the registered color legend) and returns `{result}` normalized to
`{locations}`, `{contents,range?}`, `{isIncomplete,items}`, `{lenses}`,
`{ranges}`, `{data}`, `{decorations}` or `{links}`. Hosts own calls, budgets,
stale-version drops and the merge after language-server answers; see the
plugin contract's editor language-feature providers section. The definition
merge is Core's too: `{kind:"mergeDefinitions",value:{documentUri,position,server,plugin}}`
takes the language server's and the plugins' validated `Location[]` and returns
the indices each side keeps as `{server,plugin}`. The server's answer comes
first; a plugin location equal to one already kept is dropped, and a server
location that covers the requested position itself (the caret already sits on
the declaration) yields when a plugin answered. Color decorations also merge
in Core: `{kind:"mergeColorDecorations",value:{sources:[{sourceId,colorLegend,value}]}}`
validates each source's light/dark color legend and non-overlapping, single-line
UTF-16 ranges, sorts sources by `sourceId`, and clips later ranges where an
earlier source already covers a position. The ordered result is
`{decorations:[{sourceId,colorId,light,dark,range}]}`.

`toolchains.instantiateLaunch` accepts `{ registry, tool, executable, home?,
entry?, runtimeArguments, arguments }` and returns `{ status: "ok", launch:
{ executable, arguments, versionArguments } }`. See
[Launching a tool definition](../../shared/plugins/contract/v1/toolchains/README.md#launching-a-tool-definition).

`toolchains.executableLayoutHome` accepts `{ executable, layouts, platform,
caseSensitive }` and returns `{ home }`. `layouts` are a tool definition's
declared executable positions, `{ path, platforms? }`, where `path` is a
bounded `/`-separated relative path without traversal and an empty or absent
`platforms` means every platform. `platform` is `macos`, `linux` or `windows`
and decides the separators and the drive and share roots of `executable`;
`caseSensitive` decides whether the layout text and the executable's own text
compare exactly. The answer is the first layout of that platform whose
`/<path>` ends the normalized executable, as `/`-separated text that keeps the
executable's own case, so a host can observe and store it; a filesystem root (a
drive such as `C:/` or a UNC share such as `//server/share/`) that is the whole
home keeps its root separator. `home` is `null` when no declared layout places
the executable inside an installation, when the executable is not an absolute
path Core can normalize, or when a layout's path is not a bounded relative path.
A request carries at most 8 layouts and a layout path of at most 256 bytes, and
an executable of at most 4096 bytes; an empty executable, more layouts, a longer
layout path, an unknown platform, an unknown field or a wrong type return
`invalid_request`, while an executable longer than 4096 bytes answers `home:
null`. That path is what a host observed rather than declared, so one path Core
cannot read must not fail the other tools the host loads. Core performs no IO.
The shared fixture is
`rust/fixtures/toolchains/executable-layout-home-v1.json`.

`run.decodeApplication` accepts `{ manifest, type, workspaceRoot,
temporaryDirectory?, operation, result }`. The host binds `type` to a top-level
`runConfigurationTypes` declaration in a live package and calls only its
declared function with that workspace's context. For `operation: "targets"`
Core checks a `targets` list and returns `{ status: "ok", targets }`. For
`operation: "launch"` Core combines the declaration's fixed tool with
`arguments` and optional `temporaryFiles`, using the same validation and
substitution as `run.decodeStart`. The success shape is `{ status: "ok", start }`.
The host appends the user's program arguments unchanged and applies the
working directory and environment from the trusted `build.runConfigurationPlan`
result. With `buildSystemID: "@plugin"` and `instances: []` that result carries
`runType`, `launcher`, `values`, `arguments`, `workingDirectory` and `environment`.
Only `values` and an optional host-selected `debugPort` go to the planner.
Core rejects invalid replies with `{ status: "rejected", error }`.

`run.decodeStart` accepts `{ manifest, workspaceRoot, temporaryDirectory?,
params }`, where `params` are those of `lithe/host/run/start` as the backend sent
them. It returns `{ status: "ok", start }` with `start` being `{ label,
executable: { kind: "toolchain" | "packaged", value }, arguments,
workingDirectory, environment, temporaryFiles: [{ path, contents } | { path,
base64 }], debug?, rerun?, testRunID? }`. A supplied `testRunID` must be
1–128 printable ASCII bytes excluding spaces. The host verifies the invoking
session and workspace generation against the active standalone test runner.
The optional `rerun` retains `function` and
`data` plus `alternateData` when supplied. Each argument object is at most
64 KiB. `alternateData` selects Run if `debug` is present and Debug otherwise.
An absent or null `alternateData` keeps the original single-mode behavior.
A text file is written as UTF-8; a `base64` file
holds bytes the host decodes and writes unchanged. The tool must be listed in the manifest's `requiresTools`, and the
working directory must be a relative path of an existing directory inside
`workspaceRoot`, which Core checks read-only the way it does for run preparation.
When bound to a remote workspace, the host checks that directory and the
temporary directory and substituted paths use the host's POSIX path syntax.
`${temporaryFile:<name>}` in arguments and environment becomes a file path under
`temporaryDirectory`, which the host supplies when the start has temporary files;
Core writes nothing, the host writes `temporaryFiles`. A start Core refuses is
`{ status: "rejected", error }` with `plugin.run.invalidStart` and the failing
`field`. See the plugin contract's
[run and debug sessions](../../shared/plugins/contract/v1/README.md#run-and-debug-sessions).

`debug.decodeBackendConfiguration` accepts `{ manifest, params }` with the
params of `lithe/host/debug/start` and returns `{ status: "ok", start }` with
`start` being `{ adapterID, request, label, configuration }`, `adapterID` the
qualified ID. A start Core refuses is `{ status: "rejected", error }` with
`plugin.debug.invalidStart`, `plugin.debug.unknownAdapter`,
`plugin.debug.foreignAdapter`, or `plugin.debug.limitExceeded`.

`outputLinks.match` accepts `{ scope, platform, caseSensitive?, workspaceRoots,
sources: [{ pluginID, matchers }], lines }` and returns `{ links }`;
`outputLinks.decodeResolution` accepts `{ reply }` and returns the location
`{ path, line?, column? }` or `null`. Neither takes a manifest: the host passes
the matchers of each enabled plugin as `plugins.declarative.validate` returned
them. A request Core cannot accept is `invalid_request`, not a policy outcome.
See the plugin contract's
[output link matchers](../../shared/plugins/contract/v1/README.md#output-link-matchers).


`resolveSource` also provides `deltasURL`, `unreviewedURL` and `dependenciesURL`
beside the canonical and pinned index URLs. `selectDelta` takes
`{index, pluginID, platform, repository, fromVersion, fromSHA256, toVersion, toSHA256, archiveURL}`
and returns `{status: "ok", patch}`, with `patch` set to null when the base and
target have no applicable delta. The index is the optional companion described
in the [plugin marketplace contract](../../shared/plugins/contract/v1/README.md#delta-archives).

`applyDelta` takes `{patch, basePath, patchPath, outputPath}` and returns
`{status: "ok", applied: true}` after verifying the base, patch and rebuilt ZIP.
The paths are local and absolute. The output path must be absent in the caller's
private staging directory. The caller removes staging on error or cancellation.
A malformed or mismatched selection or reconstruction uses `plugin.delta.invalid`.
Both commands are desktop-only Core commands and are not callable by a plugin.

Hosts fetch marketplace indexes and
archives and pass the parsed JSON. `validateIndex` accepts
`{ index, unreviewed?, dependencies?, sourceKind: "official" | "thirdParty", platform, hostCapabilities? }`,
where `unreviewed` is the parsed [unreviewed list](../../shared/plugins/contract/v1/README.md#unreviewed-plugins)
whose plugins follow the index's own with `unreviewed: true`,
and `dependencies` the parsed [dependency list](../../shared/plugins/contract/v1/README.md#listed-dependencies)
that gives each plugin its `dependencies: [{ id, name }]`,
and returns `{ status: "ok", index: { plugins, rejected } }` with per-entry
`availability`; a listed version is available only when its `pluginAPIVersion`
is one Core supports and every capability it requires is in `hostCapabilities`; `resolveSource` accepts `{ url, commit? }` and returns
`{ status: "ok", source: { indexURL, recommendationsURL, deltasURL, unreviewedURL, dependenciesURL, repository, displayName, revision, pinned? } }`,
where `revision` names the GitHub repository and ref a host may look the newest commit of
(`github.latestCommit`) and `pinned` holds the same URLs at the `commit` passed back;
`indexURL` remains the source identity;
`installReview` accepts `{ manifest, expectedID?, expectedVersion?,
approvedPrograms?, hostCapabilities? }` and returns `{ status: "ok", review: { id, version,
permissions, programs, newPrograms } }`. Native bodies contribute distinct
`{ kind: "nativeView", library, sha256, dependencies? }` entries from windows,
settings and terminal providers; a terminal provider never carries
`dependencies`. `dependencies` is present only when the declaration lists
package libraries the entry library imports, and each entry carries `library`
and `sha256`, so a changed dependency is a new program to approve.
`maxPending` is an optional integer (1–256) preserved in both projections.
Omission stays omitted and means 64 at the host. V1 still permits only one
request in flight. The limit is not part of the approval record.
Review is not permission to load. See [native library views](../../shared/plugins/contract/v1/README.md#native-library-views)
for host capability, consent, no-link and file verification requirements.

`selectRemoteVariant` accepts
`{ index, sourceKind, pluginID, version, installedPlatform, installedSha256, repository?, target: { os, arch }, hostCapabilities }`.
The caller fetches only the installation's canonical marketplace index. Core
requires the exact installed version, its approved archive hash listed for the
desktop platform, the approved repository when recorded, and a compatible
target archive. For Linux targets `arch: "x86_64"` maps to `linux-x64`, and
`arch: "arm64"` maps to `linux-arm64`. The accepted result is
`{ status: "ok", selection: { status: "available", version, pluginAPIVersion, releaseDate, downloadURL, sha256 } }`.
After verifying the downloaded archive against that SHA-256, the caller passes
its manifest to `verifyRemoteVariant` with
`{ installedManifest, variantManifest, pluginID, version, approvedPrograms, hostCapabilities }`.
That command returns `{ status: "ok", manifest }` only when both normalized
declarations match, the variant is compatible with the host, and all programs
were approved. An unavailable archive or refused declaration uses the normal
`{ status: "rejected", error }` outcome.
`planRemoteDeployment` accepts
`{ archiveSha256?, installedTreeSha256?, manifest, target: { os, arch }, requiredPaths, archiveFiles? }`.
Supply exactly one digest. For a marketplace variant, use the approved
archive's SHA-256. For an installed package on the same platform, first
verify a private snapshot against the recorded tree seal and review its
manifest. That digest has a separate deployment identity from an archive.
It returns `{ status: "ok", deployment: { sha256, paths } }`. With no inventory,
`paths` is null and the digest can be looked up on the remote host before
downloading. With the verified inventory, `paths` lists the selected files in
sorted order. Each requirement names a file or a directory. Local-only paths
are excluded and a missing input rejects the whole deployment.
`recommendForWorkspace` accepts `{ platform, workspaceFiles, catalogs: [{ index, sourceKind, indexURL?, recommendations }], hostCapabilities?, installedPluginIDs?, dismissedPluginIDs? }`
and returns `{ status: "ok", recommendation: { plugins: [{ plugin, matchedMarkers, matchedExtensions, marketplaceIndexURL? }], rejected } }`
after validating each catalog, filtering to available/uninstalled/undismissed
matches, excluding `coveredBy` alternatives, deduplicating across catalogs, and
sorting marker matches ahead of extension-only matches. Content problems use the same
`rejected` shape; see the Marketplace section of
[`plugins/v1`](../../shared/plugins/contract/v1/README.md) and `fixtures/marketplace/`.

### Build systems

The `build.*` commands implement the `buildSystems` capability of
[`plugins/v1`](../../shared/plugins/contract/v1/README.md). Every build tool shares them, so a host
has one build workflow and never branches on a build-system ID: Core plans
each process, the host runs it with the discovered executable, and Core
decodes what it printed or wrote.

A build system with a `provider` requires `buildProviders: 0`. That capability
covers provider tasks, tests, run preparation, native debug preparation,
optional native configuration, and optional read-only model inputs. Core
validates and plans every one of them; a host advertises the capability only
after implementing its lifecycle and requests. macOS advertises it and routes
provider tasks, tests and run preparation through the existing workspace
session. Prepared applications use the existing native Run host. Windows does
not yet advertise Provider lifecycle support.

Except `build.detect`, `build.projectOptions`, `build.resolveStoredOptions`, `build.editIgnoredPaths`, `build.editLinkedRoots` and `build.relocateLinkedRoots`, every command accepts
`{ manifest, buildSystemID, request }`, revalidates the manifest, and answers
`plugin.build.unavailable` for an undeclared build system or operation.
Results use the `plugins.declarative.*` envelope under the key named below;
selections the declaration does not allow are `plugin.build.invalidSelection`,
output that does not fit its decoder is `plugin.build.invalidOutput`, and a
malformed payload is an `invalid_request` failure.

Executable candidates are normalized by the shared plugin executable-resolution
mechanism before platform filtering. A `setting` candidate emits
`{kind: "setting", settingID, path: absolutePath | null}` in the same `executables`
list; null skips, invalid stored values reject the plan, and native validation
failure is terminal. There is no separate `configuredExecutable` result.
See the plugin contract's **Shared executable candidates** section for ordering
and strict selection.

Host-managed version probes run the arguments of the tool definition's
`version` declaration. Hosts execute them and pass combined stdout and stderr
as `build.checkToolVersion.request.output`, because some tools print their
version to stderr. The definition's `version.pattern` alone captures the
version, including any tool-specific numbering such as a legacy `1.` prefix;
Core never branches on a tool name.

`build.detect` walks the workspace with Core's shared scan policy. It searches at
most 6 levels and does not follow symlinks. It skips the directories the
default visibility rules hide (Core's own folders and the folder names enabled
plugins declare) and the directories Git ignores, using the `.gitignore` files
it passes and the `info/exclude` of each repository whose root lies in the
workspace (a linked worktree reads the main repository's shared one); a nested
repository starts its own rules. Nothing above the workspace root is read, nor
`core.excludesFile` or the index. The workspace's ignored paths (see
`build.detect` below) decide before Git's rules. Failure to read the workspace
root fails detection, and so does a remote link that drops during the scan; a
deeper directory that cannot be read contributes nothing, and the scan lists at
most 4,000 directories.

Paths in requests are workspace-relative with `/` unless named absolute.
`root` is the instance root from detection. Selected entities are
`{ name, path?, tags?, execution?, properties? }` as the decoded model
returned them. Plan requests share `{ root, options?, pluginDirectory?,
workspaceStateDirectory?, modelInputs?, projectCodeAllowed? }`; `options` are the stored values by option ID,
and the directories are absolute host paths used only as substitution text.

`projectCodeAllowed` is the workspace's trust from `toolchains.catalogState`; absent means
`false`. A plan that would run project code in an untrusted workspace is refused with
`plugin.build.untrustedWorkspace`: every task, test, run configuration, before-launch task, run
preparation and debug preparation, since they run the project; a model or dependency command
that declares `executesProjectCode: true`; and a provider request to a provider that declares
it. A model or dependency command declaring `executesProjectCode: false` plans without trust.
Run entries listed from a decoded model and `build.decodeTestDiscovery` need no trust, since
they return no plan. The host leaves an automatic load undone on this refusal and asks the
user to trust the workspace before an action the user started.

| Command | Request | Result |
| --- | --- | --- |
| `build.detect` | `{ workspaceRoot, plugins: [{ manifest }], options?: { <buildSystemID>: { <optionID>: value } }, instanceOptions?: { <buildSystemID>: { <root>: { <optionID>: value } } }, instanceDefaults?: { <buildSystemID>: { <optionID>: value } }, emptySelections?: { <buildSystemID>: { <root>: [optionID] } }, ignoredPaths?: [pattern], linkedRoots?: { <buildSystemID>: [root] } }` | `detection`: `{ instances, systems: [{ pluginID, buildSystemID, displayName, markers }], rejected: [{ index, error }], shadowed: [{ pluginID, buildSystemID, by }], pluginIgnoredPaths: [{ pluginID, buildSystemID, displayName, patterns }], backendActivations: [{ index, pluginID, buildSystemIDs }] }`; each instance is `{ id, pluginID, buildSystemID, displayName, root, markers, modelSource, optionFingerprint, options, droppedOptions, linked }` plus `model` or `modelError` for `static` and `hostIntegration` sources; a `provider` source has neither. `systems` lists every winning enabled build system and its declared marker file names in build-system ID order, even when no instance was detected. `backendActivations` lists, in `(pluginID, index)` order, one deduplicated entry for each winning request entry that declares a `backend` with matching `onBuildSystem:<id>` and has at least one retained instance in `instances` (including linked roots), carrying its request `index` and sorted unique `buildSystemIDs`; plugins without a `backend`, without a detected instance, or shadowed by another plugin do not appear, and distinct request rows sharing a `pluginID` keep their own `index` rather than merging systems across rows. The list is `[]` when none applies. See [the backend activation fixture](../fixtures/build/detect-backend-activations-v1.json). `linked` is `true` when `root` appears in `linkedRoots[buildSystemID]`. Linked roots merge after automatic detection and bypass `outermost` pruning, the 6-level walk depth limit, and ignored path exclusions whenever the directory and at least one declared marker file exist inside the workspace; missing or non-matching linked roots are omitted without failing detection. `options` contains accepted stored values after Core scope/root merging, including explicit empty selections; `droppedOptions` names rejected stored values without rewriting the source document: a value a declared option does not accept, and a value saved for an option ID the build system no longer declares (in `options`, the root's `instanceOptions` or `instanceDefaults`), which contributes nothing to `options`, the model or the fingerprint. The scan does not enter a directory `ignoredPaths` names; omitted (or `null`), it is Core's default `[".*"]`, every directory whose name starts with a dot, and `[]` supplies no workspace rules. The shared scan policy and plugin-specific defaults still apply. `pluginIgnoredPaths` holds, in build-system ID order, one entry for every winning declaration with `detection.ignoredPaths`, even if it has no instance, and is `[]` when none has any; a shadowed declaration's rules neither apply nor appear. Each list filters only that system's candidates: a candidate is dropped when it or a directory between it and the workspace root is ignored, so under `outermost` nesting a marker below an ignored root does not become an instance; at each of those directories the workspace rules decide first, so a workspace `!pattern` brings the directory back. Manifest validation compiles these lists, so a plugin with a list Core cannot compile is reported in `rejected` under its index with `plugin.manifest.invalid` at `buildSystems[<i>].detection.ignoredPaths[<j>]` and none of its build systems is detected. See [the plugin ignore fixture](../fixtures/build/detect-plugin-ignored-paths-v1.json). Hosts display these lists separately from editable workspace patterns. Hosts pass `storage.ignoredPaths.patterns` and `storage.linkedRoots` from `build.resolveStoredOptions`. An unusable workspace `ignoredPaths` list rejects with `plugin.build.invalidIgnoredPath` (see `build.editIgnoredPaths`); invalid or oversized `linkedRoots` entries (beyond the merged 64 systems / 512 roots per system limits) reject with `plugin.build.invalidSelection`, `plugin.build.invalidRoot`, or `plugin.build.invalidOptionsDocument`. |
| `build.localizeOptions` | `{ language?, plugins: [{ manifest, localizations? }] }`, without the standard manifest/build-system wrapper | `{ manifests, localizations }`: one manifest per plugin in request order, with the `buildOptions` part of the first accepted translation file applied to `buildSystems[].options[]` (`displayName`, `description`, choice `title`), else as sent; one report per plugin that declares a build option when `language` is set, `{ pluginID, language, candidates, maximumBytes, readRequired, applied, rejected }` as in `plugins.settings`. Hosts send it without `localizations`, read the named candidates from the installed package, send it again with them, and detect with the returned manifests. A file that does not fit is refused whole as `plugin.build.invalidLocalization` |
| `build.projectOptions` | `{ document }`, host-read persisted v1 Build options, without a manifest | `document`: validated storage with version 1, systems and optional `ignoredPaths` and `linkedRoots`; options, instance defaults, root values, explicit empty selections, saved custom choices and normalized sorted unique `linkedRoots` are retained. Missing system fields normalize to empty maps; malformed, unsupported or oversized documents reject with `plugin.build.invalidOptionsDocument`. This pure operation never reads or writes a file and does not replace declared option resolution. |
| `build.resolveStoredOptions` | `{ document, local: { version: 1, document, emptySelections?: { <systemID>: { <root>: [optionID] } } } }`, without a manifest | `storage: { document, local, emptySelections, ignoredPaths: { patterns, source }, linkedRoots, localLinkedRoots, teamLinkedRoots }`: checked team/local merge; local values override matching keys, unrelated systems/roots/choices stay intact. `ignoredPaths` is the list `build.detect` uses: a local list replaces the team's whole (`source: "local"`), then the team's (`"team"`), then Core's default `[".*"]` (`"default"`). `linkedRoots` is the per-system union of team and local linked roots, while `localLinkedRoots` and `teamLinkedRoots` expose each layer separately in normalized sorted form. No filesystem I/O. Local documents are machine/workspace preferences, not team files or plugin-native configuration. Their storage syntax is [build-local-options-v1.schema.json](build-local-options-v1.schema.json), with additional cross-field membership and byte limits checked by Core. |
| `build.resolveStoredInstanceOptions` | `{ document, local, root, instanceState? }` in the standard manifest/build-system envelope. The preference documents use the same shapes as `build.resolveStoredOptions`. | `options`: accepted stored values keyed by option ID, using the same merge, scope and root rules as `build.detect`. When `instanceState: true`, the result under `options` contains `{ options, droppedOptions, optionFingerprint }` for updating a live tree without detection. Use `.` for the workspace root. Unavailable build systems and invalid roots are rejected. No filesystem I/O. |
| `build.editStoredOption` | `{ document, local, root, optionID, value?, selectedChoices?, modelValues?, modelDefaults?, modelExcludePrefixes?, modelSelection? }` in the standard manifest/build-system envelope | `edit: { local, options }`: changes one declared local preference. Pass exactly one of raw `value` or positive `selectedChoices` for a multi-select. For tool-observed choices with an exclusion prefix, only changes from the displayed checked set become explicit tokens. Explicit `value: null` removes the local override. An `optionID` the declaration no longer has (a plugin update dropped it; `build.detect` names it in `droppedOptions`) accepts only `value: null`, which removes its local workspace value, instance default and this root's value, so a host can clear what no longer applies; anything else rejects with `plugin.build.invalidOption`. When the checked set equals the defaults, Core clears the local override only if the edited root would inherit those defaults and sibling-only selections and empty markers would survive. See [the option edit fixture](../fixtures/build/option-edit-v1.json). Invalid or partially accepted edits reject before persistence. Workspace multi-selections preserve sibling-only values; explicit per-root empty markers apply only to workspace multi-select declarations. Platforms compare both native source revisions, atomically write only the local document and read back. |
| `build.editIgnoredPaths` | `{ document, local, patterns: [pattern] \| null }`, without a manifest; `patterns` is required | `edit: { local, ignoredPaths: { patterns, source } }`: the local document with its `ignoredPaths` replaced, or removed for `null` so the team list or the default applies again; `[]` explicitly clears the workspace rules. Plugin-specific detection defaults still apply. A pattern uses `.gitignore` syntax relative to the workspace root and names directories only: as in one ignore file the last matching pattern decides, `!pattern` keeps a directory even if Git ignores it (the shared scan policy's caches and build outputs stay pruned), a pattern with a `/` before its end is anchored at the root and any other matches a directory name at any depth. At most 256 patterns of at most 1024 bytes; an empty or whitespace-padded entry, a comment, a lone `!`, a control character or an unparsable glob rejects with `plugin.build.invalidIgnoredPath` at `ignoredPaths[<index>]`, the first entry not accepted (`ignoredPaths` when they cannot be compiled together). The team document is only read; an unusable list stored in either document makes it `plugin.build.invalidOptionsDocument`. Platforms publish the local document as for `build.editStoredOption`. |
| `build.editLinkedRoots` | `{ document, local, buildSystemID, root, action: "link" \| "unlink" }`, without a manifest | `edit: { local, linkedRoots, localLinkedRoots, teamLinkedRoots }`: adds or removes normalized workspace-relative `root` under `buildSystemID` in the machine-local document. Invalid `buildSystemID` rejects with `plugin.build.invalidSelection`, invalid `root` rejects with `plugin.build.invalidRoot`, and exceeding storage bounds rejects with `plugin.build.invalidOptionsDocument`. Unlinking removes empty system entries and `linkedRoots` when empty; the team document is read-only and merged into `linkedRoots`. See [the linked-roots fixture](../fixtures/build/linked-roots-v1.json). Platforms publish the local document atomically as for `build.editStoredOption`. |
| `build.relocateLinkedRoots` | `{ document, local, from, to }`, without a manifest | `relocation: { changed, local, linkedRoots, localLinkedRoots, teamLinkedRoots }`: rewrites machine-local `linkedRoots` equal to `from` or beneath `from/` to `to` or `to/...`, sorting and deduplicating each system's list. Non-`.` normalized paths are required for both `from` and `to` (invalid paths reject with `plugin.build.invalidRoot`). The team document is read-only and merged into `linkedRoots`; `changed` is `false` when no local entry matched. |
| `build.invocationPlan` | `{ root, platform: "macos" \| "linux" \| "windows" }` | `invocation`: `{ buildSystemID, root, executables, environmentInputs, runtimeDependencies, version, minimumVersion }` with project-file paths joined to `root`; every runtime dependency with a known probe, host-managed ones included, carries `version: { arguments }` |
| `build.checkToolVersion` | `{ runtime?, output }` | `version`: `{ satisfied, version? }`; `runtime` checks that runtime dependency instead of the tool |
| `build.resolveModelInputs` | `{revision, sources: [{manifest, instances: [{buildSystemID, root, state, model?, options?}]}]}` from installed enabled current-workspace sources | `modelInputs`: version 1 public snapshot with exact optional producer slots, state, normalized projects/targets/content roots, configuration fingerprint and explicitly shared options; no tasks/run/settings/private functions; see the [plugin contract](../../shared/plugins/contract/v1/README.md#optional-read-only-model-inputs) |
| `build.resolveOptions` | `{ options?, inheritedOptions?, selectedChoices?, modelValues?, modelDefaults?, modelExcludePrefixes?, modelSelection? }` | `options`: `{ options: [{ id, displayName, description?, kind, scope?, value, selectedChoices?, source, implicitValue?, choices: [{ value, title?, fromModel?, custom?, defaultActive? }], allowCustom }], dropped, fingerprint }`; `implicitValue` is the value a model reported in `optionDefaults` for a `text`, `file` or `directory` option without a declared `default`, display only |
| `build.configurationPlan` | plan fields and optional host-selected `tool` | `plan.provider` for `lithe/build/configuration`; no mutation, project or output-file parameters |
| `build.decodeConfiguration` | `{ result }` | `configuration`: bounded `litheBuildConfiguration` v1 native sources/fields; see the plugin contract |
| `build.configurationEditPlan` | `{ root, options?, workspaceStateDirectory, outputFile, snapshot, edits: { sourceID, revision, values }, tool? }` | Provider request `lithe/build/editConfiguration`; existing private staging only, no document bytes |
| `build.decodeConfigurationEdit` | `{ snapshot, edits, result }` | `edit: { sourceID, revision, changed }`; validates bounded receipt and exact draft/source identity; native adapter verifies staged hash and publishes atomically |
| `build.modelPlan`, `build.dependencyPlan` | plan fields plus `project?` (dependencies), `outputFile?`, and for provider sources `refresh?` (boolean) and `tool?: { executable }` (absolute path) | `plan`: `{ buildSystemID, root, arguments, environment, workingDirectory, execution, optionFingerprint, output, decoder, executesProjectCode, mayUseNetwork }`; for a `provider` source `{ buildSystemID, root, provider: { method, params }, decoder, executesProjectCode, mayUseNetwork, optionFingerprint }`, where `method` is `lithe/build/model` or `lithe/build/dependencies` and `params` is `{ buildSystemID, root, options, optionArguments, environment, project?, refresh?, tool? }`; `refresh` appears only when `true` and `tool` only when the host sent it |
| `build.taskPlan` | plan fields plus `task`, `project?`, `target?`, `modelTask?`, `userArguments?` | command `plan` with `arguments`, `environment`, `workingDirectory`, `execution`, and `optionFingerprint`; a provider task instead returns `provider: {method: "lithe/build/execute", params}` with effective options, selected task/entities, user arguments and effect metadata |
| `build.runConfigurationPlan` | `manifest`, `buildSystemID`, required `workspaceRoot`, and `request: {configurationId, localDocument?, instances: [{root, options?, modelInputs?}], pluginDirectory?, workspaceStateDirectory?, projectCodeAllowed?}` | `plan` as `build.taskPlan` returns it plus `runType: {pluginID, buildSystemID, type}`: the global arguments, then the type's `arguments` with the saved field values, the instance's options and the configuration's program arguments, at the configuration's working directory, with its environment over the options'. The deepest enclosing instance is selected by the working directory, then by the resolved target of the sole active file field if it is a file inside the workspace, the working directory resolves lexically to the workspace root, and no instance contains that directory. A sole instance works without a path match. The working directory is preserved. `plugin.build.invalidSelection` when no instance can be selected or the configuration belongs to another plugin or build system, `plugin.build.unavailable` when the type is no longer declared, `plugin.build.invalidRunConfiguration` with `field: values.<fieldID>` when a saved value no longer fits. A configuration that is missing, disabled, unavailable or of another provider fails the call |
| `build.beforeLaunchTaskPlan` | `manifest`, `buildSystemID`, required `workspaceRoot`, and `request: {task, workingDirectory, instances: [{root, options?, modelInputs?}], pluginDirectory?, workspaceStateDirectory?, projectCodeAllowed?}`, with `task` and `workingDirectory` as `runConfig.beforeLaunch` returned the step | `plan` as `build.taskPlan` returns it plus `beforeLaunchTask: {pluginID, buildSystemID, type}`: the global arguments, then the task's `arguments` with the saved field values and the instance's options, at the step's working directory with the options' environment, as a `task` execution. The instance is the deepest enclosing the working directory, or the only one. `plugin.build.invalidSelection` when several exist and none holds the working directory or the task belongs to another plugin or build system, `plugin.build.unavailable` when the task is no longer declared, `plugin.build.invalidBeforeLaunchTask` with `field: values.<fieldID>` when a saved value no longer fits. A working directory outside the workspace fails the call |

With a remote workspace binding, both declared plan commands read the saved
configuration and validate paths through that workspace's host. File and
directory field arguments use their absolute host paths. Freeform arguments
and text fields retain their literal values.
| `build.testPlan` | plan fields plus `project?`, `target?`, `suite?`, `case?`, `userArguments?`, `projects?` (the model's project directories) | command plan or `provider: {method: "lithe/build/test", params}`, plus `results`: `null`, `{ decoder, reports }` with workspace-relative globs (for the selected project, or for the root and every listed project when none is selected), or command-only `{ decoder: "hostIntegration" }`. Command filters that templates cannot place, such as a case without its suite when the tool only addresses `Suite#case`, are `plugin.build.invalidSelection`; Provider filters remain separate typed values and must be declared supported |
| `build.testDiscoveryPlan` | Common plan fields, plus a fresh absolute `outputFile` for `test.discoveryCommand`, or optional `refresh` and `tool` for `test.discovery: true`. No project selection. | Command plan with argv, environment, instance working directory, `output: "outputFile"`, `decoder: "litheTestDiscovery"` and effect metadata, or `plan.provider` for `lithe/build/discoverTests` with the effective options. |
| `build.decodeTestDiscovery` | Original common plan fields plus the same `outputFile` for a completed command or canonical inline `result` for a Provider. | `discovery.tests` with validated `{id, suite, case, project?, target?}` selectors. Bounded at 10,000 items and 32 MiB, deterministic and exactly runnable. Malformed results reject in full with `plugin.build.invalidOutput`. |
| `build.runEntrypointCandidates` | `{ file, debug, instances: [{root, provider, entrypointRuns?: [{debugConfigurationType?}]}] }` without a manifest, at most 4096 instances, workspace-relative paths | `candidates`: zero-based indices of providers with entrypoint runs strictly enclosing the file, deepest root first with stable ties. Debug requires a nonempty configuration type. No model, filesystem access or launch permission. See the [selection fixture](../fixtures/build/run-entrypoint-selection-v1.json). |
| `build.runEntrypointsPlan` | common plan fields plus `file` (workspace-relative, inside the instance), `refresh?`, `tool?`; no project/output file | `plan.provider` for `lithe/build/runEntrypoints` with `file`, only when a run declares `entrypoints: true`; decoder `litheRunEntrypoints` |
| `build.decodeRunEntrypoints` | common plan fields plus canonical `result` and optional `selection: {debug, projectPaths}` (up to 2000 workspace-relative model paths) | `entrypoints.entrypoints`: `[{run, name, entrypoint, project:{name, path}}]` in the provider's order without exact duplicates; at most 64; each names an entrypoint run, a 1–256 byte name, a 1–4,096 byte entrypoint and a project inside the instance; malformed replies reject in full with `plugin.build.invalidOutput`. With `selection`, return only the first eligible entry with a matching project, adding the first matching zero-based `projectIndex`, or an empty list. Debug requires `debug.configurationType` on the run. |
| `build.prepareRunPlan` | common plan fields, `run`, required `project`, `target` (required for a target run, refused for an entrypoint run), `userArguments?`, `optionOverrides?`, `launchOptions?`, `workspaceRoot?` (required for an explicit launch cwd); no output file | `plan.provider` for `lithe/build/prepareRun`, selected declaration/tags/paths/options validated; typed launch options must match the run's declared execution kind, a service or task run requires them, and an entrypoint run requires `launchOptions.entrypoint` and sends no `target` |
| `build.decodeRunPreparation` | `workspaceRoot`, instance `root`, raw `result`, same optional `launchOptions` | `launch` with portable `{executable:{kind,value},arguments,workingDirectory,environment}`; bounded strings and workspace directory containment, `plugin.build.invalidOutput` on invalid result |
| `build.prepareDebugPlan` | same selected fields as `build.prepareRunPlan`; run declares same-plugin `debug.adapter` | `plan.provider` for `lithe/build/prepareDebug`; no cross-package reference, and launch options are refused: they apply only to running a target |
| `build.decodeDebugPreparation` | `workspaceRoot`, instance `root`, selected `run`, raw `result` | `preparation` with declaration-owned `adapter`, normalized `root`, `program`, `arguments`, `workingDirectory`, `environment`; program is an existing regular file contained in the instance after canonicalization |
| `build.decodeModel` | `{ workspaceRoot, root, output?, outputFile?, result?, options? }`; `result` is the provider's JSON answer | `model`: `{ projects, targets, tasks, contentRoots, optionValues, optionDefaults?, optionExcludePrefixes?, optionSelection?, run }`; `run` entries carry `buildSystem: { id, root, projectID, targetID?, optionFingerprint }` |
| `build.decodeTestResults` | `{ workspaceRoot, root, project?, projects?, output, notBeforeMillis?, suite? }`; without `project` the reports of the root and every listed model project are read | `results`: `{ tests: [{ suite, case, status, message?, durationMillis?, path?, line?, invocations }], summary: { total, passed, failed, errors, skipped }, success }`; repeated invocations of one case merge into the most severe status |
| `build.decodeDiagnostics` | `{ workspaceRoot, root, output }` | `diagnostics`: `[{ path, line, column?, severity, message }]`, deduplicated, inside the workspace only |
| `build.decodeDependencies` | `{ workspaceRoot, root, project?, output?, outputFile?, result? }` | `dependencies`: `{ project, dependencies: [{ name, group?, version?, scope?, properties?, children }], truncated }` |
| `build.syncFingerprint` | `{ workspaceRoot, root, projects, options? }` | `sync`: `{ fingerprint, watch }` |
| `build.modelTree` | `{ model: { projects, targets, tasks, optionValues?, optionDefaults?, optionExcludePrefixes?, optionSelection? }, options?, query?, groupHeadings?: { <group>: heading } }`; `model` is a `build.decodeModel` result, other model fields are ignored | `tree`: `{ project?, nodes, truncated? }`; see below |

When the plugin reports actual active choices, `build.decodeModel` returns
`optionSelection: { fingerprint, activeChoices: { <optionID>: [...] }, invocationChoices: { <optionID>: [...] } }`.
For observed options, invocationChoices records the argument tokens used to load
the model so undoing a staged exclusion preserves an explicit enable.
Hosts pass this snapshot as `modelSelection` when resolving or editing options
and in the tree's `model`. Core uses observed choices only when the fingerprint
matches the effective invocation options. An explicit empty array represents
no active choices. Without a matching snapshot the checked state is derived
from the stored options and declared or model defaults. The defaults and
normalized invocation value remain distinct from the tool's observed choices.
To edit per-run build options, pass instance options as `inheritedOptions` and
explicit run choices as `options`. Each run choice replaces its inherited key.
`build.prepareRunPlan` applies the same precedence using instance `options`
and `optionOverrides` returned by `runConfig.providerLaunchInputs`.

Invocation candidates also include `{ kind: "toolchain", toolchainID, root }`.
Hosts resolve them through the same canonical project/subproject
selection used by Run, preserving terminal failure and project-code identity.
The optional plan hint `tool.environment` is a bounded string map (64 entries,
valid environment names, 32768 bytes per value, no NUL). It merges into Provider
`environment` before option contributions, for models, dependencies and native
configuration; task/test hosts apply the same selected environment. Only selected
lookup/runtime inputs cross this boundary, never the full process environment.


`outputFile` is an absolute host-allocated path the host creates fresh for
each run and removes afterwards; a command whose declaration writes to a
file refuses a plan without it. Unlike the `plugins.declarative.*` commands,
`build.detect`, `build.decodeModel`, `build.decodeTestResults`,
`build.decodeDependencies`, and `build.syncFingerprint` read bounded files
inside `workspaceRoot` (and the given `outputFile`); none of the commands
writes anything or starts a process. `shared/plugins/contract/v1/fixtures/build-systems/build-plans.json`
holds the golden plans and decoded outputs.

A `junitXml` testcase's optional `durationMillis` comes only from its `time`
seconds attribute, rounded to whole milliseconds. Repeated invocations of one case
sum their times; when any invocation lacks a valid non-negative time, or the sum
exceeds 2^53 - 1, the field is omitted. A reported zero is valid. Hosts hide a
missing duration and never substitute a suite or console summary.

#### Build model tree

`build.modelTree` lays out one instance's tool window, the same way for every
build tool; hosts render the nodes and neither nest projects nor file tasks
themselves. It reads no file and starts no process.

- Projects nest by `parentID`. A project whose parent is missing, itself, or
  part of a loop, or that is nested deeper than 64 levels, becomes a root;
  roots whose parent is missing or themselves come first, then the rest in
  model order. A repeated project ID keeps its first project.
- A `project` node holds, in order: its tasks in folders, a `dependencies`
  node when `dependencies.scopes` contains `project`, a `targets` node of
  `target` nodes, and its child projects. A target's children are the
  declared `target`-scoped tasks whose `targetTags` match it.
- A declared task (not `fromModel`) with a `project` scope appears in every
  project; one with a `workspace` scope that has no `project` scope or
  `requiresUserArguments` appears once in `nodes`, as do tasks with a
  `workspace` scope when the model has no projects. Model tasks appear in their
  project. Workspace dependencies (`scopes` with `workspace` but not
  `project`, or a model with no projects) and test discovery
  (`test.discovery`) add a `dependencies` or `tests` node to `nodes`.
- A task is filed under its `category` headings, outermost first, or under
  one `folder` for its `group`. A group folder carries `group` and the
  host-sent `groupHeadings` label; a host that sends none labels it itself.
  Folders keep the order they first appear in; a folder's subfolders come
  before its tasks.
- With exactly one root project, `project` is that project's node without
  children and `nodes` is its contents plus the instance's own; otherwise
  `nodes` holds the instance's nodes, then the root projects.
- `query` (at most 256 bytes, no control characters) is trimmed and matched
  case-insensitively against `label`, `detail` and `tooltip`. A matching node
  is kept whole, with `matched: true`, and with the nodes on the way to it, so
  a host opens those and shows the match as the user left it; an unmatched
  `dependencies` node is dropped, and a `tests` node is always kept because
  its entries load later. A blank query, or one the single root project
  matches, keeps everything; the matching `project` then carries
  `matched: true`.
- A node is `{ kind, key, label?, detail?, tooltip?, group?, projectID?,
  targetID?, taskID?, optionID?, optionValue?, checked?, defaultActive?,
  matched?, children? }`, `kind` one of `option`, `optionChoice`, `project`,
  `folder`, `task`, `targets`, `target`, `dependencies`, `tests`. `key` is
  opaque, unique in the instance and stable across reloads and filters, so
  hosts remember open nodes by it. Each `presentation: "tree"` option with at
  least one choice adds an `option` node at the top of `nodes` (whose `detail`
  summarizes the checked choices) with `optionChoice` children. `projectID` and `targetID` are what a task
  runs on (absent: the whole instance); `taskID` is a declared task's ID or a
  model task's ID. `targets`, `dependencies` and `tests` nodes have no label.
- The model may hold at most 2,000 projects and 10,000 targets and 10,000
  tasks; more is `invalid_request`, as are unknown request fields and group
  headings that are blank, longer than 120 bytes or contain control
  characters. A tree is cut at 50,000 nodes and then carries
  `truncated: true`. `rust/fixtures/build/model-tree-v1.json` holds the golden
  trees.

### VCS providers

The `vcs.*` commands implement the `vcsProviders` capability of
[`plugins/v1`](../../shared/plugins/contract/v1/README.md) and the
[VCS provider contract](vcs-provider-v1.md). Results use the
`plugins.declarative.*` envelope; a malformed payload, a relative
`workspaceRoot`, or an unknown operation is an `invalid_request` failure.

| Command | Request | Result |
| --- | --- | --- |
| `vcs.detectRoots` | `{ workspaceRoot, plugins: [{ manifest }], mappings?: [{ id, vcs }] }` | `detection`: `{ providers, roots: [{ id, vcs, path, mapped }], ambiguous: [{ id, vcs }], unusedMappings, truncated, rejected: [{ index, error }], conflicts: [{ pluginID, vcs, by }] }` |
| `vcs.ownerOf` | `{ roots: [id], ambiguous?: [id], paths: [path] }` | `owners`: `[{ path, root }]` in request order; `root` is `null` outside every root or inside an unmapped ambiguous directory |
| `vcs.decodeReply` | `{ operation, capabilities, request?, reply }` | `result`: the normalized reply, or `plugin.vcs.invalidOutput` |

`vcs.detectRoots` reads directory entries below `workspaceRoot` (at most eight
levels and 20,000 directories) and the marker names in its ancestors; it never
reads file contents, writes anything, or starts a process. The other two
commands touch no file. `rust/fixtures/vcs/model-v1.json` holds the
detection cases, decoded snapshots, and reply validation cases.
### Project generators

The `project.*` commands back the New Project window. Payloads, results, and
problem codes are specified in the plugin contract's
[Project generators](../../shared/plugins/contract/v1/README.md#project-generators) section, and
`shared/plugins/contract/v1/fixtures/project-generators/project-plans.json` holds the golden
answers. Results use the `plugins.declarative.*` envelope: `catalog`, `form`,
`plan`, `name`, and `extracted`. Commands that take a manifest revalidate it
and answer `plugin.project.unavailable` for an undeclared generator.

A project generator picks tool installations with `tool` fields.
The host lists the installations of each field's tool and sends them as the
form's `tools`; Core chooses among them, checks `minimumVersion`, expands
`${field.<id>.executable}`, and returns `toolPins` in the plan. Core lists no
installations itself, so the commands touch neither the file system nor a
process for tools.

`project.generationPlan` reads template files below `packagePath` (bounded,
no symbolic links). `project.extractArchive` is the only command that writes:
it extracts into an existing staging directory the host created and never
replaces a file. Neither starts a process or downloads anything; the host
runs command steps, downloads archives, and moves the finished project into
place.

### Remote connections

`remote.probe` checks a saved SSH connection before a remote workspace is
opened. The request is `{ connection: { host, port?, user?, authentication?,
identityFile?, proxyJump?, connectTimeoutSeconds?, keepAliveSeconds? } }`;
unknown fields, including any password, are rejected. `authentication` is
`auto` (default), `agent`, `privateKey` (requires `identityFile`), or
`password`. `host` is a name, address, or SSH configuration alias without a
user. Text fields are trimmed and empty optional fields dropped first;
`identityFile` is dropped unless `authentication` is `privateKey`. Then:

| Field | Accepted |
| --- | --- |
| `host` | 1 to 1024 bytes of ASCII letters, digits and `._-:%`, not starting with `-` |
| `port` | 1 to 65535; absent keeps the SSH configuration's port |
| `user` | at most 1024 bytes: a login name of ASCII letters, digits and `._-`, starting with a letter, digit or `_`, or a Windows domain account `DOMAIN\name` or `name@domain`, where the domain is a host-name-like word of letters, digits and `._-` starting with a letter or digit |
| `identityFile` | at most 1024 bytes, no control characters; quoted for OpenSSH when it has spaces |
| `proxyJump` | `none`, or comma-separated `[user@]host[:port]`, where `user` is a login name (ssh starts jump hosts through a shell, so no domain account); absent keeps the SSH configuration's jump hosts |
| `connectTimeoutSeconds` | 1 to 600; absent is 15 |
| `keepAliveSeconds` | 1 to 3600; absent keeps the transport's default |

A refused connection is `invalid_request` whose `details` is the JSON
`{ field, reason }`, where `reason` is `required`, `invalid` or `tooLong`.
Every field becomes an allowlisted SSH option; options that run a local
command, such as `ProxyCommand`, are only read from the user's own SSH
configuration.

`remote.probe`, `remote.connect`, `remote.effectiveSettings` and
`remote.sshConfigHosts` also take an optional `preferences`: the text of the
remote preferences document (see "Remote workspace preferences"), `null` or
absent when it does not exist. Its SSH program is the OpenSSH client they
start; a damaged document is `parse_failed` before anything starts.

Core runs the system `ssh` with the probe of
[`remote-workspace-protocol-v1`](remote-workspace-protocol-v1.md)'s bootstrap
and relays every OpenSSH question through the same AskPass transport as Git.
Each question is an `authentication` event with `requestId`, `prompt`,
`secret`, and `attempt` on the request's event channel; the host answers it
once with `remote.authRespond` (`{ requestId, answer: string | null }`,
returning `{ accepted }`, with the bounds of `git.authRespond`). Null cancels
the prompt. Core never stores or emits an answer.

Each question also carries `kind`, what the answer is, so the window can
show a fitting form: `hostKey` (an unknown host key to accept with `yes` or
decline with `no`), `password`, `passphrase` (of a private key), `code` (a
one-time or verification code) or `other`. A `hostKey` question adds
`keyType` (such as `ED25519`) and `fingerprint` (such as `SHA256:…`) when
OpenSSH's text names them, each at most 128 characters. OpenSSH hands
questions to AskPass only as text, so the kinds follow its English wording;
a question in any other wording is `other` and the window shows its
`prompt`.

The result is `{ status, host, diagnostics }`:

| `status` | Meaning |
| --- | --- |
| `connected` | The shell ran and a server build exists; `host` is set |
| `unsupportedPlatform` | The shell ran, but no server build exists; `host` is set |
| `authenticationFailed` | Every offered credential was rejected |
| `hostKeyRejected` | The host key was declined or has changed |
| `unreachable` | The name did not resolve or the host could not be reached |
| `failed` | Another failure; see `diagnostics` |

`host` is `{ system, machine, homeDirectory, serverTarget }` from `uname -s`,
`uname -m` and `$HOME`; `serverTarget` is the server's Rust target or `null`.
`diagnostics` is the redacted end of OpenSSH's standard error (at most
4 KiB). A malformed connection is `invalid_request` as above, a missing `ssh` is
`runtime_missing`, and cancellation or the five-minute bound are `cancelled`
and `timed_out`.

`host.details` carries display facts read by the same shell, each nullable:
`hostName`, `operatingSystem`, `kernel`, `cpuCount`, `memoryBytes`,
`diskTotalBytes` and `diskAvailableBytes` (the file system holding `$HOME`),
and `uptimeSeconds`.

#### Saved connections

The connection window lists the SSH connections the user saved. Native
clients keep them in one machine-local document, read it, and publish the
`document` an edit returns atomically, as for the trust decisions; Core
validates the document and applies every edit.

`remote.connections` accepts `{ document: string|null }` and returns
`{ connections, sections, storage: { relativePath: "remote/connections.json",
maximumBytes: 262144 } }`. `connections` is the list in the user's order;
each entry is `{ id, name, connection, targetFingerprint, color?, group?, recentFolders? }`,
where `connection` is the object `remote.probe` takes and `recentFolders`
holds at most 10 normalized absolute host paths, most recent first. `color`
is one of `red`, `orange`, `yellow`, `green`, `blue` and `purple`; clients
pick the shade for their light and dark themes. `group` is the name of the
group the window lists the entry under. Neither field reaches SSH.

`sections` is the order the window shows the entries in:
`[{ group: string|null, ids: [id] }]`, one section per group in the order the
groups first appear in the list, then a `null` section for the entries
without a group. Groups that differ only in letter case share a section,
named with the first entry's spelling. An empty list has no sections; a list
without groups has the single `null` section. Clients render the sections as
given and do not regroup or reorder the entries.

An entry also carries `lastConnectedAt`, seconds since the Unix epoch of the
last session opened over it, once one has. Replacing the entry's target
clears it with the recent folders. `targetFingerprint` is a derived, lowercase
hex digest of the saved host, port, user and proxy jump, shared by the list and
edit responses. The connection document does not contain it. The fingerprint
identifies saved routing settings. OpenSSH still authenticates the server.

`remote.connections` also takes an optional `query` of at most 256
characters. With one, `sections` keeps only the entries whose name, group
and `[user@]host[:port]` contain every whitespace-separated word of it,
regardless of case, and drops the sections left empty; `connections` stays
the whole list. A longer query is `invalid_request` with `{ field: "query",
reason: "tooLong" }`.

`remote.editConnections` accepts `{ document }` with exactly one of:

- `save: { id?, name, connection, color?, group? }` normalizes and checks
  the connection, then adds an entry with a new id or replaces the entry `id`
  in place. `name` is trimmed, 1 to 128 characters without control
  characters, and unique among the entries regardless of case. Replacing an
  entry with another `host`, `port`, `user` or `proxyJump` clears its recent
  folders, which belong to the target and not to the name. A missing `color`
  or `group` saves the entry without one, so a save always carries the
  entry's current values. `group` is trimmed, and a blank group is no group;
  otherwise it is at most 64 characters without control characters, and it
  takes the spelling of another entry's group that differs only in letter
  case.
- `remove: { id }` removes the entry; an absent id changes nothing.
- `rememberFolder: { id, path }` moves `path` to the front of the entry's
  recent folders and keeps 10.
- `markConnected: { id }` records the current time as the entry's
  `lastConnectedAt`; an unknown id is refused with `reason: "unknown"`.
- `import: { entries: [{ name, connection, color?, group? }], fills: [{ id,
  color?, group? }] }` adds every entry in order, each checked as for a save.
  A name already taken, regardless of case, gets the first free ` (2)` to
  ` (256)` suffix, so an import never replaces an entry. A fill gives the
  saved entry `id` a color or a group only where it has none. The first
  refusal leaves the list as it was.

The result is `{ changed, document: string|null, connections, sections,
id?, ids? }`; `id` names the entry a save wrote and `ids` the entries an
import added, in order. An unchanged edit returns a `null`
document and must not create a source. Requests never carry a secret: a
password field is an unknown field and is rejected.

Bounds: 256 KiB per document and 128 entries. A document that cannot be
decoded, has duplicate keys, unknown fields, another version, a malformed
entry, or an id or name used twice is `parse_failed`; a malformed request or a
refused edit is `invalid_request`. Both carry `details` as the JSON
`{ field, reason }`, where `reason` is `required`, `invalid`, `tooLong`,
`duplicate`, `full` (128 entries) or `unknown` (no entry has the id).

The document stays at version 1 and omits `color`, `group` and
`lastConnectedAt` when they are unset. A build from before these fields
refuses a document that sets one as having an unknown field.

Native clients keep the document below their platform user-preference
directory, never on a host, in a workspace or in an installed package. This
user-settings resource does not affect code signatures or update deltas.

#### Connection window helpers

`remote.parseAddress` takes `{ text }`, a quick-connect address
`[ssh://][user@]host[:port]` where an IPv6 host is written `[address]`, and
returns `{ host, user?, port? }` for the form. The fields are checked as for
`remote.probe`; a refused address is `invalid_request` with `{ field,
reason }`, where `field` is `host`, `user` or `port`. Nothing is resolved or
contacted.

`remote.effectiveSettings` takes `{ connection }`, as for `remote.probe`,
and returns what OpenSSH would use for it, without connecting:
`{ hostName, port, user, identityFiles, proxyJump, connectTimeoutSeconds,
keepAliveSeconds }`, each `{ value, source }`. `source` is `connection` when
the saved connection sets the value, `sshConfig` when the user's or the
system's SSH configuration does, and `default` otherwise. `identityFiles` is
a list of paths as written in the configuration, empty for password
authentication; `proxyJump` is `null` for a direct connection. Core runs
`ssh -G` for the connection twice, with and without the configuration
files (`-F none`), and compares the two. Both runs use the connection's
allowlisted options, the restricted environment of `remote.probe` and a
10 second bound, because `Match exec` lines still run commands. A missing
`ssh` is `runtime_missing`, a client that fails is `process_failed` with its
redacted standard error in `details`, the bound is `timed_out`, and output
without one of the values is `parse_failed`.

`remote.sshConfigHosts` takes `{ homeDirectory, document }`: the user's
absolute home directory and the current connections document. Core reads
`.ssh/config` below it and the files it includes, in the order OpenSSH
reads them, up to 64 files of at most 1 MiB, 16 levels deep, and never a
file outside the home directory. The result is `{ files, hosts, truncated }`:
`files` are the paths read, and `hosts` lists each `Host` name once,
regardless of case, up to 256 (`truncated` is `true` when more were left
out). Each host is `{ alias, status, resolved?, existingId?, existingName?,
usedAsJumpBy }`:

| `status` | Meaning |
| --- | --- |
| `importable` | `ssh -G` read it; `resolved` is `{ hostName, user, port, proxyJump? }` |
| `exists` | As `importable`, and the saved entry `existingId` (`existingName`) already reaches the alias or the same host, port and user |
| `pattern` | The name has wildcards or a negation and names no single host |
| `invalid` | Lithe refuses the name as a host |
| `unreadable` | `ssh -G` failed or timed out for it |

`usedAsJumpBy` names the aliases whose `ProxyJump` goes through the host.
Each alias runs `ssh -G` as for `remote.effectiveSettings`, within 30
seconds for the whole list. A missing `ssh` or a cancellation ends the
request as `runtime_missing` or `cancelled`; a relative home directory is
`invalid_request`, and a damaged document `parse_failed`. A home without
`.ssh/config` lists nothing. The host imports a selection with
`remote.editConnections`' `import`.

`remote.mottyHosts` takes `{ configDirectory, document }`: the platform's
absolute user configuration directory (`~/Library/Application Support`,
`%APPDATA%` or `~/.config`) and the current connections document. Core opens
`motty/config.db` below it read only, waiting at most 500 ms while Motty
writes, and never opens Motty's vault, so no password or key is read. The
result names the `database` path and is either `{ database, unavailable }`,
where `unavailable` is `missing`, `unreadable`, `tooLarge` (over 64 MiB or
4096 records) or `unsupportedFormat` (a layout other than `28`), or
`{ database, format, groups, candidates }`. `groups` are Motty's groups with
at least one host, in Motty's order. Each candidate, in Motty's order, is
`{ key, name, address, system?, color?, group?, status, existingId?,
connection?, fields }`:

- `key` is Motty's id of the host and `name` its label, the name an import
  saves it under; `address` is `[user@]host[:port]` and `system` Motty's
  operating system tag. `color` is the nearest connection color.
- `status` is `importable` (every setting is imported), `partial` (the
  connection is imported without some settings), `exists` (the saved entry
  `existingId` probably reaches the same host), `unsupported` (not an SSH
  host) or `invalid` (an SSH host with a setting Lithe refuses, which its
  field marks `invalid`). `connection` is what the import saves and is absent
  for `unsupported` and `invalid`.
- `fields` lists every setting of the host as `{ motty, value, lithe?,
  skip? }`: `lithe` names the connection field it becomes, or `skip` says why
  it is not imported: `secret` (stored in Motty's vault), `noSetting`,
  `protocol` (not SSH), `command` (a jump route that runs a command),
  `kerberos` (left to the SSH configuration), `extraKey` (only the first key
  file is imported) or `invalid`.

A relative directory is `invalid_request` and a damaged document
`parse_failed`. Nothing is written to Motty's files.

`remote.listWslDistributions` (no payload) returns `{ available,
distributions, diagnostics }`. On Windows Core runs `wsl.exe --list --quiet`
from `%SystemRoot%\System32` with `WSL_UTF8=1`, at most 15 seconds, and reads
its UTF-16 or UTF-8 output. `distributions` are the installed names in
`wsl.exe` order, at most 64, without Docker Desktop's `docker-desktop` and
`docker-desktop-data` and without names repeated in another case.
`available` is `false` on other systems, where nothing runs, and when
`wsl.exe` cannot start. When `wsl.exe` fails, for example because no
distribution is installed, `distributions` is empty and `diagnostics` holds
its redacted message for display; it is never logged. Cancellation and the
bound are `cancelled` and `timed_out`. Nothing is saved: the window lists
the distributions each time it opens.

`remote.listContainers` takes `{ engine, sessionId?, runtime? }`, where `engine` is
`docker` or `podman`, and returns `{ available, containers, diagnostics }`.
Core runs `<engine> ps --no-trunc --format '{{.ID}}\t{{.Names}}\t{{.Image}}\t{{.Status}}'`,
at most 15 seconds: on this machine in Core's own environment (the login
shell's `PATH` the application put in front, and variables such as
`DOCKER_HOST`) when both `sessionId` and `runtime` are absent, and otherwise on that
connection's host in the server's environment when `sessionId` is present.
`runtime` selects the exact local or WSL environment described below; it is
mutually exclusive with `sessionId` and its engine must match `engine`, or the
request is `invalid_request`. Only running containers are listed; this command
does not start or change them. `containers` are
`{ id, name, image, status }` in the engine's order, at most 256 and from at
most 256 KiB of output: `id` is the full id, `name` the first of the
container's names, and `image` and `status` the engine's text without
control characters, at most 256 bytes each. Lines that are not four fields,
or whose id or name is not a container name, are skipped, and so are
repeated ids. `available` is `false` when the engine CLI cannot start there;
when it runs and fails, for example because its service is not running,
`containers` is empty and `diagnostics` holds its redacted message for
display; it is never logged. Any other field is `invalid_request` ("Invalid
container listing request"), so a request cannot pick the program; an unknown
`sessionId` is `connection_closed`, and cancellation and the bound are
`cancelled` and `timed_out`. Nothing is saved.

#### Dev Containers

A local or WSL folder's dev container is built and started by the reference Dev
Container CLI (`devcontainer`, from `@devcontainers/cli`; `devcontainer.cmd`
on Windows) on the selected environment's `PATH`, then entered like any running container with
`remote.connect`'s `container`. Lithe does not interpret the configuration
and adds no mounts or options to the CLI invocation. The basic form produces
standard configuration before the CLI runs, and agents may edit the same file.

`remote.containerRuntimes` takes no payload and returns `{ runtimes,
selectedRuntime, diagnostics }`. Each runtime is `{ id, engine, context?, wsl?,
label, current, available, diagnostics }`; `id` is opaque. `label` is the
engine's context description or name, so OrbStack and Docker Desktop are shown
using their real contexts rather than application-installation heuristics.
`available` means a read-only `info` probe answered successfully. An installed
context whose daemon is stopped remains listed with its redacted diagnostics.
Labels omit control characters and keep at most 128 characters from the upstream description.
Missing optional CLIs produce no runtime. `diagnostics` on the result contains
redacted failures or limits not associated with a particular runtime. Diagnostics
are for display; callers record failure categories without upstream text.

Discovery reads native `docker context ls --format '{{json .}}'` and Podman's
CLI, then on Windows up to eight user WSL distributions from
`remote.listWslDistributions`, looking for those same engines. Context listing
is bounded to five seconds and each daemon probe to three seconds. At most 24
targets are probed within a 60-second budget; WSL enumeration has its independent
15-second bound. A partial discovery returns the usable results and a diagnostic.
Only `unix://` and `npipe://` Docker endpoints are offered: a remote daemon cannot
bind-mount this workspace. No daemon is explicitly started and the global Docker
context is never changed. `selectedRuntime` prefers a usable current native
context, then the first usable runtime, then the first listed runtime, and is
`null` for an empty list. Cancellation is `cancelled`.

A runtime target is `{ engine: "docker"|"podman", context?, wsl? }`.
`context` is Docker-only, one to 128 ASCII letters, digits, `_`, `-` or `.`,
and cannot start with `-`; `wsl` is a valid distribution name. Invalid targets
are `invalid_request`. Explicit contexts set `DOCKER_CONTEXT` only on the child
and remove inherited `DOCKER_HOST`, `DOCKER_TLS_VERIFY` and `DOCKER_CERT_PATH`.
WSL commands use `wsl.exe --distribution <wsl> --exec …`, with the context applied
by `env`; paths are arguments, never interpolated into shell source. Omitted
targets preserve the original native behavior and environment.

`remote.devcontainerPrepare` accepts `{ name?, image?, dockerfile?, buildContext?,
remoteUser?, workspaceFolder?, ports?, postCreateCommand? }`, with empty defaults,
and returns `{ path: ".devcontainer/devcontainer.json", content }`. It performs
no I/O and runs nothing. Exactly one of `image` and `dockerfile` must be nonempty.
Dockerfile and build-context paths are workspace-relative, without absolute
paths, backslashes or `..` components; an empty context means `.`. Core writes
the standard `build` paths relative to the destination configuration. Optional
fields use standard Dev Container properties; blank values are omitted. `ports`
accepts comma or whitespace separated ports from 1 to 65535, deduplicated to at
most 64, published as `appPort` loopback bindings such as
`127.0.0.1:3000:3000`. A container user follows the `remote.connect` user syntax
and a nonempty workspace folder is an absolute POSIX path. String limits in
bytes are image 512, each build path 1024, name 128, user 64, workspace folder
4096 and post-create command 8192. Refused values are `invalid_request` with
JSON `details: { field }` identifying the form field. Unknown fields are refused.

Native clients publish this document only after the explicit Create action,
atomically and without overwriting an existing file or following a path outside
the workspace. The configuration belongs to the user's workspace, never the app
bundle or installation directory; drafts and cancellation publish nothing.

`remote.devcontainerConfigs` takes `{ folder, runtime? }`, an absolute folder on this
machine or the selected WSL distribution, and returns `{ nativeFolder, configs }`:
`nativeFolder` is the native path used by the desktop for trust and confirmed
publication. For WSL, absolute Windows paths are translated using that distribution's
`wslpath -a -u`; absolute Linux paths are accepted directly, and `wslpath -w`
returns their native Windows path. `{ path, name? }` lists each regular file in
the places the specification searches, in this order:
`.devcontainer/devcontainer.json`, `.devcontainer.json`, then
`.devcontainer/<subfolder>/devcontainer.json` for at most 64 subfolders in
name order, skipping names that start with `.`. `path` is relative to the
folder with `/` separators. `name` is the configuration's `name`, read as
JSON with comments and trailing commas, without control characters and at
most 128 bytes; it is absent when the file is larger than 1 MiB, resolves
outside the folder, cannot be read or has no non-empty string `name`. A
relative or empty `folder` is `invalid_request`; a folder that does not
exist is `workspace_not_found`. WSL enumeration uses a fixed read-only script
with NUL-delimited paths and returns paths without reading optional names;
paths containing control characters are omitted. Reading starts no project code.

`remote.devcontainerUp` takes `{ folder, config?, engine, runtime?,
projectCodeAllowed }` and returns `{ container?, diagnostics }`. Building runs
the folder's code in the selected environment (`initializeCommand`, Dockerfiles, feature
scripts), so when `projectCodeAllowed` is `false` nothing starts and the
request fails with `devcontainer_untrusted_folder`; native clients pass the
folder's trust decision, as for Git. `config` must be one of the `path`s
`remote.devcontainerConfigs` lists for the folder, otherwise
`invalid_request`; without it the CLI searches the folder itself. Core runs
`devcontainer up --workspace-folder <folder> [--config <folder>/<config>]`,
adding `--docker-path podman` after `up` for `engine: "podman"`, on this
machine or selected WSL distribution, for at most one hour. `runtime.engine`
must match `engine`. Build, name inspection and subsequent connection must use
the same target; WSL requires the Linux CLI inside that distribution. Each line the CLI
logs to standard error is sent as a `{ type: "devcontainerOutput", text }`
event, redacted, at most 4096 bytes per event and 2 MiB in all; after that
one `{ type: "devcontainerOutput", truncated: true }` event follows and later
lines are dropped. The log is shown, never logged.

The result is the last line of standard output that is a JSON object with an
`outcome`:

- `success`: `container` is `{ engine, runtime?, container, containerId, user?,
  workspaceFolder }`. `containerId` is the CLI's container id, `container` the
  name `<engine> inspect --format '{{.Name}}'` gives within 15 seconds
  (without Docker's leading `/`), or the id when it gives none, `user` the
  configuration's `remoteUser`, `runtime` the unchanged explicit target (absent
  for legacy requests), and `workspaceFolder` the absolute
  `remoteWorkspaceFolder` to open. A container id that is not a container
  name, a user `exec` cannot take, or a folder that is not absolute is
  `parse_failed`, and so is a successful exit without a result line.
- `error`, or no result line with a failed exit: `container` is absent and
  `diagnostics` holds the end of the CLI's log followed by its `message` and
  `description`, redacted, for display.

A missing CLI is `runtime_missing`; any other field is `invalid_request`
("Invalid dev container start request"), so a request cannot add mounts or
pick the program; cancellation and the bound are `cancelled` and
`timed_out`. The up command saves no Lithe connection record; the upstream CLI
owns its container and project lifecycle effects.

#### Remote workspace preferences

The settings page "Tools › Remote Workspace" edits three values that apply to
every connection. Native clients keep them in one machine-local document,
read it, and publish the `document` an edit returns atomically, as for the
saved connections; Core validates the document, applies every edit and
tells what each automatic value resolves to.

`remote.preferences` accepts `{ document: string|null, homeDirectory? }`
and returns `{ preferences, ssh, reconnect, reverseForwarding, storage,
sshConfig? }`:

- `preferences` is `{ sshProgram, reconnectLimitSeconds,
  allowReverseForwarding, closePrograms }`, the stored values; `null` is
  automatic.
- `ssh` is `{ source, path, status }`, the OpenSSH client every connection
  starts. `source` is `setting` for a stored program and `automatic`
  otherwise, which is the first executable `ssh` (`ssh.exe` on Windows) in an
  absolute directory of Core's `PATH`. `path` is that program, or `null` when
  automatic finds none; then the system looks `ssh` up when it starts.
  `status` is `found`, `missing` or `notExecutable`; a stored program that
  disappeared is reported, not refused, so the page can show it.
- `reconnect` is `{ source, limitSeconds, delaysMilliseconds }`: how long a
  workspace whose connection dropped keeps reconnecting (automatic: 60
  seconds) and the pauses before each attempt. Pauses start at one second,
  double up to 30 seconds and add up to the limit; the last one is shortened
  to fit. A limit of 0 never reconnects, so the list is empty. Clients wait
  these pauses and decide nothing else about the schedule.
- `reverseForwarding` is `{ source, allowed }`: whether the ports page may
  start reverse forwards (automatic: not allowed), because every user of the
  host can reach the local port one opens.
- `closing` is `{ source, programs, idleTimeoutSeconds }`: what happens to
  the processes and terminals still running on the host when a window closes
  its connection. `programs` is `ask` (automatic: the client asks every
  time, and may offer to remember the answer), `end` or `keep`. Nothing
  keeps running on a host, or ends, without the user deciding.
  `idleTimeoutSeconds` (600) is how long the host keeps a session whose
  connection was lost and whose programs nobody kept; the server sets it and
  no document changes it.
- `storage` is `{ relativePath: "remote/preferences.json", maximumBytes:
  16384 }`.
- `sshConfig` is `{ path, exists }` for `.ssh/config` below `homeDirectory`,
  returned only with one, for the page to show and open. A relative home is
  `invalid_request` with `{ field: "homeDirectory", reason: "relative" }`.

`remote.editPreferences` accepts `{ document }` with exactly one of:

- `sshProgram: { path: string|null }` stores the trimmed absolute path of an
  existing executable file, or makes the program automatic with `null`.
- `reconnectLimit: { seconds: number|null }` stores 0 to 3600 seconds, or
  makes the limit automatic with `null`.
- `reverseForwarding: { allowed: boolean|null }` allows or refuses reverse
  forwards, or makes the switch automatic with `null`.
- `closePrograms: { programs: "ask"|"end"|"keep"|null }` stores the closing
  choice, or makes it automatic with `null`.

The result is `{ changed, document: string|null }`; an unchanged edit
returns a `null` document and must not create a source. No field or more
than one is `invalid_request` with `{ field: "operation", reason: "invalid"
}`; a refused value is `invalid_request` with `{ field, reason }`, where
`field` is `sshProgram` or `reconnectLimitSeconds` and `reason` is
`invalid` (empty, surrounding spaces or control characters), `tooLong`
(over 4096 bytes), `relative`, `missing`, `notExecutable` or `outOfRange`.

A document of more than 16 KiB, that cannot be decoded, has unknown fields
or another version than 1, or holds a value an edit would refuse other than
a missing or not executable program is `parse_failed` with the same
`details`. The document omits automatic values.

Native clients keep the document below their platform user-preference
directory, never on a host, in a workspace or in an installed package. This
user-settings resource does not affect code signatures or update deltas.

#### Remote connections that stay open

`remote.connect` takes `{ connection, servers: [{ target, path, sha256 }],
serverVersion, installRoot?, resume? }`. `servers` are the read-only server builds the
host ships, by Rust target; `sha256` is the build's SHA-256 as 64 hexadecimal
digits, taken from the manifest the application ships and signs with the
builds, never computed from the file Core is about to send. `installRoot`
defaults to `$HOME/.lithe-server`. One OpenSSH process probes the host, then
Core reads the build for the host's platform once and compares it with its
`sha256`; the bytes it checked are the bytes it sends. The host keeps an
installed server only when its own `sha256sum` or `shasum` computes that
SHA-256; otherwise it receives the build through the same stream, checks it
the same way (a host with neither tool checks the size and `--identity`, and
never reuses that upload), and starts it, so the user authenticates once.
Prompts are relayed as for `remote.probe`.

While it connects, Core emits `remoteStage` events on the request's event
channel, so the window can show the steps: `{ stage: "authenticated" }` once
the host's shell prints its first line, `{ stage: "platformChecked" }` once
the shell reported its platform, `{ stage: "uploading", sentBytes,
totalBytes }` when a build starts to be sent and after each part of at most 256 KiB,
and `{ stage: "installed", uploaded }` once the server is in place, where
`uploaded` tells whether a build was sent now. Stages only move forward; a
failed attempt stops after the last stage reached, so a host without a
matching build stops after `platformChecked`. The result is `{ status, session,
host, diagnostics }`; `session` is `{ id, uploaded, hostName, userName,
homeDirectory, windowsInterop, sessionKey, sessionToken, sessionBinding?,
resumeConsumed, resumed, keptPrograms }`
and is set only for `connected`. A host without a matching build is
`unsupportedPlatform` and nothing is uploaded. `windowsInterop` is the host
capability of the same name from the remote workspace protocol: `true` or
`false` on WSL, `null` elsewhere. It is for display only; a WSL host gets no
more trust than any other.

The server runs a persistent session (`--connect <sessionKey>`, with
`--state-dir <installRoot>` when one is given), so what it runs survives the
connection. `sessionKey` names that session and `sessionToken` is the secret
that attaches to it again; the client stores the token like a password and
never logs it. To attach to a session an earlier connection kept, pass
`resume: { key, token, binding? }` with the values it returned. The opaque
64-hexadecimal `sessionBinding` binds the explicit transport chain, the actual
OpenSSH-authenticated host name, port, account, peer address and host-key
fingerprint, and the final server's account-local state identity. Before sending
an old key or token, the same connection must produce an identical binding.
Legacy records without a binding, a changed target, or unavailable evidence
start a fresh session without sending the old credentials. `resumeConsumed`
tells the native credential store whether Core attempted those credentials;
only then may it remove the old record. A mismatched record remains available
for the original target. `resumed` tells whether
this connection attached to it; `keptPrograms` lists the processes and
terminals it still runs, as `remote.runningPrograms` does, and is empty for
a new session. When the host refuses the token, because the session ended
and another took its key, Core connects once more without `resume`, so the
user authenticates again but is never locked out; that connection reports
`resumed: false` and a new key and token. A key that is empty, longer than 64
characters or not made of ASCII letters, digits, `.`, `_` and `-`, or a token
that is empty, longer than 128 characters or not hexadecimal, is
`invalid_request` with `{ field: "resume", reason: "invalid" }`, before
OpenSSH or `wsl.exe` starts. A present binding must be 64 hexadecimal characters.

OpenSSH supplies identity evidence on the actual connection, with connection
multiplexing disabled; Core does not pre-read `ssh -G` or weaken the user's
host-key policy. ProxyCommand and ProxyJump connections remain usable, but
unverifiable evidence gives no reusable `sessionBinding` and no automatic
credential recovery. Such a connection also receives a fresh trust identity.
The current private `-E` evidence file bounds reads to 64 KiB but does not bound
OpenSSH's writes; correcting this resource lifetime remains a release blocker.

Instead of `connection`, the request may name a WSL distribution on this
Windows machine as `wsl: { distribution, user? }`, where `distribution` is a
name `remote.listWslDistributions` returned and `user` a Linux account (the
distribution's default user when absent). Core then runs
`wsl.exe --distribution <distribution> [--user <user>] --cd ~ --exec …` from
`%SystemRoot%\System32` in place of OpenSSH, keeping the Windows environment
`wsl.exe` needs and setting `WSL_UTF8=1`; the probe, the checked upload and
the stages are the same. Nothing is relayed through `remote.authRespond`,
because `wsl.exe` asks no questions. An unknown distribution is
`unreachable`; other failures, such as an unknown user, are `failed` with
`wsl.exe`'s message in `diagnostics`: what it printed on standard output,
where it reports its own failures, then standard error, decoded from UTF-16
when it prints that. Trust decisions name
the distribution and the account (`{ wsl: { distribution, user } }` as the
first and only hop).

The request may also name a running container as `container: { engine,
context?, container, user? }`, where `engine` is `docker` or `podman`, `container` a
name or id such as `remote.listContainers` returned, and `user` a user, uid or
`user:group` inside it (the image's default user when absent or empty). Next
to `connection` or `wsl` the container is on that host: the remote command
becomes `<engine> [--context <context>] exec -i [-u <user>] <container> …` there, after the login.
On its own the container is on this machine, and Core starts that command
itself in place of OpenSSH, with its own environment so the engine finds its
service. Core only enters the running container: it never starts, creates or
reconfigures it, mounts directories into it or asks for more rights than the
engine CLI has. The probe, the checked upload into the container's `$HOME`
and the stages are the same, and nothing is relayed through
`remote.authRespond` for the engine. When the engine gives up before the
server starts, a container that does not exist, is not running or is paused,
and an engine whose service does not answer, are `unreachable`; a service
socket the user may not open is `failed`, not `authenticationFailed`, even
over SSH; and other failures are `failed` with the engine's message in
`diagnostics` (or `<engine> exited with status <code>` when it printed
nothing). The connection log's `transport` is `container`, `ssh-container` or
`wsl-container`, without the container's name. Trust decisions name the
container after the other hops, as `{ container: { engine, program,
context?, container, user? } }`, so a decision never carries over to another container,
Docker context or account. A context follows the runtime target's Docker-only
validation. Explicit-context identities use `docker[context]:[user@]container`;
omitting it preserves the original `engine:[user@]container` identity and behavior.
For a runtime with `wsl`, clients also pass `wsl: { distribution }` on connect,
so inspection, connection and trust name the same distribution and context.

A request that names both `connection` and `wsl` is `invalid_request` with
`details` `{ field: "wsl", reason: "invalid" }`, and one that names none of
`connection`, `wsl` and `container` `{ field: "connection", reason:
"required" }`. A malformed connection, a distribution that is empty, longer
than 64 bytes or not a WSL distribution name, a user that is longer than 32
bytes or not a Linux login name, a container that is empty (`{ field:
"container", reason: "required" }`), longer than 128 bytes or not a container
name, a container user that is longer than 64 bytes, starts with `-` or holds
other characters than letters, digits and `_.:-` (`{ field: "user" }`), an
unknown `engine` or field, an unknown `target` or a `sha256` that is not 64
hexadecimal digits is `invalid_request`, before OpenSSH, `wsl.exe` or the
engine starts. A missing `ssh`, `wsl.exe` or local engine CLI is
`runtime_missing`. When the build for the host's platform cannot be
read or its SHA-256 differs, the attempt ends as `remote_server_invalid`
without sending anything; `details` says which of the two happened and, for a
mismatch, the SHA-256 Core computed, but never the path. Cancellation and the
five-minute bound are `cancelled` and `timed_out`.

Core keeps an open connection until `remote.disconnect` (`{ sessionId,
programs? }`, returning `{ closed, kept }`) or until the host process exits;
ending it terminates the OpenSSH or `wsl.exe` process tree. `programs` is
`end` (the default), which ends the host session with every process and
terminal it runs, or `keep`, which tells the host to keep them and leaves
without ending the session; a later `remote.connect` with `resume` finds
them. `kept` tells whether the host keeps them: it is `false` for `end`, for
an unknown or closed connection (`closed: false`) and when the host could not
be told, whose programs then end like those of a client that crashed. A
session nobody kept, such as one whose client crashed or lost its network,
ends with its programs once the server's idle timeout (ten minutes) passes
without a client; one whose programs were kept lasts until they end. `remote.closeAll` (no payload, returning
`{ closed }` with the number of connections) ends all of them; the host calls
it while quitting because exiting without it can leave the OpenSSH tree and
the remote server running. Every session id is new, so when a connection
leaves Core — through `remote.disconnect`, `remote.closeAll`, or a broken link
that makes a request return `connection_closed` — Core also drops the search
indexes built through it, including one a request that still held the
session was building; the client does not call
`workspace.searchIndex.invalidate` for them, and cannot once the session is
gone. Requests over it take `sessionId`:

| Command | Request | Result |
| --- | --- | --- |
| `remote.readDir` | `{ sessionId, path }` | the remote protocol's `fs.readDir` result |
| `remote.readFile` | `{ sessionId, path }` | `{ data (base64), size, modifiedMs, revision? }`; files over 16 MiB are `not_supported` |
| `remote.writeFile` | `{ sessionId, path, data, expected?, root? }` | `{ status: "saved", size, modifiedMs, revision? }` or `{ status: "conflict" }` |
| `remote.hostRequest` | `{ sessionId, method, params }` | the finite host method's result, including JSON `null` |
| `remote.hostInfo` | `{ sessionId }` | the original connection's handshake `host`, including OS, architecture, home and features |
| `remote.uploadFile` | `{ sessionId, sourcePath, path, sha256, mode }` | verified `{ size, sha256 }` |
| `remote.runWatch` | `{ sessionId, params: { root, excludeNames? } }` | waits until root removal or cancellation; relays `watch.started`, `watch.changed`, `watch.error` |
| `remote.runProcess` | `{ sessionId, params: { argv, cwd?, scopedCwd?, environment?, env?, pipeStdin?, label? } }` | leader exit; relays `process.started`, `process.output`, `process.exit`. Use `scopedCwd: { root, path }` in place of `cwd` for a workspace-scoped spawn. An empty `path` selects the root. |
| `remote.attachProcess` | `{ sessionId, processId }` | leader exit; relays `process.attached` (`{ processId, truncated }`), `process.output`, `process.exit` |
| `remote.runTerminal` | `{ sessionId, params: { argv?, cwd?, scopedCwd?: { root, path }, environment?, env?, unsetEnv?, columns, rows, label? } }` | leader exit; relays `terminal.started`, `terminal.output`, `terminal.exit` |
| `remote.captureProcess` | `{ sessionId, params, timeoutMilliseconds, maxOutputBytes }` | base64 `stdout`, `stderr`, nullable `exitCode` and `signal` |
| `remote.runningPrograms` | `{ sessionId }` | `{ programs: [{ kind, id, argv, label, runningMs }] }`, processes first; `kind` is `process` or `terminal`, `label` the one the program started with or `null` |
| `remote.endPrograms` | `{ sessionId, programs? }` | `{ ended }`: every running process gets `SIGTERM` for its process session and every terminal hangs up, or only those `programs` (`[{ kind, id }]` as `remote.runningPrograms` listed them) names; one that ended in the meantime or is not running is not counted, one that ignores the signal is still listed |

`remote.writeFile` replaces the file atomically on the host. With
`expected` (`{ size, modifiedMs, revision? }` from the read) a changed file is a
`conflict`; without it the file must not exist yet. A missing path is
`workspace_not_found`, a denied one `permission_denied`. A broken connection
fails with `connection_closed` and is forgotten, so the host reconnects; an
unknown or closed `sessionId` is also `connection_closed`.

Editor saves send `root`, the workspace's absolute host root. The host must
advertise `guardedWrites`; otherwise Core returns `not_supported` without
sending an unscoped write. Descendant directory and leaf symlinks, path escapes
and `..` are refused. General explicit host writes without `root` retain their
existing outside-workspace and leaf-link behavior. The opaque `revision` is
returned unchanged from the opened host file and compared exactly. Cooperating
Lithe daemons serialize saves and recheck after staging; an external writer
that ignores their advisory lock still has the final check-to-rename window.
See the [remote protocol](remote-workspace-protocol-v1.md) for the path and
conflict-protection limits.

`remote.readFile` applies a cumulative 16 MiB decoded-content limit and a
120-second overall read deadline, with each chunk limited to 30 seconds.
Cancellation is checked between chunks and at most every 50 ms while waiting
for a reply; dropping a pending chunk withdraws unsent work and ignores late
replies without closing the connection. The read validates chunk progress, EOF
and file revisions, rejecting a changed file instead of returning mixed content.
It does not perform a preliminary uncancellable `stat` outside that deadline.

`remote.hostRequest` accepts finite filesystem, environment and port queries,
`server.state` (what still runs, with the `label` given at start, so the host
can ask before closing a window), plus controls of existing processes and
terminals. Creating a watch, process,
terminal, walk or tunnel through that command is `invalid_request`; creation
requires an owner that subscribes before sending the start request. Streamed
Core events use `{ type: "remote", event, params }`. Resource IDs are allocated
by Core and replace any caller-supplied ID. Startup output is bounded to 8 MiB.
Cancellation, invalid event data and disconnect release the subscription and
stop the host resource with a two-second cleanup deadline.
That deadline bounds the client's wait, not ownership: when creation has not
published yet, the host records teardown against the pending resource ID and
the creating worker cleans it after publication. A rejected or timed-out close
worker cannot turn an already accepted cancellation into an orphaned resource.

`remote.connect` that resumes a persistent session (`resumed: true`) asks
the host once for the events after the last one this Core received over the
session, then keeps the output and exit of every process an earlier
connection started until a caller attaches to it. `remote.attachProcess`
takes those events, then relays the live ones; the request owns the process
from then on exactly like the `remote.runProcess` that started it, so
cancelling it ends the process. A run window that showed the process before
the connection dropped attaches with the `processId` from its
`process.started`; a kept program listed in `keptPrograms` or by
`remote.runningPrograms` attaches with its `id`. `process.attached` comes
first, and `truncated: true` means output between what the caller already
showed and the first relayed event may be missing: this Core was restarted
since, the host dropped events past its retention limit, or more than 4 MiB
of one process's output (16 MiB together) waited for an attach, in which
case the oldest output went first. Exit events are never dropped. A process
that exited while the connection was down ends the request at once with its
replayed output and exit.

`remote.attachProcess` fails with `remote_process_gone` when the connection
did not resume a session, the process ended before the events this Core
received, or an earlier attach of it already ended; with
`remote_process_attached` when another request receives it, the
`remote.runProcess` that started it or an earlier `remote.attachProcess`.
Neither changes the process. Terminals and watches are not reattached.

Watch startup emits `watch.started` before buffered changes. The caller rescans
on startup, `overflow`, or watch error; `ROOT_REMOVED` ends the call. Watch paths
remain absolute host paths until the native adapter maps the owning workspace
back to placeholder URLs. A limit error preserves the partially working watch
and requests a rescan. Process capture requires a 1–30,000 ms deadline and
1–8 MiB output budget, rejects open stdin, and owns cleanup on overflow/timeout.

`remote.uploadFile` reads a native absolute regular file and streams it to the
specified host using the optional `upload` feature. It verifies source size,
chunk acknowledgements and the commit receipt; failure attempts an uncancelled
abort with a two-second deadline. Each host call has a 30-second deadline, while
the host imposes the five-minute staging lifetime. This command does not approve
plugin code: the platform package adapter validates trust, version, manifest and
target architecture before invoking it. Target publication never overwrites.
Successful upload ownership transfers to the caller, which removes its run
snapshot after the process has ended. The native source and installation remain
read-only. See the staged upload limits in `remote-workspace-protocol-v1.md`.

Plugin deployment requires both `upload` and `runDirectories` host features.
Through `remote.hostRequest`, `fs.createRunDirectory` accepts a caller-generated
`directoryId` and returns a fresh host `path`; `fs.releaseRunDirectory` accepts
the same identity and is idempotent. Allocation may finish after Core cancellation,
but the host owns it and orders a subsequent release after pending creation.
The platform retains the original connection and the identity before allocation,
releases after process destruction, and never falls back to unchecked `fs.remove`.
Nonpersistent disconnect or session termination also collects full snapshots;
persistent disconnect retains them until explicit release, shutdown or idle expiry.
Forced server termination recovery remains unsupported, rather than risking
deletion of inputs used by surviving processes.

#### Remote port forwards

The ports page runs three kinds of forwards over one connection:

- a **local** forward listens on this machine and reaches a TCP port as the
  remote host sees it;
- a **host** forward makes the host listen on a port and connect every
  accepted connection to another server itself, as `ssh -L` on a jump host
  does; the bytes never cross the connection;
- a **reverse** forward makes the host listen on its loopback interface and
  brings every accepted connection back to a port on this machine's loopback
  interface, as `ssh -R 127.0.0.1:…` does.

The page lists candidates with `remote.hostRequest` and `ports.listening`
(`{ ports: [{ address, port, pid?, process? }] }`, one entry for each address
and port; `pid` and `process` only when the server's user can inspect the
owning process). Forwards belong to one connection:

| Command | Request | Result |
| --- | --- | --- |
| `remote.startForward` | `{ sessionId, targetHost, targetPort, localPort?, allowNonLoopbackTarget? }` | `{ forward, created }` |
| `remote.startHostForward` | `{ sessionId, targetHost, targetPort, listenPort?, allInterfaces?, allowNonLoopbackTarget? }` | `{ forward, created }` |
| `remote.startReverseForward` | `{ sessionId, localPort, listenPort?, preferences }` | `{ forward, created }` |
| `remote.stopForward` | `{ sessionId, forwardId }` | `{ stopped }` |
| `remote.forwards` | `{ sessionId }` | `{ forwards }`, by `id` |
| `remote.parseForwardAddress` | `{ text }` | `{ targetHost, targetPort, scheme?, path? }` |

A forward is `{ id, kind, localHost?, localPort?, requestedLocalPort?,
localPortChanged, hostListenHost?, hostListenPort?, requestedHostPort?,
allInterfaces, targetHost?, targetPort?, loopbackTarget, connections,
failedConnections }`. `kind` is `local`, `host` or `reverse`; a field that
does not apply to the kind is absent:

| Kind | Listens on | Reaches |
| --- | --- | --- |
| `local` | `localHost:localPort` | `targetHost:targetPort` as the host sees it |
| `host` | `hostListenHost:hostListenPort` | `targetHost:targetPort` as the host resolves it |
| `reverse` | `hostListenHost:hostListenPort` (always `127.0.0.1`) | `localHost:localPort` (always `127.0.0.1`) on this machine |

`connections` counts accepted connections and `failedConnections` those
that could not reach their target (always 0 for a local forward).

- **Target.** `targetHost` is an IP address (IPv6 with or without brackets)
  or a host name the remote host resolves, such as `localhost`. A wildcard
  address (`0.0.0.0`, `::`), as `ports.listening` reports a program that
  listens on every interface, becomes the host's loopback address of the
  same family; `targetHost` in the result is the address sent to the host.
  A malformed host or port `0` is `invalid_request` with `details.field`
  (`targetHost`, `targetPort`, or `localPort` for a reverse forward's port
  `0`).
- **Typed address.** `remote.parseForwardAddress` reads what the user typed
  into the page, without a connection and without resolving anything: a
  port alone (`3000`, on `localhost`), `host:port` with brackets around an
  IPv6 address, or a URL `scheme://host[:port][/path][?query][#fragment]`.
  A URL without a port uses its scheme's (80 for `http` and `ws`, 443 for
  `https` and `wss`); any other scheme must name the port. `targetHost` has
  no brackets and names are in lower case; `scheme` and `path` (what follows
  the host and port, absent when empty or `/`) come only from a URL or an
  address with a path, so the page opens the forwarded address the same
  way. A refused address is `invalid_request` with `details` `{ field:
  "text", reason }`, where `reason` is `empty`, `tooLong` (over 2048 bytes),
  `malformed` (white space or a control character inside), `scheme`,
  `credentials` (a user name or password, refused rather than kept),
  `host` or `port`.
- **Confirmation.** A target outside the host's loopback interface reaches
  another machine through the host, so it starts only with
  `allowNonLoopbackTarget: true`, which the native client sets after the
  user confirmed that target. Without it the request fails with
  `forward_target_not_confirmed` and nothing starts. `loopbackTarget` tells
  the two apart in the list. The rule is the same for host forwards.
- **Local port.** The forward listens on `127.0.0.1`. `localPort` (absent or
  `0` for a free one) is used when no local program accepts connections on
  it, on `127.0.0.1` or `::1`; otherwise the forward listens on a free port,
  `requestedLocalPort` keeps the asked one and `localPortChanged` is `true`.
  A local port that cannot be opened at all is `unknown` with
  `details.io`.
- **Host port.** Host and reverse forwards listen on the host port
  `listenPort` (absent or `0` for one the host chooses) and never move to
  another one: a port another host program uses is
  `forward_host_port_in_use`, and one the host refuses, such as a port below
  1024 for an unprivileged user, is `forward_host_port_denied`. A host
  forward listens on the host's loopback interface unless `allInterfaces` is
  `true`; native clients ask the user every time and never remember it,
  because every machine that reaches the host can then use the port. A
  server that cannot listen is `forward_host_unsupported`.
- **Reverse forwards are off by default.** `remote.startReverseForward`
  takes the current remote preferences `document` as `preferences` and is
  `reverse_forward_disabled` unless they allow reverse forwards; native
  clients also ask the user before each one starts. The local side only ever
  connects to `127.0.0.1`, then `::1`, so a host user cannot reach the local
  network through it.
- **Once per rule.** Starting a rule that already runs returns that forward
  with `created: false`, so a repeated click opens no second port: a local
  forward by target, a host forward by host port (or any port when none is
  asked), interfaces and target, a reverse forward by host port and local
  port. A connection keeps at most 64 forwards of all kinds together; one
  more is `forward_limit_reached` with `details.maximum`.
- **Lifetime.** `remote.stopForward` closes the port the forward listens
  on; connections it already accepted run until either side closes them,
  except a host forward's, which the host closes with its port. An unknown
  id returns `stopped: false`. `remote.disconnect`, `remote.closeAll` and a
  lost connection close every port the connection opened on either side,
  and a reconnect reopens none of them by itself: the native client calls
  `remote.restoreForwards` (see "Remote port records"). Requests on a
  connection whose session ended are `connection_closed` and forget it, as
  for the other commands.

#### Remote workspace trust

A remote workspace is trusted, kept in safe mode or undecided, as a local
one is (see "Global SDK registrations without an open project"), but its
decisions are separate and never carry over. They are keyed by the
connection's **target** and the workspace's **real path** on the host:

- The target is `{ hops, userId?, identity? }`. Each hop keeps only what chooses where
  it ends: `{ ssh: { destination, port?, portOption?, user?, proxyJump? } }`
  (the first `Port`, `User` and `ProxyJump` options, as ssh uses them) or
  `{ container: { engine, program, container, user? } }`. Keys, timeouts,
  keep-alive, working directories and environment are not part of it.
  `userId` is the server's numeric account from `server.hello`. `identity` is
  the verified session binding described above, or a fresh connection-local
  identity when that binding is unavailable. Legacy targets without it remain
  readable and revocable but cannot authorize new connections. Targets match
  exactly: another host, account, port, route or container asks again, and so
  does a spelling that may reach the same account, such as `dev@box` against
  `box` with `User=dev`.
- The real path is the host's `fs.realPath` of the workspace root, so a
  symbolic link opens the decision of the folder it points to.
- Local workspaces never inherit remote decisions and the reverse; a
  "trust every workspace" setting applies to local workspaces only.

`remote.workspaceTrust` accepts `{ document: string|null, sessionId?,
workspace? }`; `sessionId` and `workspace` (an absolute host path as opened)
come together. It returns `{ document, storage: { relativePath:
"toolchains/remote-trust.json", maximumBytes: 262144 }, projectCodeAllowed?,
workspaceTrust? }`, where `document` is the validated
`{ version: 1, targets: [{ target, label?, trustedWorkspaces?,
distrustedWorkspaces?, trustedLocations? }] }`, sorted by target. With a
workspace, `workspaceTrust` is `{ state, workspace, location, offeredLocation,
target }` and `projectCodeAllowed` is `state == "trusted"`. As for local
workspaces, an explicit decision applies first, then a trusted location of
the same target containing the real path. `offeredLocation` is the parent
folder, or `null` when that is `/`: a host's root is never offered and never
accepted as a location.

`remote.editWorkspaceTrust` accepts `{ document, decision }` or
`{ document, revoke }`:

- `decision: { sessionId, workspace, trusted, location?, label? }` resolves
  the target and the real path over the session, like `remote.workspaceTrust`,
  and records one decision: `trusted: true` moves the workspace to
  `trustedWorkspaces`, `false` to `distrustedWorkspaces`, and `location: true`
  also adds `offeredLocation` to `trustedLocations`. `location` with
  `trusted: false`, or without an offered location, is rejected. `label` is
  the connection name shown with the target's decisions (at most 128
  characters, no control characters); it never affects matching.
- `revoke: { target, list, path }` removes one entry, where `list` is
  `trustedWorkspaces`, `distrustedWorkspaces` or `trustedLocations`, and works
  without a connection to the target. A target without entries is dropped;
  removing an absent entry changes nothing.

The result is `{ changed, document: string|null, decisions }`. An unchanged
edit returns a `null` document and must not create a source. There is no
operation that trusts every remote workspace or host.

Bounds: 256 KiB per document, 64 targets, 256 entries per list, 8 hops, and
normalized absolute host paths of at most 4096 bytes (no empty, `.` or `..`
component, no trailing `/`). A document that cannot be decoded, has duplicate
keys, unknown fields, another version, a target listed twice, the same path
trusted and distrusted, or `/` as a location is `parse_failed` with
`details.field`; a malformed request, a refused decision or a full list is
`invalid_request` with `details.field`. A missing workspace is
`workspace_not_found`, a closed session `connection_closed`, and a host real
path that is not normalized `parse_failed`.

Native clients keep the document below their platform user-preference
directory, never on the host, in a workspace or in an installed package: a
marker on the host could be written by the project or other users. They retain
the exact bytes, verify them before atomic publication and reread after Save,
as for `toolchains/global.json`. The file is separate from that document so
hosts that predate remote trust still read theirs. This user-settings resource
does not affect code signatures or update deltas.

#### Remote port records

The ports page remembers what the user set by hand when a remote workspace
closes or its connection drops, so the next connection to the same workspace
shows it again. Records are keyed like workspace trust, by the connection's
target and the workspace's real path on the host, and never carry over to
another host, account, container or folder.

| Command | Request | Result |
| --- | --- | --- |
| `remote.portRecords` | `{ document, sessionId, workspace }` | `{ records, workspace, storage: { relativePath: "remote/ports.json", maximumBytes: 262144 } }` |
| `remote.editPortRecords` | `{ document, sessionId, workspace }` and one of `port`, `removePort`, `rule`, `removeRule` | `{ changed, document: string\|null, records }` |
| `remote.restoreForwards` | `{ document, sessionId, workspace }` | `{ forwards }` |

`document` is the current text of the source, `null` when there is none, and
`workspace` the absolute host path as opened; the result's `workspace` is its
real path. `records` is `{ ports, rules }` of that workspace:

- A **row** is `{ host?, port, added?, label?, localPort?, forwardTarget?,
  confirmedTarget? }`, one for each port on each address. `host` is absent
  for the host's own loopback address, which `localhost`, `127.0.0.1`, `::1`
  and the wildcard addresses all name; otherwise it is an IP address in
  canonical form or a name in lower case. Rows are ordered by port, then by
  host, the loopback row first.
  - `added: { host, scheme?, path? }` is the address the user added the row
    with, as `remote.parseForwardAddress` read it and for the same row. Its
    path keeps no query and no fragment, which can carry an access token
    such as Jupyter's `?token=`; the native client keeps the full address in
    memory only.
  - `label` is 1 to 64 characters without control characters;
    `localPort` is the local port the user chose (absent uses `port`).
  - `forwardTarget` is the target of the local forward the user started for
    the row and has not stopped, as `remote.forwards` lists it; it must name
    the row's address. `confirmedTarget: true` keeps the user's confirmation
    of a target outside the host's loopback interface; it is dropped for a
    loopback target and without `forwardTarget`, so stopping the forward
    forgets it.
- A **rule** is a forward that listens on the host, `{ kind: "host",
  listenPort?, targetHost, targetPort, label? }` or `{ kind: "reverse",
  listenPort?, localPort, label? }`, in the order the user added them.
  `listenPort` `0` is stored as absent. There is no `allInterfaces`: listening
  on every host interface is asked at each start and never remembered.

`remote.editPortRecords` applies one change: `port` replaces the row it names
and removes it when nothing is left to remember; `removePort: { host?, port }`
forgets a row, any spelling of its host accepted; `rule` adds a rule or
renames the same rule (rules that differ only in their labels are the same);
`removeRule` forgets the same rule whatever its label. Removing an absent row
or rule changes nothing. An unchanged edit returns a `null` document and must
not create a source. The workspace edited last comes first; a workspace with
nothing left is dropped.

`remote.restoreForwards` starts again, in row order, the local forward of
every row with a `forwardTarget`, each as `remote.startForward` would with
the row's `localPort` (or `port`) and `allowNonLoopbackTarget` set to its
`confirmedTarget`. Each entry of `forwards` is `{ host?, port }` with either
`{ forward, created }` or `{ error }`, the error `remote.startForward` would
have returned, such as `forward_target_not_confirmed`; one failure does not
stop the others. A forward that already runs returns `created: false`. Rules
never start this way: host and reverse forwards ask the user at each start.

Bounds: 256 KiB per document, 64 workspaces, 128 rows and 64 rules per
workspace. Unlike trust decisions the records are a convenience: past 64
workspaces, or when the document would outgrow 256 KiB, the workspace edited
longest ago is dropped instead of refusing the edit. A full workspace refuses
a new row or rule. A document that cannot be decoded, has duplicate keys,
unknown fields (`allInterfaces` included), another version, more than 64
workspaces, a workspace, row or rule listed twice, or a value an edit never
writes is `parse_failed` with `details.field`. A malformed request, none or
more than one change (`details.field` `change`), a refused row or rule, or a
full list is `invalid_request` with `details.field`. A missing workspace is
`workspace_not_found`, a closed session `connection_closed`, and a host real
path that is not normalized `parse_failed`.

Native clients keep the document below their platform user-preference
directory, next to the remote preferences and the saved connections, never on
the host, in a workspace or in an installed package. They retain the exact
bytes, verify them before atomic publication and reread after Save, as for
`toolchains/remote-trust.json`. The document holds no secret; Core never logs
its addresses. This user-settings resource does not affect code signatures or
update deltas.

### Git patch discovery and rebase amendment preconditions

`git.patchExport` accepts optional `metadataOnly` (default false). In metadata
mode it returns candidate file counts and rename identities with empty `patch`
and zero `byteLength`, independently of patch text encoding and exchange size.
See [Patch exchange](git-patch-exchange.md) and its metadata fixture.

For Shelf capture, `git.patchExport` also accepts `includeUntracked: true` only
with `source: "unstaged"`. It snapshots the real index and exports the selected
working files, including untracked additions, relative to that index. The real
index remains unchanged. The default false retains tracked-only unstaged export;
`workingTree` remains HEAD-based. See the same contract and its
`unstagedWithUntrackedRequest` fixture.

`git.rebaseControl` requires `expectedHead` when `amendMessage` is present.
Missing or stale HEAD rejects the amendment before writing; plain Continue,
Skip and Abort do not require this field. Both products must send the HEAD
reviewed by the amendment editor. See [Rebase sessions](git-rebase-session.md).

Operation `rangeFormatting` (`textDocument/rangeFormatting`) formats the
required `range` and is offered when the server declares
`documentRangeFormattingProvider`, as the `rangeFormatting` feature. Its result,
like `formatting`, is `{ edits }`. Both formatting operations accept optional
`formattingOptions`, an object of LSP `FormattingOptions`: `tabSize` (integer
1-1024), `insertSpaces`, `trimTrailingWhitespace`, `insertFinalNewline`,
`trimFinalNewlines` (booleans), and other keys whose values are boolean,
integer or string. Supplied values are merged over the defaults `tabSize: 4`,
`insertSpaces: true`, `trimTrailingWhitespace: true`, `insertFinalNewline: true`,
`trimFinalNewlines: true`, so omitting the field keeps the previous behaviour.
Invalid values fail with `invalid_request`.

The `featuresChanged` event carries `completionOptions:
{ triggerCharacters: string[], allCommitCharacters: string[] }` whenever the
`completion` feature is offered: the de-duplicated union of the server's
`completionProvider` and its dynamic `textDocument/completion` registrations
(empty arrays when none are declared). The event is re-sent when registrations
change them. Hosts use it, not a hard-coded list, to send
`completionContext.triggerKind = 2`. Whenever `signatureHelp` is offered,
`featuresChanged` likewise carries `signatureHelpOptions:
{ triggerCharacters: string[], retriggerCharacters: string[] }`, aggregated across
`signatureHelpProvider` and dynamic `textDocument/signatureHelp` registrations.

Operation `signatureHelp` (`textDocument/signatureHelp`) requires `uri` and
`position` and accepts optional `signatureHelpContext` (`triggerKind` `1`..`3`,
one-character `triggerCharacter` when `triggerKind = 2`, `isRetrigger`, and
`activeSignatureHelp`, which may be a previously normalized Core `SignatureHelp`
result). Its normalized result is `{ signatureHelp: null }` when no signature is active, or
`{ signatureHelp: { signatures, activeSignature, activeParameter } }` (capped at 32 signatures,
128 parameters per signature, 512-character single-line labels, and 2048-byte
documentation). Each parameter is normalized from either a substring label or
UTF-16 `[start, end]` offsets into
`{ label, utf16Start, utf16End, byteStart, byteEnd, documentation, isMarkdown }`,
and the original `activeSignature` / `activeParameter` selections are mapped to
the retained entries. Missing or out-of-range indices select the first retained
entry when one exists. The legacy top-level `activeParameter` is used only for
the active signature when that signature has no `activeParameter` of its own.

Operation `inlayHints` (`textDocument/inlayHint`) sorts hints stably by
`(line, utf16Column)`, trims labels to single-line text of at most 48 characters
(with `…`), caps tooltips at 2048 bytes, and keeps at most 8 hints per line and
512 hints per viewport request. When a static or dynamically registered provider
advertises `resolveProvider`,
`featuresChanged` includes `inlayHintResolve` and `resolveInlayHint` (`inlayHint/resolve`)
resolves a single hint (`{ hint }`). Pass back the normalized hint with its optional
`resolvePayload` for this operation. Core uses that bounded original hint (at most 16 KiB)
to keep the language server's original label parts, position and data. Hints that
exceed the resolve limit are displayable without a resolve payload. Core advertises `workspace.inlayHint.refreshSupport`
and forwards `workspace/inlayHint/refresh` as the `inlayHintsRefresh` event after
acknowledging the request with JSON-RPC `null`. Repeated refreshes coalesce until
the host drains the queued event.

When a language server sends `workspace/applyEdit`, Core validates its edit payload,
immediately replies `{ applied: false, failureReason }` for stale versioned targets,
invalid positions or replacement text, non-file URIs, snippet or annotated
edits, or `create`/`rename`/`delete` resource operations. The valid payload is
bounded to 256 target files, 4096 edits and 4 MiB of replacement text. Numeric
versions must match the session's current open documents. Core preserves them in
`documentVersions`, keyed by the same target paths as `changes`. The event is
`workspaceApplyEdit` with `result: { applyEditId, label, changes, documentVersions }`.
The native host rechecks the supplied versions against the synchronized editor
snapshots and validates workspace boundaries. It applies or rejects the edit
using `lsp.planWorkspaceEdit` and `lsp.applyTextEdits`, then answers with
`lsp.applyEditResponse` (`{ sessionId, applyEditId, applied, failureReason? }`).
Eight requests per session may await the host within the session request timeout.
If cancelled or expired before delivery, Core removes the queued edit. After
delivery, `workspaceApplyEditCancelled` carries `result: { applyEditId }` and the
host stops pending work for that ID. The server receives cancellation, timeout,
or shutdown settlement without waiting for a late host response.

Operation `documentSymbols` (`textDocument/documentSymbol`) needs only the
document `uri` and is offered, as the `documentSymbols` feature, when the server
declares `documentSymbolProvider` (statically or by dynamic registration). Core
advertises `hierarchicalDocumentSymbolSupport`. The result is
`{ symbols: DocumentSymbolNode[] }`, always a tree of one shape whichever form
the server answered with:

```json
{ "name": "Foo", "detail": null, "kind": 5, "tags": [], "deprecated": false,
  "range": { "start": { "line": 0, "utf16Column": 0 }, "end": { "line": 9, "utf16Column": 1 } },
  "selectionRange": { "start": { "line": 0, "utf16Column": 6 }, "end": { "line": 0, "utf16Column": 9 } },
  "containerName": null, "children": [] }
```

`kind` is the LSP `SymbolKind` integer. Positions use the same zero-based
`line` / `utf16Column` coordinates as every other Core result. Conversion rules:
a hierarchical `DocumentSymbol[]` keeps its tree (`children` normalized
recursively; a missing `selectionRange` falls back to `range`); a flat
`SymbolInformation[]` (recognized per item by `location`) becomes childless
symbols whose `range` and `selectionRange` are both `location.range` and whose
`containerName` is kept as a hint, since Core does not infer a hierarchy from
names. `deprecated` is true for the legacy `deprecated` flag or tag `1`. Items
lacking `name`, `kind` or a range are dropped; a `null` or non-array result
returns `symbols: []`. Fixture: `rust/fixtures/lsp/document-symbols-v1.json`.

Operation `workspaceSymbols` (`workspace/symbol`) searches the whole workspace
and names no document. Its request takes an optional `query` string (absent means
`""`) and sends `params: { query }`; `uri` is not required. It is offered, as the
`workspaceSymbols` feature, when the server declares `workspaceSymbolProvider`.
The result is `{ symbols: WorkspaceSymbolItem[] }`, where each item is
`{ name, kind, containerName, uri, range }`. `kind` is the numeric LSP
`SymbolKind` or null, `containerName` is nullable, and `range` uses the same
`line` / `utf16Column` shape as other results. Core accepts both a flat
`SymbolInformation[]` (`location` with a `range`) and `WorkspaceSymbol[]`, where
`location` may carry only a `uri`; in that case `range` is null until the
server's `workspaceSymbol/resolve` supplies it, which Core does not call. Items
without `name` or `location.uri` are dropped.

Operation `references` (`textDocument/references`) accepts optional
`includeDeclaration` (boolean), sent as LSP `params.context.includeDeclaration`.
Missing means `true`, the previous behaviour; the usages shown from a
declaration (`lsp.declarationOrUsages`) pass `false` so the language server
leaves the declaration out. Other operations ignore the field.

Operation `documentHighlight` (`textDocument/documentHighlight`) takes a
document `uri` and a zero-based `position` with a UTF-16 column. Core advertises
dynamic registration. The operation is offered when the server declares
`documentHighlightProvider` or dynamically registers the method. The asynchronous
completion carries `{ ranges: [{ start, end, kind? }], truncated }` for occurrences in that document.
Ranges use `line` and `utf16Column` and retain server order, up to 4096 valid
nonempty ranges. Invalid entries are dropped, and a null or non-array result
returns `{ ranges: [], truncated: false }`. Core retains valid optional server
highlight kinds (`1` Text, `2` Read, `3` Write); absent or invalid kinds are
omitted. `truncated` is true only when another valid nonempty range exceeded
the 4096-entry budget.
Fixture: `rust/fixtures/lsp/document-highlight-v1.json`.

Completion requests accept optional `completionContext` with LSP `triggerKind`
(`1` invoked, `2` trigger character, `3` incomplete-list refresh) and
`triggerCharacter` (required and one character for kind `2`). Missing context
means invoked. Core validates and maps this into LSP `params.context`.
Completion results carry `{ items, isIncomplete }`; array and null server results
are complete. The flag is list-scoped and survives empty lists and host provider
merging. Both Monaco adapters set `CompletionList.incomplete` and forward Monaco's
trigger context, so continued typing can request additional candidates instead of
filtering a partial cache. Existing document-version, cancellation and attachment
checks still reject obsolete results. The fixture is
`rust/fixtures/lsp/completion-refresh-v1.json`.

Completion items returned by the LSP client and runtime preserve `insertTextFormat`
(`1` for plain text, `2` for snippets; absent values default to `1`). Hosts retain
this field through completion resolution. Monaco applies snippet text with its
snippet insertion rule so placeholders participate in selection and undo rather

than being inserted as literal source text. The initialize handshake advertises
`completion.completionItem.labelDetailsSupport` and resolve support for
`labelDetails` so language servers attach typed class/namespace labels on
incomplete items. Core forwards `labelDetails` and omits null `data` so
`completionItem/resolve` can still produce import `use`/`import` edits.

### Workspace commit preconditions

`git.commitState` accepts `{ root }` and returns `{ head, branch, indexEntries,
gitlinks, stagedPaths, conflictedPaths }`. `head` is null only for an unborn branch; `branch` is
null for detached HEAD. `indexEntries` is Git's opaque NUL-delimited staged index
listing, including blob IDs and conflict stages; clients compare it without
parsing it. `gitlinks` lists stage-0 mode-160000 entries as `{ path, revision }`.
`stagedPaths` disables rename detection so both deleted and added paths are listed;
local selection guards must not miss the old side of a rename.
Read failures are errors, never an empty relationship list.
The requested root must still be Git's exact working-tree root. Removing a
nested repository's metadata must fail instead of falling back to its parent;
gitlink updates also verify the child boundary before reading its HEAD.

`git.write` / `commit` optionally accepts `expectedCommitState` and
`gitlinkUpdates: [{ path, revision }]`. Gitlink updates cannot accompany other
operations or path-selected commits. Push also accepts `expectedCommitState`
to reject a changed repository under its writer lease. Workspace pushes set
`checkSubmodules: true`, invoking Git's `--recurse-submodules=check` so missing child
commits block a parent push even when only the parent pointer was selected. Under the existing repository writer lease,
Core verifies HEAD/index, validates all child HEAD revisions, then updates only
those parent index entries in a single `update-index --index-info` transaction
before the regular commit. Any changed precondition returns `invalid_request`
through the existing operation error envelope. Unrelated unstaged parent files
are not added. A failing hook may leave the pointer staged: clients must retain
partial progress and re-read state before retrying. External Git processes do
not participate in Lithe's lease; cross-repository commits are not atomic.

`git.status.changes[]` additionally carries optional `submodule` with
`commitChanged`, `trackedChanges`, and `untrackedChanges`, normalized from Git
porcelain v2. The existing two-character `status` remains compatible. The optional request flag
`includeIndexOnlyChanges` retains staged additions deleted only from the working
tree (`AD`); both products enable it so every staged file remains visible. Omission
preserves the legacy final-worktree projection. Child dirt
alone is informational in the parent; only a changed commit pointer (or an
already-staged change) is eligible for the parent's staging checkbox.

`git.status` accepts optional `repositoryRoots` (native bindings of discovered
repositories). Untracked paths owned by a nested root are excluded from the
parent list. Each change returns `canToggleStaging`; platforms render that
eligibility instead of reinterpreting submodule dirt.

Each change also returns `conflicted`: `true` for an unmerged path (porcelain
v2 `u` record: `DD`, `AU`, `UD`, `UA`, `DU`, `AA`, or `UU`) and `false`
otherwise. Git reports such a path as both `staged` and `worktree`, so
platforms show `conflicted` as its state instead of deriving one from those two
fields or parsing `status`. See `rust/fixtures/git/status-conflicts-v1.json`.

`git.status` accepts optional `summarizeUntrackedDirectories`. When true, Core
reads Git's collapsed untracked view and reports a wholly untracked directory
holding more than 100 non-ignored files as one change whose `path` ends with `/`
and which carries `untrackedFileCount`. Smaller directories keep one change per
file. A directory containing a nested repository is never summarized; it is
split until each summary is free of nested repositories, so staging (`stage`),
discarding (`discard`/`discardAll`) or diffing (`git.diff` with `untracked`) the
summary path acts on exactly the counted files. Omission preserves the
file-level projection. `git.untrackedDirectory` accepts `{ root, directory,
repositoryRoots? }`, where `directory` is a summary path ending with `/`, and
returns `{ changes }`: the directory's immediate untracked files plus each
subdirectory as a summary, using the same change shape and nested-root
exclusion as `git.status`.

`git.workspaceCommitPrepare` owns the complete multi-repository policy. It accepts
`repositories: [{ id, root }]`, `message`, `amend`, optional `author` and
`signOff`, `push`, `includeParentReferences`, optional `previous` session for
retry, and optional `reviewed` plan for confirmation. `author` and `signOff`
have the `git.write` `commit` meaning, apply to every commit of the plan, and are
kept in `plan` (omitted when unset), so changing them changes the reviewed plan;
an invalid `author` fails the preparation with `git_commit_author_invalid`. `id` is a workspace-relative path with `/`
separators (`..` is allowed for enclosing repositories). Windows manually selected
roots on another volume use a stable `external/<encoded-volume>/<path>` virtual
workspace ID. `root` is the native
execution binding, never a portable identity. The response is
`{ session, reviewChanged, requiresConfirmation }`. Core reads all repositories,
finds real gitlink relationships, includes clean parents when requested, orders
children first, and adds push-only child work where needed. Cycles fail closed.
A changed reviewed plan must be displayed and confirmed again before any step.

Optional `workspaceRepositories` takes the opened folder's `workspace.repositories`
entries unchanged, validated as `git.workspaceRepositorySelection` validates them,
and binds every `nested` entry whose root `repositories` does not already bind, in
discovery order, under its discovery `id`. A commit of the workspace therefore also
commits the repositories nested in it, so the host binds only what it chose itself
(usually the `workspace` entry, which Core never adds). An entry whose root no
longer exists is skipped. Nothing is added while a `pathScope` is given or the
`previous` plan had one, and a retry adds only IDs the `previous` session already
held, so the reviewed plan never gains repositories between attempts.

When `push` is set, Core also checks whether any repository's branch tracks a
differently named remote branch (a `divergent` push destination, see
`git.pushPreview`). Those repositories are returned as `pushTargetQuestions: [{
repositoryId, localBranch, remote, upstream, upstreamBranch }]` (omitted when
empty) and the session must not be stepped: when a step reaches such a repository,
Core refuses it before writing that repository's commit instead of committing
something it cannot push. Clients answer by preparing again
with `pushTargets: { <repository-id>: { choice, remote, remoteBranch } }`, where
`choice` is `publish` (`remoteBranch` is `localBranch`) or `upstream`
(`remoteBranch` is `upstreamBranch`). The answer names the remote and branch that
were shown; if the tracking configuration moves before the push, the answer no
longer matches and Core asks again. Each repository is answered and checked
separately, answers are stored in `plan.pushTargets`, and a retry restores and
re-validates them from `previous` without the client forwarding them. Routine
pushes (`tracking` or `publish` destinations) never produce a question.

`git.changelists` is a pure reducer: the host owns persistence and supplies
`state` (`lists`, `activeId`, and `assignments` grouped by repository root),
`files` (root, path, optional original path, and `isCopy`), optional repository
bindings, and an optional action (`create`, `rename`, `remove`, `activate`,
`move`, or `rememberRenames`). The response contains the validated state, one
membership per input file in order, and a commit `scope`. Deletion leaves an
explicit Default assignment so a file under an assigned directory returns to
Default. A rename inherits its source's membership, including directory or
implicit Default membership; copies never inherit or modify their source.
Ambiguous overlapping renames with different memberships fail closed. Inputs
and assignment counts are bounded. Hosts must reject stale asynchronous results
and protect persistence against concurrent windows. The shared fixture is
`rust/fixtures/git/changelists-reducer-v1.json`.

An optional `pathScope: { include, paths, membership? }` restricts local
changelist commits. Legacy scopes use literal `paths` grouped by repository ID:
`include: true` allows only listed paths, while `false` excludes listed paths.
Core-generated scopes additionally include `membership: { activeId,
assignments }`, where assignments are grouped by repository ID and may include
explicit file or trailing-slash directory rules. Exact paths override the
nearest assigned directory; missing paths belong to Default. Core uses these
rules against the real staged paths and automatic parent-reference updates,
including paths staged after the UI snapshot. They are literal identities, not
Git pathspecs or a second staging index. Omitted `membership` retains legacy
exact-path behavior. Scope changes invalidate a reviewed plan; retries inherit
the original scope and may not replace it. Continuations retain the entire
scope and validate it before writes, alongside exact HEAD/index checks.
Omitted scopes preserve existing clients' behavior. Legacy examples:
`rust/fixtures/git/local-changelist-scope-v1.json`.

`git.workspaceCommitStep` accepts `{ session }` and returns the next session,
executing at most one commit or push. Session fields are `plan`, last observed
`states`, per-ID `results`, `blocked`, `cursor`, `commandFailed`, `finished`,
`succeeded`, and `canRetry`. They are Core-owned continuations: clients return
them unchanged and must not independently choose roots, reorder work, or infer
completion. `plan` includes bindings, options, `orderedIds`, propagation and
dependency relations, reviewed states, `committedIds`, and `pendingPushIds`.
Each result separates `committed`, `pushed`, stable `status`, and Git `detail`.
Status keys are `pending`, `notIncluded`, `waitingForSubmodule`, `reviewRequired`,
`committed`, `committedPushPending`, `committedAndPushed`, `commitFailed`,
`pushFailed`, `headAdvanced`, and `outcomeUnknown`.

Each step uses a fresh host operation ID and the existing Git writer lease,
process runner, authentication and event stream. Cancellation blocks dependent
parents while independent roots may continue under subsequent operation IDs.
A read-only cleanup deadline of five seconds reconciles a commit whose HEAD may
have advanced before cancellation. This command preserves the reconciled session
instead of replacing it with a generic late-cancellation envelope. Transport
errors before a continuation is returned must never be treated as success.
Retry re-inspects current state, preserves completed commits, and re-pushes
externally advanced completed branches before updating dependent parents.

Sessions own no background resources and are retained only for the current
workspace lifetime. Native clients discard old responses after workspace changes,
show confirmation/progress, and drive steps until `finished`. macOS uses this
shared workflow, as does Windows through its workspace-scoped continuation adapter
and real staging checkboxes. The native products must not duplicate planning or retry policy.
See `rust/fixtures/git/workspace-commit-v1.json` for primitive payloads and
`rust/fixtures/git/workspace-commit-workflow-v1.json` for the complete planning
and continuation fixture consumed by Rust, Swift, TypeScript and Tauri adapter tests.

### File encodings

`file.read` and `file.write` accept optional encoding fields; payloads without
them behave as before (plain UTF-8), with the differences noted below. The
encoding rules are shared by macOS and Windows and mirror the native clients'
former implementations; codec tables come from `encoding_rs`.

Encoding ids (case-insensitive; aliases in parentheses): `utf-8` (`utf8`),
`utf-8-bom`, `utf-16le-bom`, `utf-16be-bom`, `utf-16le`, `utf-16be`, `gbk`
(`cp936`), `gb18030`, `big5` (`cp950`), `shift-jis` (`shift_jis`), `euc-jp`,
`euc-kr` (`cp949`), `windows-1250`, `windows-1251`, `windows-1252`
(`cp1252`, `iso-8859-1`, `latin1`; ISO-8859-1 resolves to Windows-1252 as in the
WHATWG standard) and `koi8-r`. An unknown id returns `invalid_request` listing
the supported ids. Responses always use the stable id.

`file.read` takes optional `encoding`. Without it Core detects: UTF-8 BOM,
UTF-16 LE BOM (unless the bytes start with the UTF-32 LE mark `FF FE 00 00`),
UTF-16 BE BOM, valid UTF-8, then GB18030, reported as `gbk` when the text
re-encodes to the identical bytes, then round-trip Windows-1252. UTF-32 BOMs stay
unsupported. Detection is strict: bytes valid in none of these (or malformed
UTF-16, such as a lone surrogate or odd length) return
`parse_failed`. With an explicit `encoding`, Core decodes through that codec and
replaces invalid sequences with U+FFFD (`lossy: true`), so a wrong choice is
visible; this is the "reopen with encoding" path. The result is
`{ path, text, encoding, hasBom, lossy, identity }`: `hasBom` says a leading BOM
was present and removed from `text` (plain `utf-8` also strips a UTF-8 BOM);
`identity` is the SHA-256 hex of the exact bytes read, for external-change
checks. The existing size limit and plain-text check still apply to the decoded
text. Compatibility: a UTF-8 BOM file previously returned `text` beginning with
U+FEFF and files in other encodings failed with `parse_failed`; they now decode
and report their encoding.

`file.write` takes optional `encoding` (default `utf-8`) and `bom`. The `-bom`
ids write their BOM; `bom: true|false` overrides that for the Unicode encodings
(`utf-8`, `utf-16le`, `utf-16be` and the `-bom` ids); `bom: true` with a legacy
encoding is `invalid_request`. Text is encoded before the file system is
touched. A character the encoding cannot represent fails with error code
`encoding_unmappable`, whose `details` read `encoding=<id>; scalarOffset=<n>;
codePoint=U+XXXX` for the first offending scalar; nothing is written and no
replacement character is substituted. The result is `{ path, bytesWritten,
encoding, hasBom, identity }`, where `bytesWritten` is the encoded length
including any BOM. Fixture: `rust/fixtures/editor/file-encoding-v1.json`.

`text.decode` and `text.encode` are the same rules for a host that reads and
writes the file itself (for example to guard against a file changing between
its check and its write). `text.decode` takes `{ bytes, encoding? }`, where
`bytes` is the standard base64 of the exact bytes, and returns `file.read`'s
result without `path`; detection, `lossy`, `identity`, the 64 MiB limit
(`parse_failed`) and the plain-text check are identical, and base64 that does not
decode is `invalid_request`. `text.encode` takes `{ text, encoding?, bom? }`
and returns `{ bytes, encoding, hasBom, identity }`, with `bytes` the base64 of
what `file.write` would write; nothing touches the file system, so the host
needs no temporary file. Both run against the same fixture.

### Decoded document text classification

`document.classifyText` accepts `{ text }` and returns `{ isPlainText }`.
The input is already decoded Unicode, independent of the filename, language ID,
or tokenizer availability. Core uses the same control-character policy as
`file.read`: reject U+0000–U+0008, U+000E–U+001A, U+001C–U+001F, and U+007F; allow ANSI
escape U+001B and other scalars,
including tabs, line breaks, form feed, Chinese, and emoji. The entire decoded
text is inspected, not an arbitrary byte prefix. A missing or non-string `text`
returns `invalid_request`. Hosts retain responsibility for size limits, I/O,
encoding selection, and decode failures; a permission or decode error must not
be relabeled as binary content.

The synchronous C ABI `lithe_core_is_plain_text(const uint8_t *, size_t)` borrows
UTF-8 bytes for the call, including embedded NUL, without allocating a JSON
copy. It returns `1` for plain text, `0` for binary control characters, and `-1`
for invalid UTF-8 or an invalid pointer/length combination. A zero-length input
is plain text and may use a null pointer. Nonzero input must point to at least
`length` readable bytes and `length` must not exceed `isize::MAX`. The Swift
bridge exposes the same lifetime and result contract. Fixtures live in
`rust/fixtures/editor/text-content-v1.json` and exercise both entry points.

### Process lifecycle decisions

`processLifecycle.resolve` accepts `{ context, settings, records }` and returns
`{ gracefulStopMilliseconds, gracefulStopRule, decisions }` with exactly one
decision per record, in request order. `gracefulStopRule` is
`{ defaultSeconds, minSeconds, maxSeconds }`, the default of
`settings.gracefulStopSeconds` and the limits it is clamped to, in seconds;
settings pages read it instead of copying the numbers. `context` is `quit`, `closeTerminalTab`, `agentDisconnect`,
`crashRecovery`, `startupSweep`, `finalSweep`, or `closeWorkspace` (a project or
window closes while Lithe keeps running). Each record carries a host-chosen `id`, a
`kind` (`run`, `terminal`, `agentTask`, `languageServer`, `debugAdapter`,
`pluginTool`, `sidecar`, `daemon`, `container`, `oneShot`), the `ownership` proof
(`launched`, `scopeToken`, `instanceLabel`, `unproven`), and optionally
`declaredPolicy`, `recognizerId`, `recognizedPolicy`, `detached`, `idle`, and
`retained`, and `terminationApproved` (default `false`). Omitted settings take the documented defaults: busy terminals and
Agent tasks are confirmed one by one, closing a busy terminal tab asks,
daemons and containers are asked about, startup leftovers are asked about, Run
sessions are listed before they are stopped (`runServicesOnExit: ask`), and
ordinary processes get five seconds to stop (clamped to 1–60).

A `run` record with `launched` ownership is a Run session the host tracks
itself. During `quit` and `closeWorkspace` its action is `confirmStop` with
`runServicesOnExit: ask` and `terminate` with `runServicesOnExit: terminate`
(reason `runServicesSetting`). Hosts show every `confirmStop` record in one
confirmation whose only choices are stopping all of them or cancelling the
close; a Run session cannot be kept, because its process tree and output pipes
belong to Lithe. Other `run` records, such as inventory items found only by
their scope token, keep the default `terminate`. During `closeWorkspace`,
records that would need any other question (`confirmEach`, `askOnExit`)
`defer` with reason `decidedOnQuit`.

`finalSweep` runs after confirmation and without dialogs. Owned Agent tasks need
`terminationApproved: true` to terminate; otherwise their action is `defer` and
the host must preserve a recoverable record for individual startup confirmation.
Owned records with policy `askOnExit` (daemons, containers, detached processes)
without approval follow a remembered choice or `backgroundResources: keep` /
`terminate`; with the default `ask` they `defer` with reason
`backgroundResourceRequiresStartupConfirmation`, so a successor spawned after the
quit dialog is never ended unseen. Hosts approve the services the user chose to
end once quitting can no longer be cancelled. Other owned records terminate.
Unproven ownership and explicit retention still
win. Approval applies to exact PID/start-time identities; hosts may expand it
only through ancestry proved in the same snapshot.

A decision reports the pre-setting `policy` (`terminate`, `confirmEach`,
`askOnExit`, `external`), the `action` the host performs (`terminate`,
`confirm`, `ask`, `retain`, `defer`, `ignore`, `confirmStop`), and a stable
`reason` for logs.
Unproven ownership is always `ignore`; a record the user kept is `retain`.
Agent tasks are never ended during `crashRecovery` and are always confirmed
during `startupSweep`, whatever the settings say. Hosts own discovery,
signalling, and dialogs. Fixtures live in
`rust/fixtures/process-lifecycle/exit-plan-v1.json`.

`processLifecycle.inventory` accepts `{ scope, mode, applicationSessionId,
excludedProcessIds, retained, agentScopes?, approvedTermination, agentConnections,
processes, context?, settings }`. `agentScopes` restricts rows to named Agent
connections: omitted means unrestricted and an empty list means no rows. Hosts
must specify it when closing one connection. `approvedTermination` defaults to
an empty identity list; an item is approved only when every member matches.
`applicationSessionId` is the original application's session, persisted before
supervisor detachment and reused during recovery. Zero means unknown: Core does
not infer detached background services and asks about ordinary owned leftovers
at startup by default. Hosts must omit an unattended recovery plan for legacy
records with no original session.
`processes` is the host's snapshot of processes that inherited
`LITHE_PROCESS_SCOPE=<scope>`: `processId`, `startTime` (microseconds since the
epoch), `parentProcessId`, `sessionId`, `hasControllingTerminal`, `name`,
`executablePath`, `arguments`, `processScope`, `agentScope` and
`workingDirectory`. Processes of another scope, excluded IDs and retained
identities (`{ processId, startTime }`) are dropped. `mode` is `live` (the
running instance, which reports each Agent connection's `scope`, `agentName`,
`workspace` and `taskBaseline`) or `leftover` (an instance that is gone).

It returns `{ items, plan? }`. Items come in this order: Agent tasks and Agent
infrastructure, background services, terminals, then everything else as
`run:other`. In live mode, an Agent process that started after its
connection's `taskBaseline` is a task. Tasks are grouped into trees by parent
chain (`agentTask:{pid}:{startTime}`). Earlier processes are
`agentInfrastructure:{scope}` (kind `sidecar`). An unknown connection, and every
Agent scope in leftover mode, normally becomes one `agentTask:{agentScope}`
item. During `startupSweep` these scopes instead split into independently
confirmed task trees with `agentTask:{pid}:{startTime}` IDs. During `finalSweep`
they split by exact identity so an unapproved late orphan cannot block approved
siblings. Known live connections keep their infrastructure and task grouping.
A background service is a positive session outside the application's session
whose members have no controlling terminal, even after its session leader exits.
Its representative is the live session leader, or the lowest-PID live root
whose parent is outside the session (falling back to its lowest-PID member).
The representative determines `service:{pid}:{startTime}` (`detached: true`).
Remaining processes are grouped by session as `terminal:{sessionId}`. With a
`context`, `plan` is the `processLifecycle.resolve` result for the items, using
scope-token ownership. Fixtures live in
`rust/fixtures/process-lifecycle/inventory-v1.json`.

`processLifecycle.settle` accepts `{ settings, decisions, answers, remember }`.
`decisions` repeat each plan decision's `id` and `action`, plus an optional
`recognizerId`. `answers` maps IDs to `terminate` or `keep`. It returns
`{ terminate, keep, settings }`:

- `terminate` and `confirmStop` records end and `retain` records are kept.
  Hosts settle a `confirmStop` record only after the user approved stopping.
- `confirm` and `ask` records follow their answer, and an unanswered one is
  kept.
- `defer` and `ignore` appear in neither list.
- With `remember`, answers to `ask` records that have a recognizer are written
  to `settings.rememberedChoices`.

Fixtures live in `rust/fixtures/process-lifecycle/settle-v1.json`.

`processMemory.summarize` accepts `{ hostProcessId, processes, roles, entryLimit,
sampledAt?, previous?, logicalProcessors? }` and attributes every process the host
could read to one part of the instance, so every host shows the same numbers for
the same table. Each process row is `{ processId, parentProcessId,
responsibleProcessId?, startTime?, name, bytes, compressedBytes?, gpuMemoryBytes?,
cpuTime?, gpuEngines? }`. Every host reports memory the same way: `bytes` is
what is in memory, and `compressedBytes` is what the system compressed or wrote
out to disk, which `bytes` does not include. `gpuMemoryBytes` is graphics memory
charged to the process that `bytes` does not hold, such as dedicated video memory
on Windows; a host whose `bytes` already holds it leaves it out. `cpuTime` is the
processor time the process used since it started, user and system together, in
microseconds. `gpuEngines` are `{ engine, busyTime }`: the microseconds each
graphics engine was busy with the process's work, where `engine` names the same
engine for every process and table of one host and times of one name add up.
`responsibleProcessId` is the process the operating system
holds responsible, which macOS reports for XPC services. `startTime` is in
microseconds since 1970; a reported parent that started after its child is a
reused process ID and is not followed. `roles` are
`{ processId, kind: "languageServer" | "pluginService", name, groupId?, groupName? }` for the processes
the host started for that role; a role naming the host is ignored, and the first
role listed for a process ID is used. When `groupId` is non-empty, roles sharing
the same `groupId` (even a single role) are folded under one parent entry named
by the first non-empty `groupName` (ordered by `processId`, falling back to
`groupId`) with each role in `children`. `entryLimit` defaults to 20 and is capped
at 200.

Every process counts at most once:

- The host is the `host` part.
- A process whose parent chain reaches a role process before the host belongs to
  that role's part. A language server a plugin service started is therefore
  counted as a language server, with the processes below it.
- A process whose parent chain reaches the host first is a `childProcess`,
  grouped under the host's direct child it descends from.
- A process outside the host's tree whose `responsibleProcessId` is the host,
  such as a WebKit process of a web view, is a `systemHelper`, grouped under the
  topmost such process. When the host was started from a terminal, macOS holds
  the terminal responsible, so these helpers are not the host's.
- Other processes are left out. The processes of a cycle of parent links are
  decided as if none of them had a parent.

It returns `{ totalBytes, compressedBytes?, gpuMemoryBytes?, cpuPercent?,
gpuPercent?, categories, entries, omitted, baseline? }`. `categories` lists
`host`, `languageServer`, `pluginService`, `systemHelper` and `childProcess` in
that order, each `{ kind, bytes, processCount }` with the same optional figures,
empty ones included. `entries` are the groups other than the host, `{ kind, name,
processId, bytes, processCount, groupId?, children? }` with the same optional figures, largest first by
`bytes`, with ties ordered by part, name and process ID. For a grouped entry,
`groupId` is the group identifier, `name` is the group's display name, `kind`
and `processId` come from its largest child, `bytes`, `processCount` and the
optional figures sum all processes in the group, and `children` lists each role
entry in the same order. For an ungrouped entry, `name` is the role name, else
the process name, shortened to 80 characters. `omitted` is `{ count, bytes }`
of the top-level entries past the limit.

Each optional figure is on the summary, every category and every entry, or on
none of them. `compressedBytes` and `gpuMemoryBytes` are there when a process of
the instance reported them and sum the processes that did.

Percentages measure use between two tables of one host:

- `sampledAt` is when the table was read, in microseconds of a clock that only
  moves forward. A request with it gets `baseline: { sampledAt, processes,
  earlier? }`: the instance's processes that have `cpuTime` or `gpuEngines`, by
  process ID, each `{ processId, startTime?, cpuTime?, gpuEngines? }` with one
  engine row per name. The host sends it back unchanged as `previous` with its
  next table.
- Two tables less than one second (1,000,000 µs) apart are never compared, so the
  use of one moment, such as the reading itself or the details opening, does not
  read as a sustained rate. A table read at least that long after `previous` is
  measured from it, and its baseline keeps `previous`'s `{ sampledAt, processes }`
  as `earlier`. A table read sooner is measured from `previous.earlier` when that
  is at least one second before it, and has no percentages otherwise; either way
  its `baseline` is `previous` unchanged, so the next table is measured from the
  same counters.
- A process is compared with the counters' row of its process ID and start time;
  a row with another start time belongs to an earlier process with the same ID.
  A process the baseline does not have, such as one started since, adds nothing
  until the next table. A counter lower than its baseline adds nothing.
- `cpuPercent` is there when a process of the instance has `cpuTime` in both
  tables. It is the processor time used over the interval, where 100 is one
  processor busy, as Activity Monitor and `top` show it. With
  `logicalProcessors` it is a share of that many processors instead, as the
  Windows Task Manager shows it, and at most 100.
- `gpuPercent` is there when a process of the instance has engines in both
  tables. The busy times of each engine are added up over the group, and the
  busiest engine's share of the interval is the percentage, at most 100. An engine
  the baseline row does not list counts from zero.
- Percentages are rounded to a tenth. Without `sampledAt`, without `previous`, or
  without counters at least one second before the table, there are none. A
  `sampledAt` earlier than the baseline's, which only a clock that went back
  produces, has none and starts a new baseline without `earlier`.

A table without the host or with a repeated process ID, or a `logicalProcessors`
of 0, is `invalid_request`. Fixtures live in
`rust/fixtures/process-lifecycle/memory-summary-v1.json`.

`process.listeningPorts` accepts `{ rootProcessId, processes, sockets,
excludePorts?, limit? }` and returns `{ schemaVersion, ports, truncated }` for
one running session's process tree:

- `rootProcessId` must be a positive integer. `processes` is a list of
  `{ processId, parentProcessId, startTime? }`; parent links where
  `parent.startTime > child.startTime` are ignored as PID reuse, and
  `rootProcessId` itself is always included even when `processes` is empty.
- `sockets` is a list of `{ processId, address, port }`. Addresses are trimmed,
  unwrapped from `[...]`, stripped of IPv6 `%zone` suffixes, mapped from `""` /
  `"*"` to `"0.0.0.0"`, and unwrapped from IPv4-mapped IPv6 `::ffff:a.b.c.d` to
  IPv4; non-IP strings return `invalid_request`.
- Sockets with `port == 0`, ports listed in `excludePorts` (such as an
  attached debugger port), or `processId` outside the tree are filtered out.
- Multiple sockets sharing a port (for example dual-stack `0.0.0.0` + `::`)
  collapse deterministically to one entry, preferring loopback/unspecified binds,
  then IPv4 over IPv6, then loopback over unspecified, then lowest `processId`.
- Loopback and unspecified binds (`127.0.0.0/8`, `0.0.0.0`, `::1`, `::`) format
  `label` as `:<port>` and `url` as `http://localhost:<port>`; specific
  interface binds format `label` as `<ip>:<port>` / `[<ip>]:<port>` and `url`
  as `http://<ip>:<port>` / `http://[<ip>]:<port>`.
- Results are ordered ascending by `port`; `limit` defaults to 8 and is clamped
  to `1..=32`, with `truncated: true` when more matching ports existed.

Fixtures live in `rust/fixtures/process-lifecycle/listening-ports-v1.json`.

## Local IDE capability broker

`ideHost.control` accepts `{action, arguments}` and delegates to the native
`lithe-ide-host` adapter. This local host command is not remotely exposed. See
[IDE API v1](ide-api/v1.md) for the allowlisted plugin/MCP capabilities, connection
ownership, authorization, output cursors and shutdown semantics.
Native `open` accepts a `toolExposure` selection of canonical tools and optional
argument names; a host that omits it serves the whole catalog. A selection is stored
with the connection and enforced before requests enter its queue. It can only narrow known schemas; it cannot define tool
types or permissions. Both MCP discovery and native plugin validation use it.
Native Rust hosts can attach an owner-checked, connection-lifetime callback using
`attach_ide_request_dispatcher`; this is separate from the request-scoped Git/Agent
progress callback. It forwards notification IDs only. `ideHost.control` action
`claim` atomically returns an unexpired, unclaimed request or null before any
application action. Closing the connection releases the callback. Windows delivers independent,
window-scoped Tauri events rather than an ordered Channel; a missing notification
must not block subsequent requests.

### Hot code replacement

`debug.inspect` accepts `kind: "redefineClasses"` with a caller-owned
`operationId` only for a session whose adapter declares
`features.hotCodeReplace` in its plugin declaration; any other session is
`invalid_request`. Unlike the inspection kinds, this operation **mutates the
running debuggee**; it requires a running or paused session, but no selected
thread. Core sends the declared `request` command and relays the declared
`event` messages to the Debug Console as progress. Building the changed code
before submitting the operation belongs to the plugin that owns the language;
Core never compiles, and never interprets the replaced units.

The terminal result is `{ kind: "redefineClasses", changedClasses: [...] }`,
read from the declared `changedField`, sorted and deduplicated; without a
declared field it is empty. A non-empty message in the declared `errorField` of
a successful DAP response fails the operation; the debug session remains
usable. Malformed replacement results also fail only the operation.
Replacement does not imply continue. The fixture is
`rust/fixtures/debug/hot-code-replace-v1.json`.

The Windows host maps `redefineClasses` to this operation and `cancelOperation`
to `debug.cancelOperation` with a `timedOut` reason for its bounded result wait.

### Commit dates and history date queries

`git.history`, `git.historyPage`, and `git.commit` return author `date` in Git's
wall-clock form and `dateUtcOffsetMinutes` (east positive). When both describe a
valid instant, `dateUnixSeconds` supplies the absolute Unix time. An unknown or
invalid offset omits the timestamp; older clients can still display the original
date. Hosts should use the timestamp for presentation and cache identity.

`git.historyQuery` accepts up to 4,096 `entries` with unique, nonempty `id`
(up to 256 UTF-8 bytes), `date` (up to 128 bytes), optional `utcOffsetMinutes`,
and optional `fallbackUnixSeconds` for legacy dates without an offset. `afterUnixSeconds` is inclusive and `beforeUnixSeconds` is exclusive; an
unresolvable date is excluded. The result's `matchingIds` preserves input order.
Clients handling larger histories must batch requests and abandon stale results.
Local calendar boundaries (including daylight-saving transitions) come from the
host's system calendar, are converted to absolute seconds, and are passed to Core;
Core does not infer an OS timezone or assume every calendar day is 24 hours. See
`rust/fixtures/git/history-date-query-v1.json`.

### Saved changes: directional patches and immutable stashes

`git.patchPreview` and `git.patchApply` accept optional `reverse` (default `false`).
The preview token binds direction, patch bytes, target, index, HEAD and working files;
changing direction requires a new preview. Preview checks use disposable index copies
and preserve the real index bytes. Applying to `indexAndWorktree` may refresh its
stat cache after reviewed-state validation. Git remains responsible for applicability;
there is no partial-reject or automatic whitespace repair mode.
See `rust/fixtures/git/patch-exchange-v1.json`.

`git.stashes` adds `oid`, the full immutable object identity, alongside the positional
`reference`. `git.diff` accepts `stashReference` to read a stash including its untracked
files. Stash write operations also accept the full object identity in `reference`;
Core resolves its current stash position under the existing writer lease and rejects
an identity that is no longer present. Legacy positional references remain accepted.
With `includeFileSections: true`, `git.diff` returns `files` in Git order for
working-tree, index, reference, commit, snapshot and stash reads. Stash reads
still require the whole-repository pathspec `["."]`. Each file provides a
validated `path`, optional `originalPath`, `status`, `isBinary`, additions and
deletions, UTF-8 `patch`, unified `lines`, aligned `rows`, and complete per-hunk
`hunks`. The flat `patch`, `rows`, and `hunks` are empty in this mode to avoid
a second full-document transfer. `omitFilePatch: true` additionally omits each
whole-file patch after validation while retaining exact per-hunk patches; hosts
that need a complete saved patch must leave it false. The `hasLossyLineEndings` flag records whether
display normalization omits CR or a missing-final-newline marker. Git's NUL
statistics and patch are captured by the same invocation; standard prefixes,
no color, and no text conversion are forced. Unsupported paths, mismatched
sections and patches exceeding 32 MiB are rejected. Regular diff reads replace
invalid UTF-8 for display and set `hasDecodingLoss`; their patches and hunks
must never be used as write material. Rename hunks additionally provide a
`contentPatch` against the destination path, so a partial stage or unstage does
not itself apply or reverse the rename. If absent, such a hunk is not writable.
Stash reads reject invalid UTF-8.
Without the flag, `git.diff` retains its flat response shape.

`git.parsePatch` accepts `{root, patch}` and returns the same per-file shape
for a complete saved UTF-8 patch. Git validates file identity in one batch,
with a reverse inspection when rename/copy identities require it. Empty patches
return no files; invalid, unsafe or oversized inputs are rejected. Shelf retains
separate staged and working-tree patches and parses each layer once. Hosts may
render the unified and split rows, but must use only byte-faithful hunks for
writes and honor the decoding-loss flag. See
`rust/fixtures/git/saved-stash-v1.json` and
`rust/fixtures/git/parsed-diff-v1.json`.

### Plugin web pages

A host that shows a plugin's web tool window keeps the web view, the
package file reads, page state storage, file dialogs and the calls a page
makes; Core decides what the page is served and which bridge requests it may
make, and frames every answer, so all clients behave alike. Pages are
registered in Core for their lifetime:

- `plugins.web.open` takes `{ manifest, windowID, platform, locale, theme:
  { theme: "light"|"dark", variables: { "--lithe-*": value } }, buildSystems? }`
  and returns `{ page, pluginID, windowID, scheme: "lithe-plugin", url,
  bridgeVersion: 0, fileLimit, stateLimit }`. `url` is
  `lithe-plugin://<pluginID>/<entry>`. A window that is not one of the
  manifest's web windows is `invalid_request`. At most 512 pages are open.
- `plugins.web.close` takes `{ page }` and returns `{ cancelCalls }`, the
  calls the host still has to cancel. Closing twice is not an error.
- `plugins.web.resource` takes `{ page, path }`, the decoded URL path, and
  returns `{ kind: "bootstrap", mime, body }` for `/.lithe-host/bridge.js`
  (the script that defines `window.lithe` over the web view's `window.viva`
  channel), `{ kind: "file", segments, mime, document }` for a package file
  the host reads itself (refusing symbolic links, non-regular files and
  files over `fileLimit`), or `{ kind: "refused" }`, answered as missing.
- `plugins.web.document` takes `{ page, html }` for a file with `document`
  true and returns `{ html }` with the content security policy (a meta
  element) and the bridge script first in the document.
- `plugins.web.request` takes `{ page, message }`, the text the page posted
  (`{ id, method, params }`), and returns `{ reply }` (a refusal to post back
  at once), `{ action: { id, method, params } }` (checked, normalized
  parameters for the host to carry out), or `{ ignored }` (no request ID,
  not JSON, over 1 MiB, or the page is closed). A `functions.invoke` action
  carries the `call` it holds (page-chosen or host-made) and `progress`,
  whether progress may reach the page; at most 16 calls are held, and a
  page-chosen ID is never accepted twice. A dialog action holds the page's
  only dialog. `build.*` and an `instance` parameter are answered only when
  the page was opened with `buildSystems`.
- `plugins.web.reply` takes `{ page, id, method, call?, result? | error?:
  { code, message, pluginErrorCode? } }`, releases what the action held and
  returns `{ message }` to post, `null` after the page closed.
- `plugins.web.event` takes `{ page, event, payload }` for
  `functions.progress`, `ui.themeChanged`, `build.instancesChanged` or
  `build.runChanged` and returns `{ message }`, `null` when the page is
  closed or the progress is for a call that ended or has no page ID.

### Plugin views

`plugins.ui.applyResult` accepts `{ manifest, surface, view?, result }`.
`surface` names exactly one declared place that draws a view:
`{ toolWindowID }` for a tool window whose body is `view`, or
`{ settingRegionID }` for a settings region with a `view`. `view` is the
view the host drew last and is absent before the first result. `result` is
what the plugin's view function returned: `{ view }` (a whole view),
`{ patches }` (edits to `view`) or `{}` (nothing changed).

It returns `{ status: "ok", view: { view, changed } }`, where `view` is the
complete checked view to draw and `changed` tells whether it differs from
the one drawn, or `{ status: "rejected", error: { code:
"plugin.ui.invalidView", message, field } }`, where `field` is the JSON path
of the first problem (`result.view[0].type`, `result.patches[1].id`, or
`view[...]` for a patched view). After a refusal the host keeps drawing the
previous view. Malformed envelopes remain Core `invalid_request` failures.

Core checks the node vocabulary, the budgets, which nodes each surface
allows, and every reference to the manifest: bound controls and setting rows
name declared settings of a type the control edits, setting-action buttons
name declared setting actions, and tool rows name tools the plugin defines
or requires. Patches apply in order to a copy of `view`; a patch whose target
is missing refuses the whole result. Hosts call this operation for every
result and only render; they keep no second validator or patch engine. The
vocabulary and budgets are in the plugin contract README and
`plugin-ui.schema.json`.

### Workspace indexing policy

`workspace.configureIndexing` accepts `root`, `manualExcludedDirectories`,
`includedDirectories`, `gitIgnoreEnabled`, optional `refresh` and `paths`.
Directory identifiers are workspace-relative `/` paths; `.` names the root.
Manual ancestor exclusions take precedence over every include exception. An include
exception disables automatic Git exclusion for its subtree, while allowing a
more-specific manual exclusion. Ancestors needed to reach an exception remain
traversable. Standalone ignored files are not converted to directory exclusions.
Git checks use native `check-ignore` and protect tracked descendants with `ls-files`.
No `.gitignore`, index, or project configuration files are written by this command.

Hosts with directory types request `indexingPolicy: true` from
`workspace.resolveDirectoryPresentation` with empty `paths`. Forward its
`indexingPolicy` object to `workspace.configureIndexing`, adding `gitIgnoreEnabled`
and the normal root/lease fields. It includes explicit marks and include exceptions,
ordered `directoryGlobs` (`[matchGlob, excludeIndexing]` pairs), exact
`globOverrides` and `globCaseInsensitive`. The first matching type wins, even
when it does not exclude. Only a literal `.` pattern matches the synthetic root;
basename wildcards such as `.*` match actual directory names. Overrides compare
workspace-relative components (`./src`, `src/`, and `src` identify the same
directory); persisted rule keys are not rewritten. Walks and individual file updates check directory
components against this policy: new and renamed folders do not require a tree
refresh or a new lease. Older callers can still send only concrete directories.

`ownerId` optionally identifies one workspace runtime lifetime. Independent runtimes
using the same canonical root hold independent leases. Hosts acquire/release leases
with workspace membership, never with tool-window or tree mounting. Omitting
`ownerId` retains the legacy revision-guarded lease. A native window host must reclaim
its leases on destruction, including installations that finish after destruction.

`workspace.refreshIndexing` requires `root`, `ownerId` and its published `revision`.
It validates the live lease, retires the scan generation and clears Git decisions and
search caches without installing settings, acquiring a lease or replacing any owner's
release token. Closed or superseded leases return `cancelled`. Its `IndexingStatus`
retains the supplied release token; directory reasons remain lazy, just as for configure.
Without a running language service it does not scan directories or prewarm content.
Live providers reuse the existing directory-only preparation and withdraw excluded
working copies and diagnostics. Hosts resynchronize still-open buffers after success.

Windows maintains one invalidation queue per native canonical root. Events advance an
epoch before fan-out to WebViews; waiting queries consume the same queue and reject
results if its epoch changes. Concurrent refresh requests share the completed root status
but retain their own envelope and lease token. Lock waits have a 30-second deadline;
refreshes consume at most three epochs, leaving newer events dirty on failure. Root
membership and watcher registrations belong to runtime lifetimes, including background
workspaces. Preferences and refresh completion use distinct events to avoid write loops.
The native host injects the window identity for Git/file watcher ownership, shares paths
and releases only the last holder; window destruction also revokes late registrations.

### Directory rules, copy names and history events

`workspace.reduceDirectoryAction` takes `{ path, action, caseInsensitive?, rules }`, where
`path` is workspace-relative (`.` is the root), `action` is `{ kind: "setRole", role }`,
`{ kind: "exclude" }`, `{ kind: "cancelExclusion" }`, `{ kind: "clearMark" }`,
`{ kind: "setColor", color }`, `{ kind: "upsertCustomType", directoryType }` or
`{ kind: "deleteCustomType", id }`, and `rules` is the root's persisted
`{ marks, includedDirectories, previousRoles, customTypes?, colors? }`. Built-in roles are
`plain`, `sources`, `tests`, `resources`, `testResources`, `generated`, `excluded`, `module`,
and `package`; `setRole` also accepts any `custom.*` ID defined in `customTypes` and any
well-formed `plugin.*` ID, which a plugin may contribute later or never. It returns
`{ changed, rules }`; hosts persist `rules` verbatim and skip the write when `changed` is false.
Excluding remembers the replaced role in `previousRoles` and canceling a manual exclusion
restores it. `workspace.relocateDirectoryRules` takes
`{ source, destination?, caseInsensitive?, rules, target? }` and returns `{ rules, target }`:
keys at or below `source` (including `colors`) leave `rules`, reappear under `destination`
(in `target` for a move across workspace roots) and are dropped when there is no destination.
`workspace.resolveDirectoryPresentation` takes
`{ rules, sharedRules?, pluginTypes?, pluginMarks?, gitExcluded?, caseInsensitive?, paths? }`
and returns `{ entries, manualExcludedDirectories }`, merging layers in order
`user > shared > plugin > glob > vcs` with ancestor background tint and exclusion inheritance.
`pluginTypes` holds at most 256 `{ pluginId, id, name, tag?, icon, color, tintBg?, tintText?,
inheritBg?, excludeIndexing?, readOnlyHint?, matchGlob? }` entries whose `id` starts with
`plugin.`; `pluginMarks` holds `{ pluginId, path, role, color? }` entries whose `role` is a
built-in role or a `plugin.*` ID. Both are what live plugin sessions registered through
`workspace/setDirectoryTypes` and `workspace/setDirectoryMarks`; Core never persists them.
When two plugins contribute the same type ID or path, the plugin ID that sorts first wins.
Each entry carries `pluginId` when its role or type came from a plugin. `paths` may be omitted
or empty, but not `null`: `manualExcludedDirectories` still lists every explicitly marked
directory whose effective role excludes indexing, and adds glob-matched directories only for
the `paths` given. Request and response pairs, including the plugin layers, are pinned by
`rust/fixtures/workspace/directory-rules-v1.json`.

`workspace.planDuplicate` takes `{ name, isDirectory, existing?, caseInsensitive? }` and returns
`{ name }`; `workspace.planPaste` takes `{ items: [{ name, isDirectory }], existing?, caseInsensitive? }`
and returns `{ names }`. Every name must be one file name on the host: an empty name, `.`, `..` and a
name containing `/` are rejected everywhere, and on Windows a name containing `\` or `:` is too, while
on Unix those are ordinary characters. A file name is split at its last dot, a directory name and a
leading-dot name are not. Core never touches the file system: the host passes the names it has seen
to exist, creates the copy without replacing anything (`FileManager.copyItem`, which refuses an existing destination, on macOS;
`create_new` and `MoveFileEx` without replacement on Windows) and, when that fails because the name
appeared meanwhile, adds the name to `existing` and plans again. After 512 rounds the host reports
the stable `destination_exists` error. Cases are in `rust/fixtures/workspace/file-copy-names-v1.json`.

### Plugin workspace search and watches

`workspace.findFiles` takes `{root,query,fileMask?,cursor?,limit?,hiddenDirectoryNames?,hiddenFilePatterns?}`.
`workspace.findText` takes `{root,pattern,fileMask?,caseSensitive?,wholeWords?,regularExpression?,cursor?,limit?,hiddenDirectoryNames?,hiddenFilePatterns?}`.
Queries/patterns are nonempty and at most 4096 UTF-8 bytes; masks have the same
byte cap. Limits default to 100 and accept 1–200. Matching reuses the workspace
literal/regular-expression matcher and comma-separated basename globs. Files
sort by UTF-8 relative path bytes, text hits by path then one-based line, one
hit per line with `range:null` and a trimmed preview of at most 500 characters.
The returned envelope is `{matches,nextCursor,isTruncated,source:"disk"}`;
file matches are `{path}`, text matches are `{path,line,preview,range:null}`.

Search walks no-follow handles, applies shared hidden rules and the installed
indexing exclusion policy (including its Git-ignore decisions), skips links and
special entries, and consults no dirty buffer. File contents use the existing
search text decoder, with binary and undecodable files omitted. At most 2 MiB
are read per text file, with one sentinel byte; traversal depth caps at 128.
Oversized files, deeper directories and an overall 200-hit cap set
`isTruncated:true`. At most a page plus one candidate is retained; serialized
pages reserve host envelopes under 900 KiB. A live cursor binds canonical root,
query/options, effective visibility and indexing generation, keeps no server
snapshot, and resumes after the last result; page size may change. A changed
query/policy or malformed cursor uses `invalid_request`; invalid regex uses
`parse_failed`. Cancellation and a 30-second deadline are checked per entry,
chunk and line; native syscalls can still block. I/O failures are returned,
except concurrently vanished entries. Remote workspaces are unsupported.

`workspace.watchPlan` takes `{root,path,recursive?}` (false by default) and
returns `{root,path,isDirectory,recursive}` with a canonical root. Targets
must exist and be a regular file or directory, with no plugin-supplied link
component. The native adapter watches root changes, checks the root/target
identity again after registration, and owns the native stream and its cleanup.
`workspace.watchEvents` takes this plan plus `paths`, optional
`requiresRescan`, `hiddenDirectoryNames`, `hiddenFilePatterns`. It returns
`{changedPaths,requiresRescan}` with sorted, deduplicated, root-relative visible
names. File watches select the exact file; directory watches select immediate
children or descendants when recursive. Ancestor changes request a rescan.
Deleted names remain valid, existing ancestor links/reparse points are rejected,
and leaf links are omitted. Native loss, malformed names, more than 1000 input
paths or the 900 KiB event budget set `requiresRescan:true`. This command is
untraced because it runs on each native watch batch. Native registration and
plugin/context/session ownership remain in the desktop adapter, without polling,
filesystem writes or retained file content.

Fixture: `rust/fixtures/workspace/find-watch-v1.json`.

### Workspace disk reads

`workspace.readDirectory` takes `{root,path,cursor?,limit?,hiddenDirectoryNames?,hiddenFilePatterns?}`.
`workspace.stat` takes `{root,path}` and `workspace.readFile` takes
`{root,path,maximumBytes?}`. `root` is an absolute authorized local directory;
`path` is a strictly `/`-separated path below it, at most 4096 UTF-8 bytes with
no backslash, NUL, absolute prefix, empty, `.` or `..` component. Empty path names
the root for listing/stat only. Windows components obey native storable-name rules.
Unknown payload fields and invalid bounds fail with `invalid_request`.

Listing defaults to 200, accepts 1–1000, and retains at most `limit + 1` ordered
candidates while streaming a directory. It applies shared effective hidden rules,
omits links/reparse points and unrepresentable paths, and returns
`{entries:[{name,path,kind}],nextCursor}`. Entries sort by UTF-8 name bytes.
A serialized page has a 900 KiB budget, reserving space for host resource envelopes,
so a page may be shorter than its limit. Cursors bind canonical root, directory and
filters and resume after the last name, without keeping a server-side snapshot.
`stat` returns `{path,kind,size,modifiedMilliseconds}`; `kind` is `file`,
`directory`, `symlink` or `other`, and unavailable/pre-epoch timestamps are null.
The leaf's own metadata is returned; ancestor links are refused.

Reading accepts `maximumBytes` in 1–131072, default 131072, and returns
`{path,source:"disk",byteCount,isTruncated,identity,text?,encoding?,base64?}`.
It reads at most the limit plus one byte, discards the sentinel and hashes only
the returned prefix. `identity` is `{sha256,byteCount,isTruncated}` and describes
those exact bytes, not an atomic whole-file snapshot. Strict UTF-8 without control
characters except tab/CR/LF returns text with `encoding:"utf-8"` (BOM preserved);
all other prefixes, including incomplete UTF-8, use standard base64. Exactly one
of text/base64 is present. No editor buffer is consulted.

Unix walks held directory descriptors with `openat/O_NOFOLLOW`; Windows rejects
reparse points and retains directory handles without write/delete sharing.
Non-regular files cannot be read. These commands reject `remoteWorkspace` before
local I/O. Missing roots use `workspace_not_found`, missing entries use
`entry_not_found`, link traversal and access failures use `permission_denied`,
and other I/O failures use `unknown`. Enumeration and chunk reads check cancellation
and a 30-second deadline; native filesystem calls may still block in the kernel.
The host checks context/root ownership and wraps returned paths as resources;
it maps the Core errors to the public API-06 errors.
Fixture: `rust/fixtures/workspace/read-v1.json`.

`workspace.createEntry`, `workspace.renameEntry`, `workspace.copyEntry` and `workspace.resolveEntry`
change and name entries below a local workspace root on a plugin's behalf (plan API-11). Each takes
`root`, the absolute path of the root as the host spells it, and `path`, the entry below it.
`createEntry` can take optional `createParentsFrom` for files and directories. This host-only
field names an existing directory inside the workspace (`""` for the root) that must be a strict
ancestor of `path`. Core may create missing intermediate directories below it without following
links. The suffix is limited to 32 components. On failure newly created empty directories are
removed where possible. Omitting the field continues to require an existing parent.

`createEntry` takes `{ root, path, kind, text?, linkTarget?, createParentsFrom? }`: `kind` is `file`, `directory` or
`symlink`; a file takes optional UTF-8 `text`, and a link takes the `linkTarget` it stores verbatim,
absolute or relative to the link's directory, which may leave the root or name nothing. On Windows each
`/` of `linkTarget` is stored as `\`, and the link is a directory link when the target is an existing
directory at creation, otherwise a file link. `renameEntry` and `copyEntry` take
`{ root, path, target }`, `target` being the full new path in the same root. `copyEntry` additionally
accepts optional `sourceRoot`, an absolute local directory explicitly authorized by the native host
for a user-initiated system clipboard paste. When present, `path` is relative to `sourceRoot`, while
`target` remains relative to `root`; omission preserves the single-root behavior. Each parent is
checked against its own root, links stay links, descendant copies and replacement remain forbidden.
This is a host C ABI extension, not a public plugin field: plugin workspace methods must retain
context-root authorization and must not forward a plugin-supplied `sourceRoot`. `renameEntry` rejects
this field. Native clipboard cases are pinned by `rust/fixtures/workspace/clipboard-copy-v1.json`.
`resolveEntry` takes
`{ root, path }`. Every command returns `{ path, fullPath, kind }`: `fullPath` is spelled from the
`root` the host sent, as its open documents name the entry, and `kind` is `file`, `directory`,
`symlink` or `other`.

A path is `/`-separated with no empty, `.` or `..` component, and on Windows every component must be
one Windows stores as written (no reserved name such as `CON`, no trailing dot or space, none of
`\ : * ? " < > |`); the root itself is not an entry. The directory holding the entry must exist and
resolve inside the root, so no entry is created or moved through a link that leaves it; the last
component is never followed, so a link is renamed, copied or resolved as a link, and a copied
directory keeps its links as links. Nothing is replaced: macOS and Linux rename with one exclusive
system call (`renamex_np` with `RENAME_EXCL`, `renameat2` with `RENAME_NOREPLACE`) and fall back to a
check before the rename on volumes that refuse it; Windows renames with `MoveFileExW` without
`MOVEFILE_REPLACE_EXISTING`. A rename that only changes the case of a name on a file system that
ignores case is not a collision, and a target naming the source itself is. A directory is never moved
or copied into itself. A copy that fails part way removes what it created.

Errors are `invalid_request` (a malformed path or root, fields that do not match the `kind`, a
directory moved into itself), `permission_denied` (a parent that resolves outside the root),
`workspace_not_found` (no root), `entry_not_found` (no entry, or no parent directory), `entry_exists`
(the target exists), and `unknown` with the system's message in `details` for anything else, such as
Windows refusing to create a link without Developer Mode or elevation. Saving and moving the open
documents under an entry, the system trash and refreshing the project tree stay with the host.

`history.planEvent` takes `{ event }` and returns `{ snapshots: [{ source, reason }] }`. `source` says
whose text the host records: `beforeChange` (the text an event replaces), `afterChange` (the text it
produced) or `editorBuffer` (unsaved editor text that is discarded). A save or auto-save records
`beforeChange` and `afterChange`, so a snapshot of the saved state exists immediately. An
external change records the text before it as `beforeExternalChange` and the text after it as
`externalChange`; de-duplication drops the first when a save already recorded that text.
Cases are in `rust/fixtures/history/event-plan-v1.json`.

The directory-action sequence contract is `rust/fixtures/workspace/directory-actions-v1.json`.
Role changes retain include exceptions, explicit exclusion deletes only its own exception,
and canceling Git exclusion preserves the current role. Only canceling a manual exclusion
restores the remembered role. Manual ancestor exclusion cannot be overridden.

`revision` is the requesting owner's release token. Explicit policy replacement or legacy `configureIndexing` refresh
replaces only that owner's token; other owners retain their valid release tokens; internal Git watcher refreshes retain it while advancing a
separate Core-only scan generation used by index and language-service caches.
Changing settings or `refresh: true` retires the old generation and discards its
cache. Hosts persist settings in application storage and reinstall them on project
open. Consumers must not create a new policy root for a scoped search; search scopes
are subsets of the registered project root. `paths` asks for additional effective
directory reasons without changing the generation. `excludedDirectories` is a
resolved, lazily populated set, not a complete enumeration of the filesystem.
`gitIgnoreFailed` means automatic decisions are incomplete; manual exclusions remain
in force. Hosts must display this state instead of treating it as empty rules.

Tree listings deliberately remain available. Snapshot inventories, filename and
content indexes, symbols and replacement preview candidates obey the policy.
Generated filename search cannot bypass it. Language-server working-copy sync is
blocked for excluded paths. Rust and Go receive native configuration overlays that preserve user settings;
other providers may continue background scanning and hosts must display that limitation.

`workspace.snapshot.incompleteDirectories` is present when optional child directories
could not be scanned. Hosts retain browsing but must not treat that inventory as an
authoritative deletion list or refresh automatic analysis from it. Root failures and
cancellation remain errors. `workspace.releaseIndexing` removes only the matching owner/token lease. The last
release retires the policy and clears cached Git decisions and indexes; a small retired policy record rejects late work
until the next explicit configuration for that root.

`workspace.search.scopePaths` optionally limits candidates to workspace-relative
files or directory subtrees before applying result caps. It never establishes a new
policy root. Empty scopes search the full registered project.

Inventory snapshots, search (including Search Everywhere and its pages), index
warm/update requests and replacement previews accept optional `workspaceRoots`:
the absolute native roots explicitly opened in the calling workspace. Omission or
an empty array preserves single-root behavior. Core canonicalizes the roots and
prunes strict descendant roots from the current root's inventory and indexes;
the host queries each descendant using its own policy. Directory listing remains
available. Explicit replacement paths and text overrides cannot bypass ownership.
The effective descendant set is part of each index cache key and is retained for
save/watcher updates. It is request-local, never inferred from process-global
indexing policies or retired roots. Hosts discard in-flight results when their
workspace root set changes. Removing a nested root restores parent scanning.
An unavailable non-current root does not fail a scoped request for an accessible
root; a missing descendant retains its ownership boundary until removed by the host.

### Consumer tool preferences (development)

`toolchains.resolveConsumerPreferences` accepts `{document, directory, consumer?, tool, fixed?}`.
The document follows `toolchain-consumer-preferences-v1.schema.json`; `directory` is workspace-relative
and `consumer` is an inert `pluginID/contributionID` identity. A non-null explicit Run `fixed` value
wins. Otherwise the nearest consumer choice precedes general directory/workspace choices.
`inherit: workspace` reads the workspace tool afresh; `inherit: consumer` in a directory reads that
consumer's workspace preference and then the workspace tool. A consumer's `inherit: tool` reads
the general tool at the original requested directory, including its nearest general override;
following a workspace consumer reference preserves that original directory. General tool entries
cannot refer back to consumers or to themselves, so the reference graph cannot form cycles.
An absent general choice returns `fixed: null`,
which means the normal toolchain resolver still owns automatic/project/global selection.

The response is `{status: ok, preferences: {fixed, source, inheritance, stored}}`, or the standard rejected
`plugin.toolchain.invalidParams` / `plugin.toolchain.limitExceeded` envelope. Fixed values remain
inert inputs to the existing resolver; this command cannot register a tool, prove package trust,
resolve a version, write preferences or grant permission to run a program. Native consumers must
recheck their source bytes and active definitions after discovery. The shared fixture is
`rust/fixtures/toolchains/consumer-preferences.json`. The machine-local Run document stores it at `toolchain.preferences`. Run editor updates omit to
preserve, or pass an empty v1 document to reset. `runConfig.projectToolchain` returns the inert
`toolPreferences` alongside existing fields. The native host supplies the current
installed plugin/build-system contribution identity; both native Build consumers read these preferences
before the existing proof pipeline and recheck their bytes afterwards. `stored` is the value at exactly
the requested scope, or null when that scope inherits. It is separate from the resolved `fixed` input.

`toolchains.editConsumerPreferences` accepts `{document, directory, consumer?, tool, value}`.
`value` is required: null removes only that scope's override; otherwise it is a fixed selection or
an allowed symbolic inheritance reference. The command validates both the original and edited
documents, preserves siblings, prunes empty containers along the edited path, and returns
`{status: ok, edit: {document, preferences}}`. Resetting an absent value is a no-op.

`runConfig.updateToolPreferences` accepts `{root, preferences}` and returns the `changes` of
the local layer. It replaces only `toolchain.preferences`;
it does not materialize legacy language/build defaults, migrate v1 Run entries or modify other fields.
It reads the local layer's files and writes none of them. Unknown document
versions are rejected without numeric narrowing. The native adapter owns bounded reads, cancellation,
read-only package boundaries, optimistic comparison, metadata-preserving atomic replacement and
read-back. No editor command discovers or executes tools. Global defaults and complete one-time
legacy migration remain incomplete; these APIs alone do not complete Stage D.

### Test run verdict

`build.resolveTestRunOutcome` takes `{ termination, scope, summary? }`, where
`termination` is `{ kind: "exited", exitCode }`, `{ kind: "timedOut" }` or
`{ kind: "cancelled" }`, `scope` is `workspace`, `project`, `suite` or `case`,
and `summary` is the `{ total, passed?, failed?, errors?, skipped? }` the
provider's decoded results reported, or `null` when the run has no structured
results. It returns `{ outcome, success, exitCode }` with `outcome` one of
`passed`, `testsFailed`, `exitedWithError`, `noTestsMatched` (an explicit suite
or case ran nothing), `noTestsFound` (a project or workspace scope ran nothing),
`timedOut` or `cancelled`. Interruptions never claim a test outcome, reported
failures outrank the exit code, a non-zero exit outranks an empty result, and a
zero exit with decoded results but no executed test is not a pass. Counts that
exceed `total` are `InvalidRequest`. No tool or selector syntax is interpreted.
Hosts localize the outcome. Cases: `rust/fixtures/build/test-run-outcome-v1.json`.

### Test history merge

`build.mergeTestOutcomes` takes `{ previous, incoming, scope }`: `previous` and
`incoming` are lists of result identifiers (strings) in display and report order,
and `scope` is `{ ids?, prefixes? }`, the identifiers the run replaces. A result is
covered when its id equals one of `ids` or starts with one of `prefixes`; an empty
scope covers nothing and an empty prefix is `InvalidRequest`. It returns
`{ entries: [{ source, index }] }` with `source` `previous` or `incoming` and
`index` the position in that input: covered history entries are dropped, the
others stay in place, then the run's covered results follow. Incoming results
outside the scope are discarded, and for a repeated id the later entry wins.
Core compares strings only: hosts keep the result payloads, and the provider
adapter builds the scope (for example turning a parent result `suite` into the
prefix `suite/`). Cases: `rust/fixtures/build/test-outcome-merge-v1.json`.

### Variable and disassembly paging

`debug.planVariablePage { variablesReference, namedVariables?, indexedVariables?, pageSize }`
returns a cursor `{ variablesReference, pageSize, segments, loadedPages, next? }`.
Named children page before indexed ones; without counts the container pages
unfiltered until a short page. `next` is the `{ filter?, start, count, remainingCount? }`
to send as `debug.inspect` `variableFilter`/`start`/`count`; it is absent once the
container is exhausted. `debug.reduceVariablePage { state, requested, page, newItemCount }`
takes the page's `{ name, value, type?, evaluateName?, variablesReference }`
identities and how many of them the host did not already show, and returns
`{ accept, state }`. `accept: false` means the host drops the page: it answers an
older cursor or repeats a page (an adapter that ignores `start`). Paging stops on
an oversized page, a page of only known children, the reported count, or a short
page without a count. Hosts keep the page size, expansion and child identity.
Cases: `rust/fixtures/debug/variable-page-plan-v1.json`.

`debug.planDisassemblyWindow { direction, reference, count, instructionsBefore? }`
returns a fetch whose `request` is the exact DAP `disassemble` arguments;
`direction` is `around` (the first window, `instructionsBefore` of `count` above
the instruction pointer), `before` or `after` (one listed edge).
`debug.reduceDisassemblyPage { fetch, reply, knownAddresses? }` takes the reply as
`{ kind: "instructions", instructions: [{ address, instruction, instructionBytes? }] }`,
`{ kind: "rejected", message }` (the adapter answered `success: false`) or
`{ kind: "failed", message }` (transport, timeout, cancellation) and returns
`{ kind: "request", fetch }`, `{ kind: "page", keep, exhausted }` or
`{ kind: "failed", message }`. `keep` indexes the reply's addressable
instructions (empty padding removed) not already in `knownAddresses`, compared
as canonical address text. A refused first window with a negative offset is
retried from the instruction pointer; a refused edge page is halved down to one
instruction, then the known edge is probed: only an edge that still
disassembles ends the direction (`exhausted`), otherwise the refused window's
message is returned. Transport failures are never treated as a boundary.
Addresses are never parsed or offset by Core or hosts. Hosts keep the viewport,
scroll anchor and rendering. Cases: `rust/fixtures/debug/disassembly-paging-v1.json`.

### Memory window

`debug.planMemoryWindow { address }` places the memory view's bounded `readMemory`
window at the address the user typed or the selected frame's instruction pointer.
It returns `{ address, request }`, where `request` is the exact DAP `readMemory`
arguments `{ memoryReference, offset, count }` and `address` is what the address
field shows. An address written as a number (`0x` hexadecimal or decimal, as DAP
writes a `readMemory` reply's `address`) is shown in lowercase `0x` hexadecimal and
read from the 64-byte boundary at or below it, so its byte sits in its row for every
bytes-per-row choice (8, 16, 32 and 64). Any other reference is opaque: it is
trimmed, read from offset 0 and never parsed. Empty, multi-line or overlong
addresses are rejected. `debug.locateMemoryWindow { window, start?, length }`
takes the window unchanged with the reply's `address` and returned byte count and
returns `{ base?, mark? }`: `base` is the first returned byte's address in lowercase
`0x` hexadecimal (rows are labelled with their offset added to it, or with their
offset in the window when it is absent) and `mark` is the index of the byte at the
address read, absent when the reply does not hold it. A window that does not match
its address is rejected. Addresses cross the protocol as strings. Hosts own the
transport, rows, radix and scrolling. Cases: `rust/fixtures/debug/memory-window-v1.json`.

### Windows source-breakpoint relocation

Windows forwards the editor's exact source-preserving edits to
`debug.relocateBreakpoints` and converts its zero-based store lines to/from Core's
one-based lines. The context-expanded patches used to synchronize the editor's
source mirror must not be used as anchor edits: unchanged neighboring code must
not be treated as deleted. The existing cases in
`rust/fixtures/debug/breakpoint-relocation-v1.json` cover both platforms.

Each native multi-cursor event is sent as one batch of original-source edits;
Core applies the edits before projecting anchors. Rapid events serialize or share
one ordered request, split views share a mutation identity, and launch reads the
current owner after all pending relocations complete.

## Markdown rendering

`markdown.render` accepts `{ "source": "<Markdown text>" }` and returns
`{ "html": "<sanitized HTML fragment>" }`. The existing Comrak dialect and
Ammonia sanitizer are shared by macOS and Windows; platforms must not parse
Markdown again or fall back to another dialect. Closed leading `---` front
matter is omitted, not rendered as a platform-specific property card.
Code fences preserve whitespace and language classes, and rendered elements
can contain `data-sourcepos` attributes. Platform syntax coloring must preserve
these attributes and the original decoded code text.

Raw formatting HTML can survive, but scripts, executable attributes, embeds,
arbitrary inline styles and unsafe URL schemes are removed in Core before
embedding. Inline `<svg>` keeps its drawing elements (shapes, text, `use`,
`image`, gradients, patterns, clips, masks, markers and the non-loading filter
primitives) with their geometry and presentation attributes; `script`,
`foreignObject`, `style`, the animation elements, `feImage` and the `style`
attribute are removed, and `use`/`textPath` may only reference `#id` in the
same document. Frontends request the command off their window thread, discard
responses to an older revision of the source and show the sanitized fragment
unchanged if syntax coloring, math or diagram rendering fails. Render failures
are shown as localized text; there is no frontend Markdown parser fallback.

`markdown.resolveReference` decides what one link destination or image `src` of
a rendered document points at, so every preview follows and loads the same
things. It accepts:

```json
{
  "documentPath": "/workspace/docs/guide.md",
  "workspaceRoot": "/workspace",
  "reference": "../assets/logo.svg?v=2",
  "purpose": "resource"
}
```

`workspaceRoot` is optional. A document inside it has the workspace as its
scope; without it, or for a document outside it, the scope is the document's
folder. `reference` is the attribute exactly as the HTML holds it. `purpose` is
`link` for a click and `resource` for an image the page loads. The response is
tagged by `kind`:

| kind | purpose | fields | meaning |
| --- | --- | --- | --- |
| `external` | link | `url` | An http, https or mailto address for the system's browser or mail client |
| `remote` | resource | `url` | An http or https address with a host; the frontend downloads it under its proxy policy |
| `anchor` | link | `anchor` | A `#fragment` of the document, without `#` and percent-decoded |
| `file` | both | `path`, `mime` for a resource | A file of the machine |
| `none` | both | — | Nothing is followed or loaded |

Addresses come back normalized as a browser reads them, and a scheme-relative
`//host` address gets `https:`. Any other scheme, including `file:`, `data:`,
`javascript:` and a one-letter Windows drive, is `none`. A path drops its query
and fragment and is percent-decoded; `/path` starts at the scope's root and any
other path at the document's folder, with `.` and `..` resolved lexically. A
link's `file` is that lexical path, which need not exist. A resource's `file`
must stay inside the scope both lexically and after Core resolves symbolic
links, must be an existing regular file, and must have an image extension
(`apng`, `avif`, `bmp`, `gif`, `ico`, `jpeg`, `jpg`, `png`, `svg`, `webp`); its
`path` is canonical and `mime` names the type. Otherwise the resource is
`none`. Frontends read a resource file without following another link and do not
load what this command refuses.

Shared examples: `rust/fixtures/editor/markdown-render-v1.json`,
`markdown-html-v1.json` and `markdown-rich-content-v1.json`.

### Markdown source editing

`markdown.editPlan` accepts a line window `source`, optional preceding context
`prefix` (together at most 1 MiB), `selectionStart`, `selectionLength`, optional
`crlf` (default false), and `action`. Offsets count UTF-16 units in the window,
excluding the prefix. The host supplies confirmed Markdown context and skips
requests when the context cannot be established. `format` lists available
action IDs only (ignore edit fields). `bold`, `italic`, `strikethrough`,
`inlineCode` and `link` return one replacement. An existing link returns
`selectOnly: true` to select its destination without editing. Only a complete
single-line code span or its full literal can be unwrapped. `slash` returns
ordered matches on a blank line for `h1`–`h6`, `table`, `code`, `quote`,
`divider`, `bulletList`, `orderedList` and `taskList`. The host owns the
trigger, explicit selection and cancellation.
Each edit has `action`, `replacedStart`, `replacedLength`, `text`, and the
resulting `selectionStart` and `selectionLength`. An empty array means no
applicable action. See [examples](../fixtures/editor/markdown-edit-plan-v1.json).

### Markdown heading outline

`markdown.outline` accepts `{ "source": "<Markdown text>" }` and returns
`{ "symbols": [...] }`, the headings of the source as a tree in the normalized
document-symbol shape `lsp.request` returns for `textDocument/documentSymbol`.
Hosts show it where they show a language server's symbols, so a Markdown file
has a structure without a language server, and it lists the headings the
preview's outline lists: the source is parsed with the dialect of
`markdown.render`.

- Every heading Comrak parses is listed in document order, including ATX and
  setext headings inside block quotes, lists and alerts. Front matter, code and
  raw HTML headings such as `<h2>` are not headings.
- `name` is the heading's text as the preview shows it: text, inline code, math
  literals and shortcode emoji, without images, footnote references and HTML
  tags, with each run of whitespace collapsed to one space and the ends trimmed.
  A heading whose name is empty is left out, and its section belongs to the
  heading before it.
- A heading is a child of the nearest heading before it with a lower level, so a
  skipped level nests one step.
- `kind` is `15` (`SymbolKind.String`, as editors mark Markdown headings);
  `detail` and `containerName` are `null`, `tags` is empty and `deprecated` is
  `false`.
- Positions are zero-based lines and UTF-16 columns (`{ line, utf16Column }`);
  `\n`, `\r\n` and a lone `\r` end a line. `selectionRange` covers the heading
  from its first character to just after its last, a setext heading's underline
  included. `range` is its section: from the start of its first line to the start
  of the line of the next heading of the same or a higher level, or to the end of
  the source.

Hosts request the outline off their window thread, discard a response to an
older revision of the source, and bound the source size they send as they bound
the preview's.

Shared examples: `rust/fixtures/editor/markdown-outline-v1.json`.

## HTML file preview

An HTML file is previewed as a static site, so a page loads its stylesheets,
scripts, images, fonts, media and neighbouring pages the way a static web server
would serve them. Both commands accept:

```json
{
  "documentPath": "/workspace/site/index.html",
  "workspaceRoot": "/workspace"
}
```

`workspaceRoot` is optional and sets the site's root exactly as it sets the
scope of `markdown.resolveReference`: the workspace for a document inside it,
otherwise the document's folder. `htmlPreview.site` returns
`{ "root": "/workspace", "address": "site/index.html", "mime": "text/html; charset=utf-8" }`;
`address` is the document's path from the root with each segment
percent-encoded, which the frontend appends to the address it serves the site
from, and `mime` is the content type the document is served as, by its
extension like the site's other files. A `documentPath` that is not absolute is
`invalid_request`.

`htmlPreview.resolveRequest` adds `"path"`, the requested path from the root as
the web engine reports it: percent-decoded, `/`-separated, without query or
fragment, and empty for the root. Core does not decode it again. The response is
tagged by `kind`:

| kind | fields | the frontend serves |
| --- | --- | --- |
| `document` | — | The editor's text of the document as the site's `mime`, so unsaved edits show |
| `file` | `path`, `mime` | The canonical file `path`, read without following another link, as `mime` |
| `directory` | — | A page that sends the browser on to the folder's `index.html` |
| `denied` | — | HTTP 403 |
| `none` | — | HTTP 404 |

The path resolves lexically from the root and must stay inside it before and
after Core resolves symbolic links; a segment holding `\`, `:` or NUL is
`none`. A path that reaches the document, under any name, is `document`. A
hidden name (one starting with `.`) is `denied`, except the leading folders the
document's own folder shares, so a page inside `.github/pages` can load its
neighbours but not `.git/config`. A file with a key or certificate extension
(`jks`, `key`, `keystore`, `p12`, `pem`, `pfx`) is `denied`. Otherwise an
existing regular file is `file`, a folder whose `index.html` is a regular file
inside the root is `directory`, and anything else is `none`. `mime` comes from
the file's extension, with text types in UTF-8 and
`application/octet-stream` for an unknown one.

The page runs the document's scripts, so frontends trust nothing it requests:
they serve only what this command answers, never write through the site, and
handle top-level navigation away from it with the link policy of
`markdown.resolveReference`.

Shared examples: `rust/fixtures/editor/html-preview-v1.json`.

### Structured logging of recoverable LSP maintenance warnings

`lsp.pollEvents` log observations may carry the existing `error` object even at
WARN severity. Its code and stage describe a recoverable diagnostic; `type:log`
does not transition session state. Codes have one meaning:

| code | stage | meaning |
| --- | --- | --- |
| `upstreamStderr` | `stderr` | The language server wrote to stderr |
| `stderrReadFailed` | `stderr` | Reading the language server's stderr failed |
| `shutdownTimeout` | `shutdown` | The shutdown deadline passed and Core forced termination |
| `processCleanupFailed` | `cleanup` | The language-server process could not be cleaned up |

Each code names exactly that observation.

Hosts persist these controlled identities, never the raw detail, URL, output or argv.

### Batched breakpoint relocation snapshots

`debug.relocateBreakpoints` retains the single `edit` input and also accepts `edits`, an array of non-overlapping original-source UTF-16 replacements. Character anchors are retained until the complete batch finishes; only then are positions projected and duplicates merged. LF, CRLF and lone CR are line boundaries.

Optional `editBatches` contains up to 127 additional editor mutations in order,
with up to 4096 edits and 64 MiB of replacement text across those additional
batches. Each batch uses UTF-16
offsets in the text produced by the preceding mutation. Core projects and
deduplicates breakpoints after each mutation, exactly as for separate calls, and
keeps `originalIndices` relative to the request's original breakpoint list.

The response's `originalIndices` array identifies the zero-based input breakpoint
that survived for each entry in `breakpoints`, in the same order. It allows a host
to preserve breakpoint identity after relocation and collision resolution.

Optional `document: {id, version}` enables bounded process-local source reuse. Version 1 supplies `source`; each subsequent version increments by one and omits source. Missing or stale snapshots fail closed. The cache holds four sources of at most 16 MiB each, evicts least-recently-used entries, and never writes runtime resources. Hosts reset with a new identity when the exact source chain changes.

### Engine logging v2 handoff (PR3)

`lsp.startServer` adds optional `role` (`language_server`, `vcs`, `build`,
`toolchain`, `backend`; default `language_server`) and optional `logSubject`.
The host supplies the registered VCS ID as `logSubject` for `role:vcs`.
The start response additionally returns `channel`, derived by Core from these
identities, so hosts can register trace I/O without rebuilding routing rules.
Core does not parse prefixes or colons in `providerId`. Routing is:

| Role | Catalog channel | Identity field |
| --- | --- | --- |
| `language_server` | `lsp/{server}` | `providerId` |
| `vcs` | `vcs/{provider}` | `logSubject` |
| `build`, `toolchain`, `backend` | `plugins/{plugin}/host` | `pluginId` |

Every dynamic segment passes `validate_segment`. Invalid or missing identities
use `invalid-` followed by the first 32 lowercase SHA-256 hexadecimal digits of
that identity (the opaque provider ID when the selected identity is absent).
This deterministic fallback preserves evidence and startup compatibility for
language IDs such as `c++`; it never exposes the original invalid text as a path.
`pluginId` in the event remains the original ownership identity, independently
of the validated catalog routing field. Hosts must use `fields` and `channel`
from Core, never rebuild the route from `providerId` or `pluginId`.

Log runtime events retain `type:"log"`, sequence, providerId, sessionId,
level, message, detail and error. They add `channel`,
`pluginId?`, `role`, `event` (catalog ID), `catalogLevel` (canonical uppercase v2 level), and `fields` (normalized scalar disk
fields). `type` is the actual JSON discriminator; there is no `kind` wire key.
Catalog metadata determines canonical v2 severity; the old `level` remains a v1
compatibility value, including its historical `warning` spelling. To pass one
fact to `diagnostics.encodeLogBatch`, the host supplies a timestamp and its own
session sequence and uses `catalogLevel`, the catalog's uppercase severity. It sets
`validateCatalog:true`; catalog-derived channel and message are authoritative.
The special system event `log.dropped` uses the validated session channel.

```json
{"type":"log","sequence":17,"providerId":"opaque:git:provider","sessionId":"lsp-1","level":"info","message":"window/logMessage","detail":"{\"type\":2,\"message\":\"upstream warning\"}","channel":"vcs/git","pluginId":"io.example.git","role":"vcs","event":"vcs.message.logged","catalogLevel":"INFO","fields":{"provider":"git","diagnostic":"upstream warning","severity":"warning"}}
```

`window/logMessage` and `window/showMessage` produce `*.message.logged` and
`*.message.shown`. The `severity` token is `error|warning|info|log|debug`.
Upstream diagnostics pass through the shared text normalization/redaction
boundary. Other notifications record only their method, never the payload.
Existing v1 `detail`, `message`, and `level` remain byte-for-byte compatible,
including `projectCount=N`, navigation format strings, and original notification
JSON. V2 source inputs travel independently of detail; Core never parses v1
detail to construct catalog fields. The one stderr framing change is explicit:
v1 detail is now each complete line (without LF/trailing CR), including its
spaces, rather than a trimmed arbitrary read chunk. The existing reader bounds
and overflow rules below apply. New dropped facts use `count=N`, not JSON detail.
Legacy detail is not a v2 persistence input. Trace catalog level is DEBUG while
its historical v1 level remains info.
Core lifecycle transitions attach `*.session.updated`, `channel`, `pluginId`,
`role`, `fields:{server|provider|plugin,state}`, and `catalogLevel:DEBUG` to the
existing `type:"stateChanged"` event. They pass through the same
`prepare_catalog_event` boundary as log facts. They never add a v1 `type:"log"`
row, and existing type/state/sequence/message/error fields remain unchanged.
Hosts decode and forward optional structured identity independently of the event
kind, once before event-specific handling; this also covers VCS, build, toolchain
and backend sessions. Core owns these session lifecycle states and protocol
initialization; hosts add no launch-stage or cache-maintenance events of their
own. Host ready/terminated callbacks retain v1 buffer lines without duplicate v2 facts.
Stderr is framed by LF, removes a trailing CR, ignores empty lines, flushes the
last partial line at EOF, and keeps at most 4096 bytes per line while discarding
the remainder through LF. `truncated:true` marks the reader limit. Catalog text
normalization then redacts and caps the diagnostic at 1024 UTF-8 bytes.
The reader accepts at most 200 nonempty lines in each monotonic elapsed-second
window. Suppressed counts produce `log.dropped` on the next reader observation
in a later window or on reader completion, including read failure. No idle
background timer is installed.

`lsp.setDetailedDiagnostics` accepts `{sessionId,enabled}` and returns `{}`.
It sends `$/setTrace` with `{"value":"verbose"}` when enabled and
`{"value":"off"}` when disabled. Sessions start disabled; only enabled
sessions emit `*.trace.received` (DEBUG). Only the summary `message` enters v2,
limited to 1024 UTF-8 bytes before shared text redaction and control removal.
The `verbose` field is excluded because it can contain raw RPC bodies and source
text; the legacy in-memory detail remains compatible. The gate changes only
after a successful ordered write. Before the initialize handshake completes, the command
only stores the latest desired value; an enabled value is sent after `initialized`
in the ordered handshake batch. Disabling it before that batch cancels the pending
enable without sending any trace notification. Invalid payloads or terminal
sessions fail through the existing Core error envelope; transport errors keep the existing session
failure/cleanup behavior. This does not change showMessage handling.

```json
{"version":1,"command":"lsp.setDetailedDiagnostics","payload":{"sessionId":"lsp-1","enabled":true}}
```

```json
{"id":null,"ok":true,"data":{}}
```

`diagnostics.drainCoreEvents` accepts `{}` and atomically returns
`{events:[{ts,level,event,channel,op?,fields}],dropped}` in the ordinary Core
success envelope. It drains a process-owned queue shared across workspaces,
with at most 256 normalized entries. Overflow and exact duplicate pending
facts increment a saturating `dropped` counter; draining resets the counter.
The host converts `dropped` to `log.dropped` on its application channel.
`record` accepts only catalog events whose owner is `lithe-core`: logging error
`-32059` means Core event owner mismatch, exclusively; existing `-32053` through
`-32058` retain their catalog and collection meanings.

`lithe_core_install_log_waker(callback, context)` registers the host's single
log writer for a pending-fact signal; a later install replaces the earlier one
and a null callback is ignored. Core invokes the callback at most once per drain
cycle: when the first fact or drop is queued after a drain, and immediately at
install when facts are already pending. It runs synchronously on the recording
or installing thread, must not unwind or call back into Core, and only schedules
the writer's existing drain. `lithe_core_remove_log_waker(context)` returns 1 when
`context` owned the registration and 0 otherwise; after it returns, Core never
invokes the callback with `context`. The waker belongs to the existing queue:
there is no second writer, file handle, background task, or poller. The queue
observes UTC at the Core event boundary; host
session sequences are assigned at drain ingestion. Project skips retain only
workspace-relative paths and stable error categories; cleanup facts retain
only categories, excluding remote addresses, output, and scratch names.

```json
{"version":1,"command":"diagnostics.drainCoreEvents","payload":{}}
```

```json
{"id":null,"ok":true,"data":{"events":[{"ts":"2026-11-03T08:00:00.000Z","level":"WARN","event":"app.workspace.directory_skipped","channel":"app","fields":{"path":"src/inaccessible","error":"Directory traversal failed","error_code":"permission_denied","error_domain":"core"}}],"dropped":0}}
```

`diagnostics.configureCoreEvents` accepts `{debug:bool,roots?:[string]}` and
returns `{}`. Unknown fields fail with `invalid_request`. It sets the process-wide
admission gate for DEBUG Core facts: `debug:false` rejects every DEBUG fact,
`debug:true` without `roots` admits DEBUG on every channel root, and
`debug:true` with `roots` admits DEBUG only on the listed roots. The default is
disabled. Rejected DEBUG facts return success to their producer, are never
queued and never count as dropped, so background traces cannot fill the
256-entry queue and displace later WARN or ERROR facts. INFO, WARN and ERROR
are always admitted. Producers that build expensive fields check the gate first.

```json
{"version":1,"command":"diagnostics.configureCoreEvents","payload":{"debug":true,"roots":["app","vcs"]}}
```

```json
{"id":null,"ok":true,"data":{}}
```

`diagnostics.recordPluginOperation` records one terminal result of a declarative
plugin contribution: work a plugin declares in its manifest that the host or a
Core engine executes, so no plugin process can report it through `lithe/log`. It
accepts `{pluginId,operation,outcome,stage?,durationMs,operationId?}` with no other
keys and returns `data:{result:{}}` once the fact is queued, or
`data:{error:{code:-32064,reason}}`. `outcome` is `finished|failed`; `stage` is
required for `failed` and forbidden for `finished`. `durationMs` is monotonic
milliseconds up to 2^53-1. `operationId` is 1-128 bytes of ASCII letters, digits
and `._:/-`: the SDK `operationId` grammar without `$`, because the record also
uses it as its `op`, whose grammar has no `$`. The fact becomes
`plugins.operation.finished` or `plugins.operation.failed` on
`plugins/{plugin}/host`, the same events and channel an SDK-backed plugin writes,
with fields `plugin`, `operation`, `duration_ms` and, for failures, `code`.
Cancellation is never recorded. No plugin output, path or error text is accepted.

Each accepted `operation` is one row of Core's contribution table. The row's
lifecycle decides which stages exist and which `host.*` code each stage means, so
a code has one meaning across every contribution with that lifecycle:

| `operation` | Contribution | Lifecycle |
| --- | --- | --- |
| `languageServer/start` | `languageServers[]` | process start |
| `debugAdapter/start` | `debugAdapters[]` | process start |
| `lithe/build/model` | `buildSystems[].model` command source | command run |
| `lithe/build/dependencies` | `buildSystems[].dependencies` command source | command run |
| `lithe/build/discoverTests` | `buildSystems[].test.discoveryCommand` | command run |
| `terminalProvider/open` | One consented terminal provider load, including binding | native open (below) |
| `nativeView/open` | `nativeView` on either surface, after explicit consent | native open (below) |
| `commandInstaller/install` | `commandInstallers[]` installation the user confirmed; `decode` when a provided command is missing after a successful exit | command run |

| `stage` | Process start | Command run |
| --- | --- | --- |
| `plan` | rejected | `host.planFailed` |
| `resolve` | `host.executableUnavailable` | `host.executableUnavailable` |
| `launch` | `host.launchFailed` | `host.launchFailed` |
| `initialize` | `host.initializeFailed` | rejected |
| `timeout` | `host.timedOut` | `host.timedOut` |
| `exit` | `host.exitedEarly` | `host.commandFailed` |
| `decode` | rejected | `host.outputInvalid` |

For `nativeView/open` or `terminalProvider/open` the desktop host reports once per consented attempt,
not per frame. Only `resolve` (owner, file, links or digest), `launch` (load)
and `initialize` (ABI, binding or open) are valid failure stages, using the
process-start codes above. Cancellation is not a failure. No path, digest,
library data or error text belongs in the record.

An unknown operation, a stage the lifecycle cannot reach, an unknown key, an
explicit `null` for an optional key, an invalid operation ID or an out-of-range
duration all return -32064. Whoever executes the attempt records it. The host
records debug adapter starts and build commands itself.

A debug adapter start uses the debug session ID as `operationId`, so it
correlates with that session's own debug records. It runs from launch
resolution until the adapter answers `initialize`. The adapter is reached once a
stdio process runs, or once a language server hosted adapter's socket connects.
The start records exactly one result:

- `resolve` when the adapter's settings, launch plan, program or state
  directories cannot be resolved;
- `launch` when the adapter is not reached;
- `timeout` when the hosted adapter's discovery deadline, the `initialize`
  window or a write deadline runs out;
- `exit` when a reached adapter's process or stream ends, or a stdio adapter
  stops reading its input, before it answers `initialize`;
- `initialize` for any other failure of a reached adapter before then, a refused
  `initialize` included;
- `finished` when the adapter answers `initialize`.

A start the user stops records nothing, and neither does Core refusing the debug
session, which is a host outcome.

A build command source run uses the `op` of the action that loads the build
model or its dependencies as `operationId`. It ends at:

- `plan` when the host cannot prepare the plan or its output file, or the plan
  is not a command;
- `resolve` when the build tool cannot be found;
- `launch` when the command's process does not start;
- `exit` when the command fails, which also covers output that then does not
  decode;
- `decode` when a successful command's output is not a valid document;
- `timeout` when a deadline runs out at any stage.

A load that the project's close cancels records nothing. Requests to a
provider-backed build system are the plugin's own to log.

A declarative language server is resolved by the host and supervised by Core.
The host records failures before launch, including servers that launch as
host-owned processes. Otherwise it passes
`startupOperation:{pluginId,operationId,elapsedMs}` on `lsp.startServer`. Core
accepts the handoff only for the language server role, and only when the
request's `pluginId` is absent or equals the handoff's `pluginId`; it ignores the
handoff otherwise. Core then records exactly one result:

- `launch` when `lsp.startServer` fails for any reason other than cancellation,
  including a failure to write the `initialize` request to the started process;
- `exit` when the process exits before `initialize` succeeds;
- `initialize` for any other terminal failure before then;
- `timeout` at the initialize deadline;
- `finished` when the `initialize` result succeeds.

A start that a newer indexing policy retires is cancelled and records nothing,
even after its process started. `durationMs` adds the host's `elapsedMs` to Core's own monotonic
time. Stopping before a result records nothing. A fact the engine cannot queue
increments the `dropped` counter.

```json
{"version":1,"command":"diagnostics.recordPluginOperation","payload":{"pluginId":"io.example.go","operation":"debugAdapter/start","outcome":"failed","stage":"resolve","durationMs":12,"operationId":"7c0d1f0e-3f6b-4a52-9d5e-0b7c2b0b9a11"}}
```

```json
{"id":null,"ok":true,"data":{"result":{}}}
```

`plugins.declarative.languageServerLaunchPlan.request.logDirectory` is an
optional absolute host-owned current-session plugin files directory for
`${logDir}`. Language servers and plugin backends use the same expansion.
Missing, unusable, or relative values fail with `plugin.launch.invalidRequest`
when needed; `requiredDirectories` adds `log` when used. The host creates the
provided writable directory before launch, outside all bundles and installation
resources. Validation probes cannot reference `${logDir}`. See the synchronized
[plugin contract](../../shared/plugins/contract/v1/README.md). Literal arguments that do not use
`${logDir}` remain literal. Wire examples are exercised by
`rust/fixtures/diagnostics/engine-logging-v2.json` and Core tests.

Plugin-owned sessions offer `litheLogging: { versions: [0] }` independently of
other protocols; a backend that answers `{ "version": 0 }` negotiates it.
The negotiated `lithe/log` notification is validated in Core and enters the
same bounded `diagnostics.drainCoreEvents` queue, with the installed plugin
identity selecting `plugins/<id>/host`. It never copies notification JSON into
legacy runtime detail. The four facts map to catalog INFO/ERROR/WARN/WARN,
and a live wire request ID resolves to its original host `op`; no user content
or backend-selected channel/level/message is accepted. See the
[plugin logging contract](../../shared/plugins/contract/v1/README.md#structured-plugin-diagnostics)
and `plugins/v1/fixtures/backend/plugin-logging.json`. Explicit upstream LSP message
types retain their severity through separate catalog events; unclassified
stderr is DEBUG and actual lifecycle failure is ERROR.

The desktop host (Viva/Go, `desktop/internal/logstore` in Lithe-IDEA) encodes
the facts it drains together with its own events, in one
`diagnostics.encodeLogBatch` with `validateCatalog: true`. Every drain, flush and
close calls `diagnostics.drainCoreEvents` once, keeps each fact's `ts`, `op` and
channel, and allocates the session `seq`. Core keeps one log waker per process,
so only the application's writer installs it. Its callback only wakes the
writer, which runs the same 100 ms coalesced drain that host events use. Core
and plugin facts recorded without host activity therefore reach disk and live
subscribers without an idle poller or a second writer. Closing the writer
removes the waker before the final drain.

The writer sends `diagnostics.configureCoreEvents` only when the
detailed-diagnostics state changes. A failed `configureCoreEvents` is reported
once with `app.logging.diagnostics_failed`, and is retried only after the
desired state changes again. The same state drives `lsp.setDetailedDiagnostics`
for every active plugin session the host started, for sessions started while it
is on, and for its one-shot 15-minute expiry. Sessions refusing the switch are
reported with the same event once per choice, however many refuse; a session
that ended meanwhile is not a failure. `channelCategory` maps lsp to
language, vcs to git and plugin-host processes to plugins.

Lifecycle facts that Core attaches to runtime events (`event`, `catalogLevel`,
`fields`) are forwarded to the writer once, before the host branches on the
event type. This includes the exit event and the last events read while a
session stops. The log window reads only v2 session files and the writer's
live batches. There is no in-memory v1 buffer.

`diagnostics.resolveLogChannel` additionally returns optional `pluginFilesPath`
for a `plugins/<id>/host` channel using Core's `plugin_files_path` rule. The
desktop host creates that directory under its current session with mode 0700,
checking each path segment and refusing `.`, `..` and existing symbolic links or
special files. It supplies the directory as `request.logDirectory` before a
local language server or plugin backend launch. When the directory is
unavailable, the host records `app.background.operation_failed` and omits it.
Core then rejects a launch that actually uses `${logDir}`. Remote processes
cannot write the host's log directory, so remote requests omit it and reject
`${logDir}` rather than writing into remote package or state directories.
Package installation validation uses an uncreated placeholder only to validate
expansion, never to launch.

Core directory traversal and scratch cleanup reuse PR1's
`app.search.directory_skipped`, `app.workspace.directory_skipped` and
`app.workspace.scratch_cleanup_failed`. Error message/domain are fixed; code is a
stable category without absolute paths, scratch names or remote addresses.
Remote process/upload cleanup uses ClientError categories timeout, closed,
transport, spawn, protocol, or remote_<protocol_code>; peer prose is excluded.

### Execution traces

Core records one terminal fact for each dispatched request and one for each Git
process, and hands both to the host through `diagnostics.drainCoreEvents`. Event
identities and field shapes are declared in `rust/logging/events/app.json` and
`rust/logging/events/vcs.json`; this section defines when each is emitted.

Request traces use channel `app/core`: `app.core.request.finished` (INFO),
`app.core.request.traced` (DEBUG) and `app.core.request.failed` (WARN). The
dispatcher resolves the trace `op` from the first of `origin.operation`,
`operationId` and `id` that has the `operation` shape, and the source from `origin.source` unless it is absent or `unknown`, then
`gitExecution.source`, then `unknown`. It installs `{op, source}` as thread-local context for the request's
duration, so every Git process the request starts inherits both. An error
response other than `cancelled` is `failed` and carries `error` with domain
`core`. Any other response is `finished` when the source is `user` and `traced`
otherwise; a cancelled response adds `cancelled:true`. Fields are `method`,
`source`, `duration_ms`, the optional payload `operation` selector, `trigger`,
the first absolute path among `root`, `workspaceRoot`, `repositoryRoot`, `projectRoot`,
`rootPath`, `directory` and `path` in the payload, recorded as `path`, and `remote` for
remote workspaces. No other payload content is recorded. `core.ping`, every
`diagnostics.*` command and the per-keystroke, per-frame, polling and watcher
methods listed in `request_trace::is_hot` record nothing.

Git process traces use channel `vcs/git`: `vcs.git.command.finished` (INFO),
`vcs.git.command.traced` (DEBUG) and `vcs.git.command.failed` (WARN). They are
emitted at the single execution point shared by local and remote workspaces.
A visible command runs through `execute_git` and is returned to the host as an
invocation; an internal read runs through `capture_git` and Core parses its
output. Outcomes are classified in this order:

1. A `cancelled` runner error is a cancellation; any other runner error is a failure.
2. Exit status 0 is a success.
3. An exit status that the command documents as an answer (for example 1 from
   `git diff --quiet` or `git config --get`) is a success.
4. A nonzero exit of an internal read whose source is not `user` is a success at
   this layer; the caller decides its meaning, and an error response it returns
   is recorded by the request trace.
5. Every other exit is a failure.

A failure is `failed`. A success or cancellation is `finished` for a visible
command whose source is `user` and `traced` otherwise. Fields are `command`,
`arguments`, `source`, `duration_ms`, and optionally `repository`, `remote`,
`exit_code` and `cancelled`. `arguments` is produced only by `format_arguments`:
commit message values become `<message>`, values of `-c` keys that name
credentials or personal identity become `<redacted>`, URL user information and
the shared redaction patterns are rewritten, arguments are quoted where needed,
and text beyond 1024 bytes is cut with a trailing `…`. A failure, a cancellation
or a nonzero exit adds `stderr`: the last 8 nonempty lines of the final 16 KiB of standard
error, each redacted and joined with ` | `, keeping the newest 1024 bytes with a
leading `…`. A failure caused by a runner error adds `error`, `error_code` and
`error_domain:"core"`;
the process `exit_code` is never merged into `error_code`. Standard output,
standard input and environment values are never recorded.

Trace failures are always WARN because Core cannot know whether the host will
retry, degrade or give up. A host that notifies the user about a failure whose
facts are all in a same-`op` trace references that record instead of logging
the failure again.

```json
{"ts":"2026-11-03T08:00:01.123Z","level":"WARN","event":"vcs.git.command.failed","channel":"vcs/git","op":"op-7f3a","fields":{"command":"fetch","arguments":"fetch --prune origin","repository":"<HOME>/src/app","source":"user","duration_ms":311,"exit_code":128,"stderr":"fatal: could not read from remote repository."}}
```

### Atomic local toolchain pin editing

`toolchains.editPins` accepts `{document,directory,edits:[{tool,pin}]}` and returns
`{status:"ok",edit:{document}}`. It uses the v1 local toolchain document and the
same normalized directory, tool ID, pin and size limits as `resolvePins`.
A batch contains 1–64 unique tool IDs. `pin:null` removes that directory's explicit
override (ancestor inheritance remains effective); a pin object replaces it.
Only emptied containers on the edited path are pruned. Legacy `toolchains`,
dormant pins and unrelated directories remain intact. Unknown fields, duplicate
IDs, malformed pins and over-budget documents reject the whole batch with no
partial document. Rejections use the existing `plugin.toolchain.invalidParams`
and `plugin.toolchain.limitExceeded` structured error envelope.

The command performs no I/O and grants no execution authority. The host owns
explicit Save confirmation, byte-baseline conflict detection, cancellation,
ignore-file preparation, atomic native replacement, and re-reading the source.
See `rust/fixtures/toolchain-pin-edit.json` for the cross-client vector.

### Native toolchain pin sources

`toolchains.pinStoragePlan` accepts `{}` and returns
`{status:"ok",storage:{documentRelativePath,ignoreRelativePath,maximumDocumentBytes,maximumIgnoreBytes}}`.
Paths are workspace-relative: `.lithe/toolchains/local.json` (1 MiB) and
`.lithe/.gitignore` (64 KiB). Hosts read bounded UTF-8 sources through their
native storage adapter, without creating directories during reads.

`toolchains.decodePinDocument` accepts `{document:string|null}` and returns
`{status:"ok",document:<validated v1 document>}`. Null means absent and supplies
the empty default. Existing empty, malformed, duplicate-key or invalid dormant
entries reject with `plugin.toolchain.invalidDocument`.

`toolchains.editPinSources` accepts
`{document:string|null,ignoreDocument:string|null,directory,edits:[{tool,pin}]}`
and returns `{status:"ok",edit:{document,documentChanged,ignoreDocument,ignoreChanged}}`.
A semantic no-op preserves both exact sources, including absence. A changed
pin document is serialized deterministically; the ignore matcher preserves
already effective rules for `.gitignore` itself and `toolchains/local.json`,
appending only the missing `/.gitignore` and `/toolchains/local.json` rules after
any negation, in that order. These root-anchored rules do not hide team-shared
configuration or nested ignore files. Existing text, UTF-8 BOM and newline
convention are preserved; repeated maintenance does not append duplicate rules.
Ignore parsing is bounded to 4096 lines when preparing a changed pin document;
NUL and invalid patterns reject with
`plugin.toolchain.invalidIgnore`. Input and output budgets reject with
`plugin.toolchain.limitExceeded`; invalid request shapes use
`plugin.toolchain.invalidParams`. The matcher never reads files or global rules.

These commands perform no native I/O. Hosts bind captured bytes and native root
identity, recheck both even for no-op saves, preserve metadata, and publish the
ignore prerequisite before the pin document. A document already committed
followed by cleanup/readback failure must invalidate the old draft baseline:
reload before retrying. User-selected workspace storage never changes an
installed app or plugin bundle. See `rust/fixtures/toolchain-pin-storage.json`.

### Debug launch response ordering

A debug adapter may emit `stopped` or `terminated` before replying to `launch`
or `attach`. The acknowledgement completes that operation; it changes state to
`running` only if the session is still `launching`. It never resumes a paused
target or resurrects a terminated one. See
`rust/fixtures/debug/launch-event-order.json`. Hosts serialize each Core update,
its outbound frames and its UI publication in the order returned by the engine.

### Settings action planning

`plugins.declarative.settingsActionPlan` accepts
`{manifest,owner:{pluginID,version},actionID,confirmed,workspaceAvailable,enabled}`.
All fields are required and unknown fields reject. It validates the complete
manifest and its captured installed identity, then resolves the declared action
without starting a process or reading preferences. Unknown actions reject with
`plugin.settings.actionUnavailable`; registration mismatch uses
`plugin.settings.ownerChanged`, in the ordinary declarative rejection envelope.

The success envelope is `{status:"ok",plan:{kind,pluginID,version,actionID,title,...}}`.
A disabled plugin returns `kind:"unavailable",reason:"pluginDisabled"`.
Without an open project, `kind:"unavailable",reason:"projectRequired"` contains
no function invocation. Otherwise an unconfirmed action whose declaration has
`confirm:true` returns `kind:"confirmationRequired"`, also without a function.
Once confirmed (or when the declaration needs no confirmation), `kind:"invoke"`
adds `function` and `params:{}`. Labels and function identity always come from
the validated manifest; callers cannot supply a different target or arguments.
`title` is therefore the manifest text; a host that shows a translated
settings page labels the confirmation with the state's `actions[].title`.
See `rust/fixtures/plugins/settings-actions.json`.

`confirmed` and `workspaceAvailable` are facts from the native owner, not a
capability grant. The host must capture user confirmation, check the installed
package and project identity again before invocation, and use that plugin's
provider session for the open project. Core's existing `lsp.functionRequest`
continues to enforce runtime function registration, owner and permissions.
This internal desktop C ABI command does not add a plugin host method or change
the published plugin function protocol. Progress, cancellation and completion
use the existing session event stream; settings drafts are not saved implicitly.

### Workspace-bound function provider discovery

Direct and backend-resolved plugin process plans include
`owner:{pluginID,version}` from the validated manifest. Native session handles
retain that version without inferring it from a path or mutable settings draft.

`lsp.functionProvider` accepts `{pluginID,version,function,rootUri,candidates}`.
`rootUri` is the canonical file URI produced by `lsp.documentUri` for the
requesting workspace. Each native-owned candidate is `{sessionID,version}`;
at most 64 unique IDs may be supplied. Strings and the root URI are bounded.
Malformed or duplicate facts reject with `InvalidRequest`.

The result is `{sessionID:string|null}`. Core requires the expected native
version, the actual runtime plugin owner, the same file workspace URI and a
ready session with the function currently registered. Candidate order does not
affect selection: the first matching session ID in lexical order wins. This
query performs no I/O, starts nothing and does not consume runtime events.
There is no cross-workspace fallback. An absent match is explicit null; normal
startup/admission and later function invocation checks remain required.
The pure selection vector is `rust/fixtures/plugins/settings-function-provider.json`.
This is an internal desktop command, not a new public plugin host method.

### Dynamic plugin settings surfaces

Internal desktop commands reuse the validated settings manifest. They do not
add plugin RPCs or admit capabilities. `plugins.settings.catalog` accepts up to
64 `{manifest, owner: {pluginID, version}, enabled, localizations?}` records
and an optional `language`. It validates all
identities, rejects duplicates and returns deterministic `pages` (up to 512),
with stable `key`, `kind` (`language`, `buildSystem` or `compiler`), opaque
`id`, display `title`, and plugin-ID ordered `contributors` (`pluginID`,
`version`, `title`, `sections`, `region?`, `localization?`). Sections reference
indices in the complete settingsState rows and actions. Only enabled
contributors create pages; action-only and region-only pages are valid.
Names come from enabled language/build declarations, with opaque ID fallback.
`settingsState.pages` supplies the same per-plugin placement projections.
`region` is the settings region the contributor placed on the page
(`{ id, keywords, view?, nativeView? }`, as in settingsState); hosts add its keywords to
the page's search terms. With `language`, each record's `localizations`
follows the settingsState rules: section titles are translated, translated
region keywords are appended, and `localization` is that plugin's report.
Without `language`, sections keep the manifest headings and no report is
returned.

`plugins.settings.navigation` accepts at most 576 `items` (512 contributed pages plus 64 host entries), up to three levels
deep, with stable `id`, `title`, nullable `parent`, `group`, `expanded` and optional `keywords`, plus `query` (at
most 1024 bytes). It returns `rows` containing id/title/group/expanded/level, `matched` (the row itself matches the
query) and `path` (ancestor titles, root first). Outside search, a collapsed group hides its children. Search
retains ancestors and shows every descendant of a matched item; ordering follows input. Unknown fields are an
`invalid_request`. Duplicate IDs, a parent chain that is missing, cyclic or deeper than three levels and excessive
input are rejected.

`plugins.settings.delivery` accepts `scope` (global/project), native equality
facts `samePreferences`, `sameWorkspace`, `sameVersion`, current `enabled`, and
at most four declared `effects`. It returns `delivery: {refresh, effects}`.
An optional `backendWatching: true` reports a successful `settings/watch` on
this receiving session and context generation, not just permission to watch.
With nonempty routed effects Core adds `notifyBackend: true`. For that backend
send its current effective snapshot via `lsp.hostNotify` (`lithe/host/settings/didChange`)
instead of marking a settings-only restart. Preserve `effects` for other
providers. Absent or inactive watches leave the previous response unchanged.
Global changes reach matching preference stores and versions; project changes
additionally require native workspace identity equality. Disabled plugins may
refresh displayed sources but receive no runtime effects. Effects are sorted
and deduplicated. No setting values cross windows: receivers read their own
project layers. Native owners must recheck window/project lifetime on delivery.
Invalid surface input returns `plugin.settings.invalidSurface`; owner mismatch
returns `plugin.settings.ownerChanged`. Shared vectors: `rust/fixtures/plugins/settings-surfaces.json`.


### Editor essentials (desktop internal commands)

`editor.find` executes through `lithe_core_execute_document_json(request, bytes, length)`.
The caller owns valid UTF-8 bytes for the synchronous call; Core borrows them only until
return, retains no pointer or text cache, and returns its normal owned response string
(free with `lithe_core_free_string`). A null buffer is valid only at length zero.
The ordinary JSON entry point rejects this command with `missing_document`.
Cancellation uses the operation ID registry, including cancellation checks between matches.
The host must run on a worker and guard the document snapshot and query generation before
applying ranges or a replacement. This ABI adds no public plugin host methods.

The payload is `{query, caseSensitive?:false, wholeWord?:false, wholeIdentifier?:false, regex?:false,
range?:{start,end}, replacement?:string, replaceStart?:number, caret?:0, backwards?:false}`.
All offsets are original UTF-8 byte offsets, half-open and on rune boundaries. An omitted
range searches the whole snapshot. Regex uses Unicode case folding/word boundaries and
multiline anchors; regex replacement expands `$1`/`${name}` captures; literal replacement
preserves dollar signs. `replaceStart` selects only that match; omitted means replace all.
For literal searches, `wholeIdentifier` checks an edge only when that edge of
the match is itself Unicode `ID_Continue`, a join control or `$`; it must not
touch another identifier continuation, including outside a scoped search.
Punctuation edges may touch any character. A rejected candidate resumes after
its initial identifier run (or one character after a punctuation start), so an
overlapping valid match is retained. Rejected candidates that rescan bytes are
limited to 100,000 retries and then report `truncated: true`; pure identifier
queries skip each run in linear time without spending that retry budget.
It takes precedence over `wholeWord`. Setting both
`wholeIdentifier` and `regex` to true returns `invalid_request` with
`regex_with_whole_identifier` in the details.
Results are `{matches:[{start,end}],edits:[{start,end,text}],selected:number|null,truncated}`.
Scoped requests also return `range`, adjusted for the planned replacement lengths so the
selection remains valid after applying a bulk edit.
Limits: 64 MiB source, 4096-byte query, 10,000 returned matches, 8 MiB total inserted text,
1 MiB compiled regex and 2 MiB DFA. A truncated search is useful for navigation but bulk
replacement fails atomically. Invalid requests return `invalid_request` with stable details:
`invalid_request`, `missing_document`, `invalid_range`, `invalid_pattern`,
`regex_with_whole_identifier`, `query_too_large`,
`source_too_large`, `source_too_large_or_invalid`, `replacement_too_large`, `too_many_matches`.
Source, query and replacement are never included in errors or diagnostic logs.

Large immutable documents use `lithe_core_execute_chunked_document_json(request, length,
reader, context)` with the same `editor.find` envelope and result type. The synchronous
reader copies exactly `capacity` bytes from `offset` into Core's buffer, or returns zero
on failure. Core retains neither callback nor context. Requests run on a worker; snapshot,
query generation, read-only and IME guards still apply before the host applies an edit.
The ABI supports only `editor.find`; unrelated commands return `not_supported` with
`unsupported_document_command`. A missing callback returns `missing_document`.

This path returns at most one match and permits a replacement only with `replaceStart`.
Omitting that field with `replacement` returns `bulk_replace_unavailable` before reading
source bytes, so large-file hosts disable only Replace all. The optional `after:{start,end}`
continues after an exact previously returned match (before it when `backwards`); zero-width
matches advance without repeating, navigation wraps, and a sole occurrence remains selected.
Initial navigation starts at `caret`. Backwards navigation chooses the last match whose
start precedes the caret, preserving complete regex captures. A selection is a real slice
for anchors and word boundaries, while all returned offsets remain document-relative.
`wholeIdentifier` is not supported on the chunked entry point and unknown fields remain strict.

Limits: 2 GiB source, 64 KiB source blocks plus up to four boundary bytes, one returned match,
4096-byte query, 8 MiB replacement/capture reads, 1 MiB NFA and 2 MiB hybrid DFA cache.
Matching reuses `regex-cursor` over the borrowed source; it never flattens or caches the
document. Forward search starts near the caret; backwards search scans earlier matches on
the worker. Cancellation is checked on block reads and matches. Read failure returns
`source_unavailable` without partial results; invalid UTF-8 returns `source_too_large_or_invalid`.
The local cursor error boundary aborts a read immediately rather than pretending it is EOF.
Shared vectors: `rust/fixtures/editor/find-chunks-v1.json`. This is an internal desktop C ABI
addition, with no public plugin method, protocol or SDK version change.

`editor.renderDocComment` executes through `lithe_core_execute_document_json(request, bytes, length)` (or inline `payload.source` for fixtures). Payload fields: `shellKind` (`block-star`, `line-slash`, `raw`), `dialect` (`javadoc-html`, `markdown-html`, `html`, `markdown`), and optional `language`. Core strips the comment shell according to dialect, preserves protected inline tags (`{@code}`, `{@literal}`, `{@link}`, `{@linkplain}`) across HTML5 fragment parsing via a bounded `html5ever` `TreeSink`, and returns `{ fallbackToSource, fallbackReason?, blocks, anchors }`. Exceeding input (64 KiB), DOM node (2048), depth (16), text (128 KiB), or IR budgets, or failing slot fidelity checks, returns `fallbackToSource: true` with a stable `fallbackReason` so the host keeps showing raw source.

`editor.renderHoverDoc` parses a hover payload (`isMarkdown`, optional `language`, and borrowed bytes or `contents`) into the same structured native IR. Plaintext (`isMarkdown: false`) is returned verbatim as a single code block without HTML or Markdown interpretation. Markdown (`isMarkdown: true`) recursively expands Comrak container and inline nodes while escaping text nodes, protects code spans and code blocks in opaque slots, merges embedded raw HTML via the bounded `html5ever` `TreeSink`, and falls back directly from the unmodified Comrak AST if a budget or fidelity check fails. Shared vectors: `rust/fixtures/editor/doc-render-v1.json`.

`editor.preferences.resolve` accepts optional `lineNumbers`, `whitespace`, `inlayHints`,
`renderDocComments`, `renderDocCommentsInReadOnly`,
`indentGuides`, `rainbowIndentGuides`,
`cursorStyle` (`line`, `block`, `underline`), `cursorBlink`, `autoSaveDelayMilliseconds`,
`rainbowBrackets`, `rainbowVariables`, `rainbowLightColors`,
`rainbowDarkColors`, `foldImportsByDefault`, `foldMethodsByDefault`,
`foldNestedTypesByDefault` and `foldTypesInFunctionsByDefault`.
It returns actual values and minimum/maximum delay. Defaults by field:
`lineNumbers: true`, `whitespace: false`, `indentGuides: true`,
`rainbowIndentGuides: false`, `inlayHints: true`, `cursorStyle: "line"`,
`cursorBlink: true`, `autoSaveDelayMilliseconds: 1500`, `rainbowBrackets: false`,
`rainbowVariables: false`, `foldImportsByDefault: true`,
`foldMethodsByDefault: false`, `foldNestedTypesByDefault: false` and
`foldTypesInFunctionsByDefault: false`. The four folding fields are the
categories `editor.folding.defaultCollapsed` collapses when a document opens. Unknown styles resolve to line and delay clamps
to 250–60,000 ms. Unknown stored fields are ignored so a newer client's
preferences do not discard known choices when read by an older client.
The result returns both choices independently and adds `rainbowIndentGuidesEffective`,
which is true when both choices are enabled.
Rainbow brackets and variable coloring are independent options that default to
disabled and share the light and dark palettes. Each palette accepts one to eight
`#RRGGBB` strings with optional surrounding whitespace and case-insensitive ASCII
hex. Core returns uppercase values. An absent, empty or malformed palette uses
the default palette for that theme, independently of the other theme.
An explicitly malformed palette records the WARN catalog fact
`editor.preferences.palette_fallback_selected`, with only `palette: light|dark`
and `reason: invalid_palette`; absence uses the normal default without a warning.

`editor.folding.defaultCollapsed` picks the folding ranges a newly opened document
collapses by default. The payload is `{ranges, symbols?, preferences, visibleLines?}`:
`ranges` are the language server's or plugin's folding ranges
(`{startLine, startUtf16Column?, endLine, kind?}` as Core's LSP client returns them, with
zero-based lines and an optional zero-based UTF-16 start column; other fields such as
`collapsedText` and `endUtf16Column` are ignored), `symbols` is its document symbol tree
(`{kind, range:{start,end}, children?}` with zero-based `{line, utf16Column}` positions
and an exclusive end; other fields are ignored) or `null`, `preferences` holds the four
effective `fold*ByDefault` booleans from `editor.preferences.resolve` (all required, no
other fields), and `visibleLines` lists zero-based lines that must stay visible, such as
caret and selection-anchor lines. Unknown top-level fields are rejected. It returns
`{folds:[{startLine, endLine}]}`: ranges copied from the request, ordered by `startLine`,
at most one per start line (the longest when two picks share one). Only standard LSP data
is used: the folding range `kind` and start position and the `SymbolKind` tree; no source
text is read and no language is special-cased.

- Imports: ranges whose `kind` is `imports`.
- Methods: Method (6), Constructor (9) and Function (12) symbols.
- Nested types: Class (5), Interface (11), Enum (10) and Struct (23) symbols whose nearest
  type or function ancestor is a type. Other symbols, such as namespaces and fields, are
  transparent. A top-level type is never collapsed.
- Types in functions: the same type kinds whose nearest type or function ancestor is a
  method or function, which covers anonymous and local classes.

A symbol owns the outermost range, ignoring `comment` and `imports` ranges, that starts at
or after the symbol's start and before its last line, and ends on its last line or the
line before it (servers differ on whether the closing line folds). An earlier start wins;
on a tie the range ending on the last line wins. A range that lies wholly inside one of
the symbol's children belongs to that child, so a class whose server reported no range for
it does not take the range of its last method. Starts compare as positions: a start column
decides whether a range starts before or after a symbol that begins on the same line, so a
method range that opens before an anonymous class on the method's first line stays the
method's and is not taken by the class. A range without a start column starts at the end
of its first line, as LSP defines an absent `startCharacter`, so it falls inside a child
that begins on that line; plugin folding ranges carry no columns. An exclusive end at
column zero puts the symbol's last line on the previous line. A symbol with no such range,
or with a reversed range, is skipped without an error; its children are still classified.
A range spanning one line is never picked. A collapsed range hides the lines after its
first line through its last, so a range that would hide a visible line is skipped, while a
visible first line does not prevent the fold. The host applies the result once, when a
document first receives server or plugin folding ranges, and passes the ranges and symbols
as reported, without filtering them. Requests are limited to 50,000 ranges, 50,000 symbols
counted through every nesting level (only when a symbol category is enabled) and 10,000
visible lines; larger or malformed requests return `invalid_request`. Shared vectors:
`rust/fixtures/editor/default-folding-v1.json` (JSON dispatcher tests). This is an
internal desktop command, with no public plugin method, protocol or SDK version change.

`editor.tabLimit.resolve` resolves the editor's file tab limit as the host stores it. The
payload is `{limit?, policy?}`: `limit` is an integer or `null`, `policy` a string or
`null`; unknown fields and non-integer limits are rejected with `invalid_request`. It
returns `{limit, policy, defaultLimit, defaultPolicy}`. A missing or `null` limit is the
default of 30, a negative one is 0, and 0 means no limit; any other value is kept exactly.
`policy` is `recent` (close the least recently used tab, the default) or `oldest` (close
the tab opened first); `oldest` is the only alternative, and every other stored value,
including the empty string and names from newer clients, resolves to `recent`.
`defaultLimit` (30) and `defaultPolicy` (`recent`) are the values a host restores and may
store as "no explicit setting". Shared vectors:
`rust/fixtures/editor/tab-limit-resolve-v1.json`.

`editor.tabLimit.plan` picks the documents a host closes so the open file tabs fit the
limit, after opening a document or giving one a tab, or after the setting changes. The
payload is `{limit?, policy?, keep?, documents}`: `limit` and `policy` are the stored
values, resolved as `editor.tabLimit.resolve` does; `keep` is the ID of the document just
opened or given a tab, which never closes (an ID with no document is ignored); `documents`
lists every open document of the project as `{id, lastUsed, tabbed, pinned?, dirty?,
saving?, composing?}`. `id` is the host's non-negative document ID, unique in the request,
with lower IDs opened earlier; `lastUsed` is the host's usage clock at the document's last
use, higher meaning more recent; `tabbed` says the document has an editor tab; the four
optional flags default to `false` and say the tab is pinned, has unsaved changes, is being
saved or has an input method composition under way. Unknown fields are rejected. It returns
`{limit, policy, close}`, with `close` the document IDs to close in order.

Only tabbed documents count toward the limit: the buffer behind a Diff tab or a preview
takes no place and never closes. When more tabbed documents are open than the limit, the
excess closes from the tabbed documents that are not `keep`, pinned, dirty, saving or
composing: with `recent` the lowest `lastUsed` first, equal clocks the lowest `id` first;
with `oldest` the lowest `id` first, whatever the clock. When too few may close, all of
them close and the rest stay over the limit. A limit of 0 closes nothing. Requests are
limited to 10,000 documents; larger requests, duplicate IDs and malformed documents return
`invalid_request`. Shared vectors: `rust/fixtures/editor/tab-limit-plan-v1.json`. Both are
internal desktop commands, with no public plugin method, protocol or SDK version change.

`editor.fileTypeMappings.normalize` accepts optional `global` and `project` arrays of
`{pattern, languageID}` entries plus optional `knownLanguageIDs`. It normalizes path
separators to `/`, trims patterns, lowercases language identifiers, enforces bounded
pattern/ID lengths and at most four wildcards per pattern, caps each scope at 256 entries,
deduplicates case-folded patterns within a scope (last valid entry wins), and returns
`{builtins, global, project, issues}`. Rejected entries appear in `issues` with
`scope`, `index`, `code` (`invalid_pattern`, `invalid_language`, `unknown_language`,
`too_many_entries`), `pattern`, and `languageID`.

`editor.fileTypeMappings.resolve` accepts `{path, global?, project?, includeBuiltins?}`
(`includeBuiltins` defaults to `true`). Matching is case-insensitive with scope precedence
`project > global > builtin`. Within a scope, exact relative path beats exact basename,
which beats glob relative path, which beats glob basename (ranked by literal byte length).
It returns `{languageID, source, pattern}` (`null` fields when unmatched). Shared vectors:
`rust/fixtures/editor/file-type-mappings-v1.json`.

`editor.rainbowBrackets` accepts `{brackets:[{offset,bracket}]}` and returns
`{colors:[{offset,depth,matchOffset?}]}` in input order, omitting unmatched closers.
Offsets are zero-based UTF-8 byte
positions and must increase strictly. The offset and the exclusive end of its
one-byte range must fit an unsigned 32-bit integer. Allowed tokens are `()[]{}`,
with at most 10,000 tokens per request. The host supplies tokens from its
language tokenizer and omits tokens in comments or literals. Each opener is
colored by its zero-based nesting depth, and a matching closer uses the same
depth. Both ends of a matched pair include the other end's byte offset as
`matchOffset`. An unmatched opener keeps its color and has no `matchOffset`.
A closer pairs with the innermost opener of its kind. Intervening unclosed
openers are removed from the active stack but retain their original depth and
have no match; subsequent pairs resume at the recovered nesting depth. A closer
with no opener of its kind is omitted. Kind counts avoid searching unmatched
stacks and each opener is removed at most once, so recovery is O(n).
Core returns `invalid_request` for invalid token data or offsets and for
requests that exceed the token limit. Executable vectors:
`rust/fixtures/editor/rainbow-brackets-v1.json` (JSON dispatcher tests).

`editor.rainbowVariables` accepts `{variables:[{start,end,name}]}` and returns
`{colors:[{start,end,color}]}` in input order. The host supplies variable tokens
classified by its language or semantic tokenizer. The `start` and `end` values
are unsigned 32-bit UTF-8 byte offsets forming a nonempty half-open range. The
ranges must be in document order and must not overlap. A request is limited to
10,000 ranges. Each name must contain 1–256 UTF-8 bytes and match the length of
its range. Core computes `color` as unsigned 32-bit FNV-1a over the exact name
bytes, preserving case, followed by Murmur3 fmix32: XOR-shift 16, multiply by
`0x85EBCA6B`, XOR-shift 13, multiply by `0xC2B2AE35`, then XOR-shift 16 (all
multiplication wraps to 32 bits). A host takes the result modulo the active palette
length. Core returns `invalid_request` for malformed requests and bounds
violations. Executable vectors: `rust/fixtures/editor/rainbow-variables-v1.json`
(JSON dispatcher tests).

`editor.recent.reduce` accepts `entries`, optional `event:{kind,path,name,line,column}`,
`query` and `onlyEdited`. It returns bounded `entries` and filtered `results`. Paths are
opaque host-owned workspace-relative identities, position is zero-based UTF-16. Kinds are
opened/edited/removed. Logical sequence numbers produce deterministic MRU order independent
of clocks; edit recency survives subsequent opens. Up to 80 entries, 4096-byte query,
32,768-byte path, 1024-byte name. Native storage and rendering belong to the host.

`editor.recovery.decide` accepts `{baseHash,diskHash?,scratch?,bytes?,saved?,discarded?}`.
It returns action `remove`, `tooLarge`, `restoreScratch`, `restore`, or `restoreConflict`,
plus `maxDocumentBytes` (64 MiB), `maxStorageBytes` (256 MiB), `maxDocuments` (64).
Hash equality is a native fact (including actual encoding bytes where applicable).
Missing or changed disk data retains a conflict; it never authorizes an overwrite.
The native adapter owns private atomic checkpoint files in application data, quota
accounting, write serialization, and explicit save/discard cleanup. Recovery is independent
of auto-save. A save/remove queued after a checkpoint must win over that checkpoint.

`keymap.schemes.reduce` accepts `{state:{active,schemes:[{id,name,bindings}]},current?,
operation?,id?,name?,bindings?,platform?}` and returns `{state,bindings}` for the active scheme.
Supplying `platform` (macos, windows or linux) adds protected `builtin:idea` and
`builtin:vscode` entries alongside default and returns `fixed` (rename/delete protection)
and `defaults` (preset differences from the native catalog). Stored and update bindings
are user overrides only. Result bindings overlay those overrides on the preset, with
empty arrays unbinding actions. A copy snapshots the merged bindings. Existing custom
names and IDs survive migration. Omit platform for legacy single-default state only.
Empty state migrates current overrides into default. Operations: empty (resolve), update,
select, saveAs (clone active), rename and delete. Default cannot be renamed/deleted;
deleting the active custom scheme selects default. Up to 15 custom schemes; names trim to 1–64
characters without controls and are case-insensitively unique; IDs are ASCII alphanumeric,
hyphen or underscore, up to 64 bytes. Bindings use existing explicit-modifier key syntax.
Failures use `invalid_request` plus stable details such as `invalid_name`, `duplicate_name`,
`too_many_schemes`, `missing_scheme`, `default_is_fixed` and `invalid_binding`.
No third-party keymap import or plugin protocol change is introduced. The reducer
lives in the pure crate `rust/crates/core-rules`.

Executable vectors: `rust/fixtures/editor/ide-essentials-v1.json` (C ABI tests).

`keymap.workbenchActions` takes a `platform` of `macos`, `windows` or `linux` and an
optional `debug` object with `active`, `state` and `threadResumed`. It returns
`defaults` (portable chords by action ID), `ideaActions` (IDEA ID to workbench ID)
and `enabledDebugActions`. An active session can stop, a running one can pause, and
a paused one can continue or step. A resumed selected thread cannot step. Hosts keep
the static catalog and only refresh availability when the observed debug state changes.

Executable vectors: `rust/fixtures/keymap/workbench-actions-v1.json`.

## Workbench preferences

`workbench.preferences.resolve` is a pure projection of a stored settings object.
All fields are optional; missing or null fields select the defaults. Each output field
has the same name and contains `{ value, default }`, plus inclusive `min` and `max`
for limits. A signed 64-bit integer of zero selects the default; other integers
clamp to the range. Unknown strings select the default. Other types and extra keys
give `invalid_request`.

| Field | Default | Range or other choices |
| --- | --- | --- |
| `gitLogLimit` | 5000 | 100–100000 |
| `gitLogMergedLimit` | 20000 | 100–100000 |
| `terminalScrollback` | 2000 | 100–50000 |
| `terminalCursorShape` | `""` (block) | `bar`, `underline` |
| `terminalCursorThickness` | `""` (normal) | `thin`, `thick` |
| `agentAlertsMode` | `indicators` | `panel`, `toast` |
| `agentIdleMinutes` | `15` | `off`, `5`, `30`, `60`; how long an agent session stays unused before the host asks `agents.close` with `idleMilliseconds` |

Both Git limits share the ceiling of `git.historyPage`; its omitted `maxCommits`
also shares the single-repository default. Hosts may cache the projection until
a stored value changes. Opening a settings page does not rewrite stored values.

Executable vectors: `rust/fixtures/workbench/preferences-v1.json`.

## Notification read state

`workbench.notifications.reduceReadState` is a pure synchronous reducer owned by
`lithe-core-rules`. A native window holds the returned state and submits it with
its next event. Core retains no global state and performs no I/O. Notification
text, timestamps, toast handles and display rows remain in the host; only read
metadata crosses this boundary, and only when a notification or visibility event
changes it. Painting reads the last returned `unreadCount` without invoking Core.

Payload: `{ state?: { unreadIds?: [id, ...] }, action }`. Omitted state/identities
mean an empty set. Identities are positive `u64` host-generated stable history
record IDs; a replacing toast must keep the record's original identity.

- `{ kind: "arrived", id, forgottenId?: id | null, historyVisible: boolean }`
  records a new arrival or repeat. When either history entry point is visible,
  it marks the whole history read. Otherwise it removes the evicted identity
  (if supplied), moves the arriving identity to the front of the unread set and
  counts it once. The evicted record may already be read or absent from the set.
- `{ kind: "markAllRead" }` marks every record read, including when the user
  explicitly clears the history. Repeated calls are idempotent.

The response is `{ state: { unreadIds: [...] }, unreadCount }`. The count is the
number of distinct unread records; it does not rely on unread records forming a
prefix in the host's display order. Closing a history entry point changes no
read state. A new arrival after reading may make the same identity unread again.
The state belongs to one window and is discarded when that window closes.

The wire safety bound is 1024 unread identities; a host may keep a smaller
history and supplies its evicted identity with the next arrival. Zero IDs,
duplicate input IDs, over-limit state or results, unknown fields/actions and
malformed payloads return `invalid_request`, without a replacement state. Hosts
preserve the last valid read projection and record the failure; they do not
reimplement the rules as a fallback. No notification content is included in the
state or diagnostic payload.

[Shared read-state fixture](../fixtures/workbench/notification-read-state-v1.json)
executes through the rule dispatcher, the Core JSON envelope and the desktop
bridge. It covers repeats, either history entry point, clearing, visible
arrivals, non-prefix display order, read/unread eviction and invalid inputs.

## Workspace session

`workbench.workspaceSession.normalize` and `workbench.workspaceSession.planRestore`
are pure synchronous rules owned by `lithe-core-rules`. Native hosts own reading
and persisting the saved session file with OS locking, probing whether saved
project directories still exist off the UI thread, and opening or closing
project tabs. Core owns platform-aware path deduplication, the 32-project
retention bound, active-tab fallback, and launch override suppression.

- `workbench.workspaceSession.normalize` accepts `{ projects?: [path, ...], active?: path | null, platform?: "unix" | "windows" }`,
  drops empty paths, deduplicates using platform path-comparison rules, caps at
  32 entries, resolves `active` (falling back to the first surviving project),
  and returns `{ projects: [...], active?: path }`.
- `workbench.workspaceSession.planRestore` accepts
  `{ saved?: { projects, active }, existingProjects?: [path, ...], openPath?: path | null, openFile?: path | null, newWindow?: boolean, platform?: "unix" | "windows" }`.
  When `newWindow` is `true` or either `openPath` or `openFile` is non-empty,
  it returns `{ restore: false, projects: [] }`. Otherwise it filters normalized
  saved projects against `existingProjects`, resolves `active`, and returns
  `{ restore, projects, active? }`.

The wire safety bound is 256 input paths per list and 4096 UTF-8 bytes per path;
inputs exceeding bounds, containing NUL bytes, or containing unknown fields
return `invalid_request`.

[Shared workspace-session fixture](../fixtures/workbench/workspace-session-v1.json)
executes through the rule dispatcher, the Core JSON envelope, and the desktop
bridge across Unix and Windows path rules.

### Build runtime resolution

`build.invocation` includes declared `runtimeDependencies` before its primary
executable candidates. Each requirement supplies its candidate plans, minimum
version and `pathVariable` (`LITHE_<NORMALIZED_ID>_PATH`). The native adapter
resolves and validates these runtimes first, applies Core-selected environment
and executable exports, then resolves/probes the main build tool in that same
environment. User-configured invocation environment retains its existing
precedence. Host-managed runtime candidates are explicit `runtime` plans; hosts
must not infer executable names from opaque runtime IDs.


### Global SDK registrations without an open project

`toolchains.catalogState` accepts `{document:string|null,platform,filesystemCaseSensitive?,workspaceRoot?}`
and returns `{status:"ok",state:{document,storage:{relativePath:"toolchains/global.json",maximumBytes:262144},projectCodeAllowed?,workspaceTrust?}}`.
When a nonempty `workspaceRoot` is supplied, `workspaceTrust` is `{state, location, offeredLocation}`
and `projectCodeAllowed` is `state == "trusted"`; both are omitted otherwise. The machine-local
document keeps three lists of normalized absolute paths, at most 256 each: `trustedWorkspaces`,
`distrustedWorkspaces` (workspaces kept in safe mode) and `trustedLocations` (folders whose every
workspace at any depth is trusted). As in IntelliJ IDEA, an explicit decision on the workspace
applies first, then a trusted location containing it: `state` is `trusted`, `distrusted`, or
`unknown` when the user has not been asked. `location` is the trusted location that trusts the
workspace, else `null`. `offeredLocation` is the parent folder a trust prompt may offer to trust
with the workspace, or `null` when that parent is a filesystem root (`/`, a drive, a UNC share).
A filesystem root is never a trusted location: a document listing one (no edit writes it) is
rejected at `trustedLocations`, so its workspaces stay in safe mode rather than every project
on the volume being trusted.
The two newer lists are written only once used, so a document without them stays readable by
hosts that predate them.
Native clients resolve the relative path below their platform user-preference directory,
never below a workspace, SDK, installed package or application bundle. Reading an absent
source returns `{version:1,tools:{}}` and must not create a directory or file.

`toolchains.editCatalog` accepts `{document:string|null,platform,filesystemCaseSensitive?,edits?,workspaceTrust?,trustedLocations?}`,
where at least one of a nonempty `edits` array of `{tool,homes:[absoluteHome],defaultHome:string|null}`,
`workspaceTrust:{workspace,trusted,location?}` or `trustedLocations:{add?:[absolutePath],remove?:[absolutePath]}`
is required. Each tool edit replaces only that tool's
registrations and default; other tools, dormant plugins and the trust lists remain intact.
`workspaceTrust` records one decision on one normalized workspace root, preserving `tools` and
other decisions: `trusted: true` moves it to `trustedWorkspaces`, `trusted: false` to
`distrustedWorkspaces` (safe mode), and `location: true` also adds its `offeredLocation` to
`trustedLocations`; `location` with `trusted: false`, or without an offered location, rejects at
`workspaceTrust.location`.
`trustedLocations` changes the trusted folders on their own, for a settings page without an
open workspace, and applies after `workspaceTrust` when both are present. Paths are normalized
and matched by platform case identity: `remove` drops each named folder, a folder that is not
trusted changes nothing, and `add` keeps the recorded spelling of a folder already trusted.
`add` and `remove` cannot both be empty or name one folder. Adding a filesystem root (`/`, a
drive, a UNC share) rejects with `plugin.toolchain.rootLocation` at `trustedLocations.add`.
Workspace decisions are untouched: a workspace kept in safe mode stays there inside a newly
trusted location.
An edit that would leave `trustedWorkspaces`, `distrustedWorkspaces` or `trustedLocations`
longer than 256 entries rejects with `plugin.toolchain.trustListFull` at that list's name. At most
64 tools and 32 distinct homes per tool are accepted. Native platform path normalization
and case identity apply before deduplication. A selected default is registered if needed;
null clears only the default. Empty registrations plus null remove the tool entry.
The result is `{status:"ok",edit:{changed,document:string|null,catalog}}`; unchanged edits
return a null replacement and must not create a source. Invalid shapes, duplicate JSON keys,
unknown fields, relative homes or paths, aliases and oversized documents reject with
`plugin.toolchain.invalidDocument`. The schema is
[`toolchain-global-v1.schema.json`](toolchain-global-v1.schema.json); cross-client vectors
are in `rust/fixtures/toolchain-global-catalog.json`.

Native clients retain the exact bytes and filesystem identity privately, verify them before
atomic publication, and reread after Save. Core owns the merge and bounds; the native client
owns read/write permissions, conflict detection and installation probing. Registrations
contain no cached version authority and never modify SDK directories. This user-settings
resource does not affect code signatures or update deltas.

`toolchains.resolveRemote` requires a connected `remoteWorkspace` envelope and
accepts `{registry, tool, directory, minimumVersion?, projectCodeAllowed}`. The directory is `.` or
a path relative to the host workspace root. It resolves installations visible
in the host login environment and returns the `toolchains.resolve` outcome
shape, with executable and PATH additions expressed as host paths. The caller
must set `projectCodeAllowed` for a trusted workspace because version probes
execute programs.

`toolchains.candidates` and `toolchains.resolve` accept optional `global:true` with
`workspaceRoot:""`, allowing discovery and inspection before a project is open. Global mode
requires an empty local pin document, never selects project wrappers, project environments,
project settings or project provider statements, and does not require a fictitious workspace
filesystem fact. Global resolution can consume `queries` with `directory:"."`, outer
`context:null`, and explicit `workspace:null, context:null` in each query's params.
Additional `workspaceRoots` remain exclusion roots. Normal requests still require
queries bound to the real project root and directory. Native callers supply registered homes as ordinary
`systemInstallations` and the current catalog default as `globalDefault:{home}`; the
existing precedence remains fixed consumer choice, project override, global default, then
automatic discovery. Clearing the global default exposes live automatic selection without
removing manual registrations. Each new consumer resolves fresh facts and probes; already
running processes retain their launch-time environment.

When no candidate resolves, `toolchains.resolve` reports the first failure in resolution
order. A nearer directory masks the project root even when the workspace is a filesystem
root. Optional project discovery omits paths outside the supported native bounds, so a
usable pin still resolves. Both project and external installations can omit `pathPrepend`
directories explicitly observed as missing.

## Appearance and theme commands

See the [theme contract](themes.md) for `theme.planRead`, `theme.resolve`,
`theme.planEdit`, `theme.schema` and the optional data-only `contributes`
projection in each enabled plugin's `plugins.installed.contributions` entry.

## CLI launch and standalone documents

The explicit `[--cli] theme <operation>` form accepts up to 12 operands
starting at the operation. It returns `action: "theme"`, a typed `theme`
operation and false launch flags. The limits below apply to other launches.

`application.cli.planLaunch` accepts `{args: string[]}` (at most four arguments,
32768 bytes each). It returns `{action: "welcome"|"open"|"link"|"help"|"version", path,
detach, newWindow, handOff, link?}`. A single path is accepted; `--` protects dash-prefixed paths. `-h` /
`--help` and `-v` / `--version` are supported. The managed launcher prepends
`--cli`, requesting a detached GUI child. Launch markers are recognized only
before the path and only in the order `--cli`, `--new-window`, `--`.
`--new-window` marks a process the host started to show another window; such a
process keeps its own window. `handOff` is true for `welcome` and `open` launches
that carry neither marker: the host hands them to the copy already running on
the same user data, which shows its window and opens the path there, and starts
its own workbench only when no copy answers. The detaching launcher, help and
version never hand off. Invalid or ambiguous arguments fail
with `invalid_request`, before a window or plugin service is created.

Without `--`, an argument whose scheme (compared without ASCII case) is `lithe:`
or `file:` is a URL, because Windows and Linux start the program with an opened
link as its argument and a Linux desktop entry that also handles links passes
documents as `file://` URLs. `file://<authority><path>` decodes, as document URIs
do, to the native path an `open` plan carries; a `file:` URL without `//`, an
empty one, or one that decodes to NUL fails. The only `lithe:` form is
`lithe://plugins/<plugin ID>` with an optional trailing `/`; the host is compared
without ASCII case and the plugin ID must use the manifest alphabet. It plans
`action: "link"` with an empty path and `link: {kind: "plugin", pluginID, href}`,
where `href` is the canonical `lithe://plugins/<plugin ID>` the host passes to a
detached GUI child or the running copy. The host shows that plugin's marketplace
listing; installing it remains an explicit, confirmed action there. Other hosts,
queries, fragments and extra path segments fail. A link hands off like `welcome`
and `open`. After `--`, both schemes are literal paths.

`application.cli.openTarget` accepts the native observation `{kind: "file"|
"directory"}` and returns `{mode: "file"|"project", plugins: boolean, commands: string[]}`.
The file policy lists permitted command IDs; a project returns an empty list (unrestricted). A regular
file opens an isolated document session: no plugin registry, backend, language
server, project scan or Git observation. No terminal is created at startup;
the user may explicitly open the host's integrated terminal in the selected
file's directory. Bundled syntax highlighting, editing, guarded saving and
document observation remain available. Directories
retain the project workflow and workspace trust. Other native file types fail.

`application.cli.editRegistration` accepts `{shell: "zsh"|"bash"|"sh"|"fish"|
"windows", source, launcherSource?: string, directory, executable, action: "inspect"|"install"|"remove"}`.
It returns `{installed, source, launcher, owned}`; installed describes the input source.
Owned recognizes a complete managed launcher, permitting repair after an application move.
Sources are bounded to 1 MiB. Unix shell configuration uses one marked owned
block; unrelated bytes and line endings are preserved. Invalid markers fail
closed. Windows edits only matching user PATH entries, comparing case-insensitively
and ignoring trailing separators. The native host owns default-shell discovery,
source selection, optimistic conflict checks, atomic publication, executable
permissions and environment-change notification. Inspect is read-only; only an
explicit install/remove click publishes. Launcher resources live in user data,
never the read-only installation. Removing registration deletes the owned launcher after removing its PATH entry. See
[fixtures](../fixtures/application/cli-v1.json).

## Built-in text file associations

`application.fileAssociations.catalog` accepts `{languages: [{id, highlighted,
extensions: string[]}]}` observed from the host's built-in syntax catalog. It
returns `{formats: [{extension, language}]}` sorted by extension with first-source
identity winning duplicates. Plugin contributions and filename/prefix-only rules
are not inputs. Languages without a bundled grammar are omitted except
`plaintext`. Only lowercase simple suffixes (a leading dot followed by ASCII
letters or digits, then letters, digits, hyphens, underscores or plus signs)
are registrable; compiled `.rlib` and
compressed `.svgz` are omitted. Compound suffixes are covered by their final simple
suffix when that suffix is declared, rather than claiming OS support for regexes.
At most 128 languages and 512 input suffixes are accepted; suffixes are at most
17 bytes including the leading dot (16 suffix characters), matching the native
package manifest. Language identities are at most 64 ASCII identifier bytes.

`application.fileAssociations.plan` accepts `{formats, selected: string[],
baseline, current}`. Both observation arrays contain `{extension, defaultId,
registration}`, where registration is an opaque revision of the host-owned native
source. The adapter captures the baseline on read and rereads before an explicit
Apply. Selected extensions must be unique, nonempty, and present in the catalog.
Each selected extension requires one baseline and one current observation.
Changes to default identities or registration revisions produce
`{conflict: true, extensions: []}`. Otherwise the result is
`{conflict: false, extensions: string[]}` in deterministic order. Invalid payloads
fail with `invalid_request`; arrays are bounded to 512 entries, default identities
to 32768 bytes and revision tokens to 128 bytes. Display names are not identity.

Native hosts own actual Launch Services or per-user Windows registry I/O,
readback, cancellation and partial-failure reporting. Opening settings is
read-only; selecting checkboxes is draft UI state. Applying requests changes only
for selected formats. Windows registers Open With candidates and a context verb
under each owned ProgID, then opens system Default Apps for user confirmation; it
never writes protected UserChoice. The standalone verb appears only for files
associated with that ProgID. macOS registers the signed bundle as an alternate
editor and may explicitly set selected default handlers. macOS associates content
types, so extensions sharing a type may change together. The installed package
stays read-only. No regex or all-files catch-all
registration is permitted. See [fixtures](../fixtures/application/file-associations-v1.json).

## Plugin workflow projections (`plugins.workflow`)

`operation:"prepare"` takes `{method,params,manifest?}` and returns strictly checked params
and `{textBytes,httpHeaderBytes,outputLines,outputBytes,resources}` limits. Network and
preview defaults, resource preview types and status command declarations are resolved
here. Pass the validated calling session's `manifest` for `commandID` and for
`window/showView`, `editor/openView` and `window/setViewBadge`; never trust a
plugin-supplied manifest. `prepare` checks the [workspace actions](../../shared/plugins/contract/v1/README.md#workspace-actions-and-live-plugin-settings)
but does not establish trust or open anything. The host must revalidate the
context generation and obtain any user confirmation before acting.
`quickPick` takes `{items,query}` and returns source `indices`;
`input` takes `{pick,value}` and returns `{valid}`. `status` takes bounded
`items:[{id,priority}]` and returns ordered `ids`. `treePage` takes `{cursor,
lastCursor,count,lastCount,rows,lastVisible}` and returns `{load}` only near the
end when both cursor and retained count advance. `output` takes `{open,text}`
and returns `{lines,open,maxLines,maxBytes}` as one bounded increment, never the
retained history. Unknown operations/fields and malformed projection input fail
with `invalid_request`. This hot path is excluded from request tracing; its text
may contain secrets. Public backend methods and lifecycle are specified in the
[plugin contract](../../shared/plugins/contract/v1/README.md#workflow-host-methods).

## Agent composer rules

These application commands belong to API-45; they add no plugin method or
version. They share the [plugin composer contract](../../shared/plugins/contract/v1/README.md#composer-items-and-prompt-references)
and [schema definitions](../../shared/plugins/contract/v1/agent-composer.schema.json).
All objects are strictly decoded, all string bounds are UTF-8 bytes, and no
draft, prompt, item ID/name or reference ID/name enters diagnostics.

| Command | Payload | Result |
| --- | --- | --- |
| `agents.composerAnalyze` | `{text, cursor}` | `{active, triggerKind, replaceStart, replaceEnd, query}` |
| `agents.composerSuggest` | `{text, cursor, session?, agent?, limit?}` | `{analysis, source, items}` |
| `agents.composerReconcile` | `{text, references: [{kind, id, name}]}` | `{references}` |

Text is at most 1 MiB. Cursor and all returned positions/spans use UTF-8
byte offsets, end exclusive. Cursor is in `0..=text.len()` on a character
boundary. The token ending at the cursor must begin at start-of-text or
after Unicode whitespace. Its first character selects `/` → `command`,
`$` or `¥` → `resource`, `@` → `file`; its query cannot include whitespace.
`replaceStart` includes the marker; `replaceEnd` includes the token suffix
after the cursor. An inactive result has null `triggerKind`, an empty query,
and both positions at cursor. URLs and email addresses with embedded markers
are inactive. File suggestions are left to the existing native file picker;
Core returns its analysis with `source: "none"` and no candidate items.

Suggestion `source` is `session` after the session's first `composerItems`
report, including an empty list. Until then, an agent catalog key selects
fallback through the existing agent library reader, configuration permission
and bounded files: enabled command documents, skills and MCP servers already
in the agent. A session supplies its agent key; an explicit different `agent`
is rejected. Unconfigured/ungranted library yields an empty list; no session
or agent yields `source: "none"`. No command body, secret server setting or
concrete CLI knowledge crosses this API. Fallback items use their name as
opaque ID and `source: "library"`; reported IDs replace them when available.

Only commands match `/`; skills and MCP match `$`/`¥`. Results use Unicode
lowercase for prefix, substring, then ordered subsequence matching. Ranking
ties sort by lowercase name, original name, kind, then ID. Every item adds
`matchSpans: [[start, end], ...]` into the original name's UTF-8 bytes,
merging adjacent spans, and `insertText`. Commands insert `/<name> `;
resources always insert `$<name> `, including from `¥`. `limit` is 1–50,
default 50. Replace the returned analysis range with that insertion and track
its `{kind, id, name}` without implementing another parser in the desktop.

`agents.prompt` accepts optional `references` with at most 64 entries. `kind`
is `command`, `skill` or `mcp`, ID is 1–256 bytes, name 1–128 bytes without
leading `/`/`$`, whitespace or controls. Both prompt and reconcile apply the
same rule: retain a reference only while its complete whitespace-delimited
`/<name>` or `$<name>` token exists in the final text, compare case-sensitively,
then deduplicate `(kind, id)` in original selection order. Punctuation belongs
to the token. References survive every queue/steer/recovery path and count in
input byte budgets. Empty references are omitted from backend `didPrompt` and
existing payloads remain unchanged. The prompt still requires a user action.

Malformed/unknown fields use `agents.invalidPayload`. Excess references use
`agents.tooManyReferences`, invalid IDs/names `agents.invalidReferences`;
text, cursor and limit errors use `agents.invalidComposerText`,
`agents.invalidComposerCursor`, `agents.invalidComposerLimit`. All are
`invalid_request` with the stable string in `details`; no side effects occur.
Session/agent lookup reuses `agents.unknownSession`/`agents.unknownAgent`.
Correct the request before retrying. Successful reads are omitted from
per-keystroke request traces; refusals retain the method, stable reason and
operation association with safe messages. Shared executable fixture:
[`composer-v1.json`](../fixtures/agents/composer-v1.json).

### Recorded conversation windows

#### Agent conversation projection

A desktop that requests `projection: true` in `agents.start` owns a view
identified by the returned session ID. Core applies accepted events before
publishing their sequence. Ordinary sends enter the projection before backend
delivery completes. Failed delivery retracts the corresponding row. Existing
hosts can continue to use the original event stream. Pass `compact: true` to
`agents.waitEvents` to receive change notifications and required UI events
without streaming message and tool bodies a second time. Sessions without an active projection,
including released views, deliver full event bodies even in compact mode. Recovery delivery
and acknowledgements keep their existing semantics. Hosts drain through the header's `exitSequence` before they stop waiting for final recoveries. A compact wait can include
`views`, a map of session IDs to installed revisions. Only events and recoveries for those sessions cross the boundary. Consecutive short text
suffixes for one row then arrive in `inline[session]` with the new revision,
row position, appended text and budget status in the same response.

`agents.projection` takes one application operation.

| Operation | Request | Result |
| --- | --- | --- |
| `open` | `agent?, cwd?` | An independent history viewer ID in `session`. Supply its catalog `agent` key to bind cached pages to its read grant. |
| `page` | `session, ticket, start, end, messages, before, replace?` | Applies one page from the existing record reader. An increasing ticket orders page changes. Replaying the same ticket is idempotent. `restarted` marks a full history viewer that reopened at this page. |
| `chunk` | `session, frame, offset` | Reads the next UTF-8 fragment of an oversized response. |
| `clearHistory` | `session, ticket` | Removes recorded rows, preserving live rows. |
| `read` | `session, after?, offset?, snapshot?` | A bounded update with `revision`, history `ticket`, `trimmed` rows, `outputDropped` upstream lines, their display total `dropped`, and `room` for another record page. |
| `release` | `session` | Releases rows, buffered updates and snapshot resources. Releasing twice is safe. |

A detached view can supply its session directory as `cwd` on `open`. Changed
files resolve against that directory, or against the live CLI working directory.
A tool row retains its latest supplied `diff`, including a missing versus empty
`oldText`. The per-text and aggregate retention limits also cover these diffs.
When `agents.start` resumes a session with `projection: true`, it can pass
`previousView` to keep the same agent's retained rows and their serials.
The resumed view keeps the upstream dropped-line count. Assistant replies and thoughts
with the same message ID remain distinct. Earlier live turns then occupy historical turn numbers. Only rows read from disk carry
`recorded: true`. Clearing history or losing the read grant preserves earlier live turns and invalidates
recorded data held by snapshots and response frames, even after row eviction. The old view remains
owned by the caller until the new process starts successfully.

On a first read or an expired cursor, `reset` is true. Replace rows starting
at `start`. Request `nextOffset` with the returned revision in `snapshot`
until the snapshot ends. In ordinary reads, apply `edits` in order. Each edit
specifies a zero-based position `at` and a row to insert at the end or replace,
a text suffix to append, or a row to remove. Apply any `cut` to the front
after that edit. `more` asks the reader to continue after the delivered
revision. A header or file list in the response replaces its previous value.
Absent optional row fields have their empty or false value. Row kinds 0 through 4 mean user input, assistant text, thought, tool and notice.
`serial` identifies a retained row across index changes. The original input
identified by `opening` is eligible for retry when the row's `retryable` and the
header's `canPrompt` are true. Pass its `retrySerial` to `agents.prompt` in
`send` mode. Other modes return `agents.invalidInputMode`. An unavailable opening
prompt or a mismatch in its serial, text or attachments returns `agents.retryUnavailable`.
A prompt whose original UTF-8 text exceeds the retention limit is ineligible for retry.
On process exit, `header.exit.stderrTail` carries the bounded CLI diagnostic tail.
Draft text, pending paste operations and native request progress remain local.

The live header carries `composerItems` once reported, including `[]` after
clear; before the first report it is absent and on exit it is null. User
rows with selected prompt tokens carry optional `references`, also retained
for retry. They count toward row retention and chunk budgets.

Read responses fit a 512 KiB payload budget. If a header, file list or row
would exceed it, the response carries `frame`, `chunk` and `nextByte`. Join
the chunks and decode the resulting page when `nextByte` is zero. A discarded
frame returns `agentSessions.invalidPage`. Retry from the last installed
revision. Ordinary file reads can pass `projection: {session,ticket}` to
`agentSessions.page` to merge the authorized page directly and return its byte
range. A detached viewer restarts at the requested page if the combined rows
would exceed its capacity. Its cursor advances over complete source lines that
fit after folding mirrors and partial tool updates. If one line alone normalizes beyond that capacity, it returns `tooLong`
with both offsets at the original cursor. Use the separate `page` operation for a page captured before resuming
a CLI that may immediately append to the source.

Files preserve their first-occurrence order within the retained session, a
turn, or a visible reply segment keyed by its first row serial. Empty paths
and non-mutating tools contribute no files. The retained view keeps up to
2,000 rows and a 4 MiB estimated row budget, including tool paths and their
changed-file index entries. Each tool row retains whole locations within a
1 MiB location budget. Reply text keeps a 256 KiB
prefix and tool output a 16 KiB tail on UTF-8 boundaries. A transport replay
gap, row eviction and dropped upstream output keep their respective meanings.

#### Compressed session history and gateway fallback

For direct JSON Lines sources, a glob selecting `a.jsonl` also selects
`a.jsonl.zst` (Zstandard) and `a.jsonl.gz` (gzip, with any number of members).
When several are selected in one source, one is read: the plain file, else the
Zstandard file.
Raw `convert` inputs still match literally against the declared globs. Core
keeps the actual archive path and uses decoded byte offsets for scans, ranges,
`readBytes`, paging and exports. Archives are scanned from the beginning on
change, with a 64 MiB Zstandard window and a 1 GiB decoded file limit. Invalid
archives count as failed files. Compressed files are not eligible for trash.

Gateway history uses the existing `sessionID`: `gateway:<agentID>:<originalID>`.
The original ID may contain colons. Within the requested, readable agents,
a native record with that agent ID (not the plugin ID) and exact original ID
wins. Otherwise the lexicographically first gateway record key wins and keeps
its own source and ID for reads. This choice precedes pagination, search and
usage aggregation. Removing the winning source reveals the next copy without
resyncing it. This is independent of provider gateway marks for pricing.

#### Converted session sources

`agentSessions.sync` uses the existing per-agent read grant. For a source with
`convert`, `roots` and `include` select raw regular files, never JSON Lines
outputs. With `paged` omitted or `false`, Core invokes the declared function
once per authorized nonempty listing, independent of modification times (including databases with sidecar
journals), with `{agentID, sourceID, paths}`. Paths are sorted absolute UTF-8
strings. No matches or an unresolved root is an empty snapshot without a call.
The result is exactly `{files: [{name, content}]}`. Each unique (case-insensitive)
name is a portable non-hidden single `.jsonl` component. Each content string
contains one JSON value per line and ends in LF. `{files: []}` clears the source.

`sessionSources[].paged` is an optional boolean allowed only with `convert`.
With `true`, each call for a nonempty listing has the same `agentID`, `sourceID`
and `paths` and exactly one additional field:

- The first request adds `known`, a map from exact file names to lowercase hex
  SHA-256 of the original UTF-8 `content` bytes including line endings. Only
  verified managed files from the last committed index for this plugin, agent
  and source qualify. It may be reduced to fit the parameter budget and is `{}`
  if nothing is reusable. The private generation digest is not this hash.
- Subsequent requests add only `cursor`, copied from the previous `nextCursor`.
  Cursors are opaque, nonempty ASCII strings of at most 128 bytes and must not repeat.

Each result is `{files: [...], nextCursor?: string}`. Omission of `nextCursor`
ends the sequence. An entry is exactly `{name, content, more?: true}` or
`{name, unchanged: true}`. Each fragment contains whole LF-terminated JSON
Lines. `more: true` requires the next entry to continue the exact same name,
even across pages. Concatenate verbatim and omit `more` on the final fragment.
Do not reopen completed names. Reuse requires an exact name sent in `known`
and a still valid copy matching its advertised hash. All pages together list
the entire replacement; omitted files are deleted only on successful commit.
See the [paged conversion fixture](../fixtures/agents/record-convert-paged-v1.json).

Per source: at most 1,024 inputs, 1 MiB serialized parameters per call, a shared
60-second conversion timeout, 4,096 outputs, 128 UTF-8 bytes per name, 8 MiB per
file and 16 MiB of unescaped content, including reused files. Only one-shot
converters have a 32 MiB serialized result budget. Paged conversion allows at
most 256 pages of 1 MiB serialized UTF-8 JSON each. Core rechecks authorization
on every page. Cancellation, timeout, revocation, a cursor cycle, an unfinished
file or any other failure preserves the previous commit. Never log cursors,
digests or content. Discovery refuses partial listings (100,000 entries, depth 16).
`agentSessions.discoveryFailed`, `agentSessions.convertFailed`,
`agentSessions.invalidConversion`, `agentSessions.conversionLimit`,
`agentSessions.conversionTimeout`, `agentSessions.conversionCacheFailed` and
`agentSessions.conversionBusy` are
stable failure details. A failed conversion or derived scan never publishes a
partial or empty replacement. The existing sync log records counts or a stable
failure category, not paths or contents.

The private cache holds immutable, content-addressed copies isolated by
plugin, agent and source. Unlike the SQLite index these files may contain
message text. `scan`, `read`, pages and exports use only indexed copies.
`agentSessions.files` returns `{files: [], trashable: false}` for a converted
session without visiting the raw root. Forget drops this agent's index and
copies, never its inputs. A revoked grant prevents sync and reads.

#### Recorded session pages

`agentSessions.page` takes `{agent, path, size, generation, cursor, direction}` for a
readable agent. `size` is a listed session's nonzero `readBytes` snapshot and
`generation` the same listing's `generation`; empty sessions need no page request. `direction` is `before`
or `after`, and `cursor` is zero, `size`, or a whole-line boundary previously
returned by Core. The answer is `{changed, tooLong, start, end, messages}`.
A nonempty source window advances in the requested direction even when no
message was found; use `start` to read older content and `end` for newer content.
An exhausted edge returns `start == end == cursor`. A zero size, invalid direction or an
interior cursor refuses with `agentSessions.invalidPage`; existing read grants,
source ownership and cached-file revision checks apply.

Core starts with 256 KiB of source, grows up to 16 MiB only when one line needs
it, and passes whole lines to the existing backend `read` function in batches
of at most 128 lines or about 64 KiB. A line that would take a nonempty batch past
64 KiB starts the next batch, so a long line is read alone and kept whole. The
encoded messages of a page are bounded to 768 KiB and 2048 messages, except
that the first complete batch is retained when it exceeds the page budget
while still fitting the backend result bound. A rejected next batch is read
again on the next page. `tooLong` stops a window that cannot advance within
the source bound. File replacement or truncation answers `changed` with no
messages: the cache reads such a file again under a new `generation`, and a page
whose `generation` is not the file's current one answers `changed` before reading,
even when the replacement has the same length; append-only growth beyond `size` stays outside the snapshot. Hosts
keep a bounded set of pages and reread evicted windows rather than truncating
long conversations. The backend `read` request includes `messageIDs: true`;
only then may a backend return the optional message `id`, an opaque source
identity for mirrors. Deduplicate it within the same agent, session and source
snapshot. The original read and title requests omit this flag, preserving the
strict message shape understood by older Core versions. The page request also sends
`toolCalls: true`, which lets a `tool` message carry the live `toolCall`
details (`toolCallID`, `status`, `toolKind`, `title`, `locations`); Core checks
them against the live event's bounds. `agentSessions.read` does not ask for them
and refuses a reading that carries any of these fields, even as `null`, with
`agentSessions.invalidRead`. See the executable
examples in [`record-page-v1.json`](../fixtures/agents/record-page-v1.json).

#### Recorded session actions

These commands only read the agents' session files; none deletes, moves or
rewrites them.

`agentSessions.resume` takes `{agent, sessionID, toolPath, shell?}` and answers
`{pluginID, agentID, sessionID, executable, arguments, shell, cwd?,
commandLine?}`. `arguments` are the agent's `terminal.resumeArguments` with
`${sessionID}` replaced; Core accepts only IDs of 1–256 ASCII letters, digits,
`.`, `_`, `:` and `-` not starting with `-` (`agentSessions.unsafeResume`).
`commandLine` is quoted for `posix` or `powershell`, by default the host
platform's, and is absent when a part holds a control character or, for
PowerShell, a `"`. Core starts nothing; the host runs `executable` with
`arguments` in `cwd` through its terminal form. The command needs the agent's
`agents.sessions.read` and `agents.run` grants and refuses with
`agentSessions.runNotGranted`, `agentSessions.toolNotFound`,
`agentSessions.unknownSession` or `agentSessions.noResume` besides the
refusals of `read`. A listed session's `resumable` says whether the agent
declares the arguments and the ID passes the rule.

`agentSessions.export` takes `{agent, sessionID, labels, maxBytes?, keep?,
utcOffsetSeconds?}` and answers `{changed, markdown, messages, truncated}`:
user and assistant messages under headings with their times and one line per
tool call, in file order, without thoughts or tool output, mirrors and the
records of one call folded. Every word of the export comes from the required
`labels` (`untitled`, `agent`, `session`, `directory`, `started`,
`lastActive`, `timeZone`, `user`, `assistant`, `tool`, `failed`,
`earlierOmitted`, `laterOmitted`; 1–256 bytes each, no control characters),
which the host takes from its translations; Core keeps no default text. `maxBytes` is 4 KiB to 4 MiB (default 1 MiB) and
`keep` is `start` or `end`; whole messages are kept from that side and a line
says the rest is left out. Core reads the session's own file from that side
through the backend's `read` with `messageIDs` and `toolCalls`, stops once it
has enough text, and reads at most 64 MiB. A file replaced during the export
answers `{changed: true}`. Missing, unknown or invalid labels and
out-of-range values refuse with `agentSessions.invalidExport`. Every
`agentSessions` command that takes an `agent` key refuses one that is
malformed or names no declared agent with `agentSessions.unknownAgent` and
`entry_not_found`; `agentSessions.archive` refuses only a malformed key, so a
session of a removed agent can still be restored.

`agentSessions.subagents` takes `{agent, sessionID}` and answers `{subagents,
subagentsTruncated}`: the threads the backend's `scan` described in `threads`
(requested with `threads: true`) or that calls name in `threadID`, earliest
first, each with its description, `title?`, `usage` (a summary without `key`)
and `calls` (rows shaped like `agentSessions.calls`, at most 2000 per answer,
`callsTruncated` per subagent). At most 256 subagents. A backend that reports
no threads gives `[]`.

`agentSessions.list` groups carry `category` when the directory is a disk or
share root, a temporary directory (macOS, Linux and Windows rules, chosen by
the form of the path) or a hidden folder below a home. Shared cases:
[`folder-categories-v1.json`](../fixtures/agents/folder-categories-v1.json).

`agentSessions.archive` rejects serialized marks over 16 MiB with
`agentSessions.archiveSaveFailed` before replacing the previous file.

`agentSessions.files {agent, sessionID}` requires a user request
(`agentSessions.userActionRequired`) and current read permission. It returns
`{trashable, files: [{path, otherSessions, size, modifiedMs, generation}]}`
in path order, at most 256 files. The scan records byte size (uint64), Unix
milliseconds (int64) and cache generation (int64). Treat metadata as usable
only when the whole set passes. The legacy count excludes direct children.
Even with zero other sessions, children sharing a file, another agent at the
same path, links, incomplete or truncated results, a changed source or parser
revision, or a mismatch with any scanned chunk prevent approval. Core checks
current source globs and the opened file identity. It never moves files.
The host must require true both before prompting and after confirmation,
compare the entire list and check native file identities immediately before
moving them. A preflight does not lock paths against later replacement.

`agentSessions.search` accepts `archived` as `include` (default), `hide` or
`only`, just like `list`. Filtering precedes the hit limit and snippet reads.
See [session history examples](../fixtures/agents/session-history-v1.json).

`agentSessions.search` with `snippets: true` reads each hit's range through
`read` and gives `snippet`, from 36 characters before the first matched word to
120 after it with `…` where cut, or the first 120 characters of the first
message with text when no word occurs; and `snippetMatches`, `[start, end]`
UTF-8 byte offsets into `snippet` of every matched word, merged where they
overlap or touch. Words match by the index's own rules: case-insensitive word
prefixes, adjacent pairs of CJK characters and single CJK characters. A hit
over 256 KiB, hits past 4 MiB in one search and hits the backend cannot read
carry neither field; the search does not fail.

#### Usage features

A plugin declares the usage features it implements for an agent in
`agents[].usage {rateLimits?, exchangeRates?, customPrices?,
rateLimitAlerts?}`; the catalog gives `usage` with each as a boolean. An
`agentUsage.*` command for a feature the declaration leaves out refuses with
`agentUsage.notDeclared` (`not_supported`), which the host shows as
unsupported. Core makes no network request for any of them.

- `refreshRateLimits {pluginID, agentID}` calls the plugin function with
  `{agentID}` (15 seconds), checks the answer as a `rateLimits` session event
  (`agentUsage.invalidAnswer`), keeps it timed now and answers `{rateLimits}`,
  the agent's entry as `agentSessions.stats` gives it.
- `refreshExchangeRates {pluginID, agentID, currencies}` takes 1–32 ISO 4217
  codes other than `USD` (`agentUsage.invalidCurrency`), calls the function
  with `{agentID, base: "USD", currencies}` and accepts exactly `{rates}`, units
  per US dollar above 0 and at most 10000000 for asked currencies. It answers
  every kept rate, `{currency, perUSD, atMs, pluginID, agentID}`.
  `setCurrency {currency}` takes a code with a kept rate
  (`agentUsage.noExchangeRate`), or `null` or `USD`. Costs stay in US dollars;
  `agentSessions.stats` adds `currency {code, perUSD, atMs}`.
- `setPrice {pluginID, agentID, model, price}`: `price` is `{input, output,
  cacheRead?, cacheWrite?, reasoning?}` in US dollars per million tokens, 0 to
  100000 each, or `null`; at most 256 models per agent
  (`agentUsage.invalidPrice`). The agent's calls of `model` use it whatever
  provider served them, before the price table and without one.
- `setAlert {pluginID, agentID, window, thresholds}`: up to four percentages
  1–100, duplicates dropped, `[]` removing them; at most eight windows per
  agent (`agentUsage.invalidAlert`). Rate-limit windows then carry `alert
  {thresholds, reached?}`, and Core logs `agent.usage.alert_hit` when a kept
  snapshot reaches a higher threshold than the one before it.
- `rateLimitHistory {pluginID, agentID, window?, sinceMs?, untilMs?}` answers
  `{windows: [{window, label?, windowMinutes?, points: [{atMs, usedPercent,
  resetsAtMs?}]}]}`, points oldest first (`agentUsage.invalidRange` when the
  range ends before it starts). Every kept snapshot adds a point per window,
  at least five minutes apart within a cycle (a closer reading replaces the
  last value), a new cycle always starting one; points older than 35 days
  and beyond 4000 per window are dropped, and `agentSessions.forget` removes
  the agent's history.
- `setGateway {provider, gateway}` marks a provider, as calls record it, as
  a gateway or unmarks it: 1–256 bytes without `/`, at most 64 gateways
  (`agentUsage.invalidGateway`). It needs no plugin declaration. Every read
  of the records (statistics, the overview, call rows, subagents) then
  counts a call whose provider is a gateway and whose model ID has a
  non-empty prefix before its first `/` under that prefix as its provider
  and the rest as its model; the requested model loses the same prefix.
  The gateway's own name is not kept. A call whose model has no prefix keeps
  the gateway as its provider. Cached overview days built under other marks
  are rebuilt when next read.
- `read {}` answers `{currency?, exchangeRates, gateways, agents: [{pluginID,
  agentID, prices, alerts}]}`, `gateways` the marked providers in order.

The settings (`usage-settings.json`) and history (`rate-limit-history.json`)
live owner-only in the `dataDirectory` of `agentSessions.configure`, which is
absolute and not the cache directory (`agentSessions.invalidDirectory`);
without it every command but `refreshRateLimits` refuses with
`agentUsage.notConfigured`. A settings file Core cannot read is moved to
`usage-settings.unreadable.json`. Changes and plugin calls run only for user
requests (`agentUsage.userActionRequired`). Other refusals:
`agentUsage.unknownAgent`, `agentUsage.notGranted` (the user enabled neither
running nor reading the agent), `agentUsage.backendUnavailable`,
`agentUsage.pluginFailed` and `agentUsage.saveFailed`.

`agentSessions.calls` rows, and the calls of `agentSessions.subagents`, carry
`readBytes` and `generation` of their file, so the host pages to a call with
`agentSessions.page`: before `call.range.end` for the page ending with the
call, after `call.promptRange.start` for the page starting with its prompt.
The backend's `scan` is asked for `promptRanges: true` and may give each call
`promptRange`, the prompt that started its turn, in the same file, ending at or
before the call's range; another range makes the chunk's answer invalid. The
cache keeps the range, never the text. With `previews: true`, `calls` reads
each distinct prompt range through `read` under the snippets' bounds (256 KiB
per range, 4 MiB per page, newest first) and gives `promptPreview`, the `user`
messages on one line cut after 120 characters with `…`; a range left unread
or that the backend cannot read gives none and the command does not fail. A
failed read is logged as `agent.records.excerpts_failed` (plugin, agent,
purpose, stable reason, number of ranges), as is one of search snippets.

The session cache's layout version is 7. Version 5 added the `account`,
`purpose`, `cancelled` and `toolUses` of calls and the daily rows that count
them. Version 6 added prompt ranges and version 7 adds identity-bound SHA-256
digests of parsed chunks for the trash preflight. A cache of another version is
deleted and rebuilt from the session files on the first sync.
