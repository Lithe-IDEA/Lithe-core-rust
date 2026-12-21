# Desktop themes

The existing Core JSON entry point routes these commands to `lithe-theme`. They
are pure and never open paths, invoke code, or load a URL. Native watchers and
conditional publication belong to the host. See the [resolution fixture](../fixtures/application/theme-v1.json)
and [color registry](../crates/theme/src/colors.json).

## Sources and budgets

1. Call `theme.planRead` with `{}` for `directory`, `overrides`, `maxEntries`,
   `maxBytes`, `maxTotal`. Enumerate at most `maxEntries + 1` basenames under
   the preference root's `themes` directory. Repeat with `{entries: string[]}`
   for the sorted `files: [{id,name}]` of portable regular-file candidates.
   Read only relative to the native preference root, rejecting links and
   nonregular files. A missing directory or override file is normal.
2. Send `theme.resolve` the observations below. Each field is optional.
   The limits are 512 entries, 128 local themes, 256 KiB per document,
   2 MiB combined local text, 16 documents per inheritance chain, 512
   color and palette entries, 512 token rules per document and 64 warnings
   per slot. Malformed requests or aggregate budget violations return
   `invalid_request`.
3. The response includes `mode`, `config`, the effective `active` slot,
   `choices` with stable selectors and display names, `errors` by selector,
   and `light` and `dark` results. Each carries `requested`, effective `id`,
   `name`, `dark`, `valid`, `colors`, `origins`, `tokens`, `semantic`,
   per-owner `variables` and `diagnostics`. Each choice is `{id, name, dark,
   highContrast, preview}`: `preview` holds the resolved colors a settings
   picker card renders for that document — `ui.background`, `ui.chrome`,
   `ui.panel`, `ui.editor`, `ui.text`, `ui.subtle`, `ui.primary`, `ui.primaryForeground`,
   `ui.line`, `ui.selection`, `ui.accent`, `syntax.keyword`, `syntax.string`,
   `syntax.comment`, `syntax.number`, `syntax.functionDeclaration`,
   `syntax.type` and `syntax.boolean`. A preview resolves the document's own
   palette, colors and syntax chain with derived and default colors filled in,
   without global or scoped overrides, editor syntax preferences or native
   ANSI. A chain that cannot resolve still gets a preview from the built-in
   default of the same appearance. Publish a complete immutable
   snapshot only if the read is still current. Never reuse a removed plugin's
   contributions.

| Input | Meaning |
| --- | --- |
| `mode`, `systemDark` | The original `settings.json` field `theme` (light, dark or empty) and OS appearance |
| `config` | Stored `themeConfig` with independent `lightTheme`, `darkTheme`, `highContrastLightTheme`, `highContrastDarkTheme` and the `highContrast` switch. `pluginThemeId` is optional. |
| `files` | Map of file **stem** to raw UTF-8 JSON text. No absolute paths. |
| `overrides` | Raw contents of `theme.overrides.json`, omitted when absent |
| `readErrors` | File stem (or `overrides.json`) to `size`, `encoding` or `read` |
| `nativeAnsi` | Up to 16 native color strings or nulls, applied only to unset indices with contrast at least 4.5 |
| `syntaxOverrides` | Explicit user editor role colors, without the syntax prefix |
| `plugins` | Enabled `{pluginID, contributes}` records projected by [installed contributions](../../shared/plugins/contract/v1/README.md#theme-contributions) |

## Theme files and overrides

A selector is `default`, a built-in (default-light, default-dark, mist, midnight,
alma-light, motty-dark, contrast-light, contrast-dark, solarized-light,
solarized-dark, gruvbox-light, gruvbox-dark, catppuccin-latte, catppuccin-mocha,
rose-pine-dawn, dracula, tokyo-night, github-light), `custom:<id>` or
`plugin:<pluginID>:<id>`.
An empty selection chooses the default matching the contrast and appearance.
The file `themes/dusk.json` could contain the following.

```json
{
  "version": 1, "id": "dusk", "name": "Dusk", "type": "dark",
  "extends": "default-dark",
  "palette": {"iris": "#b6acff"},
  "colors": {"ui.primary": "@iris", "ui.background": "#131325"},
  "syntax": {"keyword": "#FFC089"},
  "textMateRules": [{"scope":"entity.name.function","settings":{"foreground":"@iris"}}],
  "semanticTokenColors": {"method.declaration":{"foreground":"#AFF","bold":true}}
}
```

The first four fields are required. The stem and ID must match
`[a-z][a-z0-9_-]{0,63}` and cannot be a device name. Names are trimmed,
1–128 UTF-8 bytes, without controls or square brackets. A document may
reference a same-appearance parent. Colors accept #RGB, #RGBA, #RRGGBB,
#RRGGBBAA or @name. User formulas, paths and CSS expressions are never
evaluated. The bounded [scope mapping](../crates/theme/src/syntax.rs) maps
TextMate families to native editor token roles. Unknown selectors warn.
Semantic keys are type and optional dotted modifiers in editor order.
Styles allow a foreground and a space-separated `fontStyle` or explicit
bold, italic, underline and strikethrough flags.

`theme.overrides.json` is a flat color map with optional bracketed scopes,
for example `{"ui.primary":"#456","[custom:dusk]":{"ui.primary":"default","syntax.keyword":"#FC0"}}`.
Merge parents before the leaf, then global values, unique display name,
local ID and fully qualified ID. A scoped `default` restores the pre-global
value. Explicit editor preferences win. Only then derive missing dependents
of changed bases. An unchanged compatibility default cannot shadow a derived
value. An explicit window color always wins. Opaque consumers composite
alpha against their surface. Only user and plugin colors that pass validation
become display data.

Diagnostics carry `code`, `path`, `severity`. Missing parents, cycles, invalid
file structure/identity, type mismatches and unreadable files reject the slot.
Retain its last valid result when possible, otherwise use the resolved built-in
fallback. Bad individual colors, unknown IDs, unsupported scopes, and low
contrast warn without rejecting the file. Historical contrast warnings are
distinguished as `default_contrast`. Do not emit warnings each frame.

## CLI and checked edits

`application.cli.planLaunch` recognizes `[--cli] theme <operation> ...` before
the detached GUI path. It returns action `theme` with a checked `theme` command.
A single path named theme and `-- theme` remain file launches.
`theme.schema` with `{}` returns two generated JSON Schemas under `theme`
and `overrides`. `theme.planEdit` takes `{input,command,source?}` using the same
observations as resolve, a CLI command or settings edit, and the optional
raw input text. A failed plan never authorizes a write. Responses use `ok`,
`diagnostics`, optional `theme`, `choices`, `config`, `document` or a relative
`target` and `content` / `remove`. Verify the captured bytes and publish
atomically only after explicit confirmation. Before creating a new file,
recheck `theme.planRead` with the proposed basename added to the current
directory entries. Non-theme files also consume the directory entry budget.

* list, current, show, validate, export and schema are read-only. Validate
  checks a candidate independently of local overrides. Supply the ID from
  the read plan for a local candidate to enforce the filename. An external
  copy may have a different filename. Export writes the
  portable document to stdout. It resolves palette references at each layer
  and preserves effective semantic styles when a child rule is ignored.
* create, generate, import and update produce a single user document.
  Create seeds every color and syntax role with the slot's resolved colors,
  so the written file is immediately usable and editable. Import accepts
  standalone VS Code JSON/JSONC, IntelliJ .icls and XML
  .tmTheme palettes. Unsupported foreign roles do not create new IDs.
  Includes, external token files and entity definitions are rejected.
  Updates return `theme_in_use` if they would invalidate a working selection
  (including inactive contrast slots) or an existing descendant chain.
  File write plans check the final serialized bytes, including the retained
  override file. Unreadable themes still count toward the local theme limit.
  Exceeding the combined size or file count returns `catalog_limit`.
* delete refuses a selected or inherited theme. set changes just one
  selection under the application's preference lock. A successful process
  handoff is insufficient evidence of a successful save.
* preview is transient. override and reset edit a single fully qualified
  scope in the separate override file. For an existing explicit editor role,
  the plan instead returns the replacement `syntaxOverrides` map, including
  an empty map when removing the last entry. Check its original revision
  before saving `editorPreferences.syntaxColors`. Discard a stale draft on conflict
  only when the user explicitly reloads it.
