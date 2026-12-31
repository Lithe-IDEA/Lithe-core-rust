# 插件设置 / Plugin settings

[中文](#中文) · [English](#english)

## 中文

插件在清单里声明用户可以修改的选项。宿主负责显示控件、保存值、区分全局和项目两层，并把生效值传给 Core；Core 合并后展开到启动计划、`initializationOptions` 或语言服务器的 `workspaceConfiguration`。插件不写设置页代码，宿主也不需要认识插件。

| 项目 | 内容 |
| --- | --- |
| 清单字段 | `settings`、`settingActions`、`settingRegions` |
| 能力 | `settings`，版本 `0`。`workspaceConfiguration` 的展开和推送见[语言](languages.md) |
| 协议 | 没有专用协议；`settingActions` 和设置区域的视图调用的是插件自己的[插件函数](backend.md)，视图结果交给 Core 命令 `plugins.ui.applyResult` 校验 |
| API 编号 | [API-19](../api-catalog.md#现在能用的-api)：声明式设置和设置区域。`window.openSettings` 允许打开设置或市场；`settings.watch` 允许后端调用 [`settings/watch`](../../contract/v1/README.md#workspace-actions-and-live-plugin-settings) 并接收 `settings/didChange`，只读本插件的生效值。查看来源和修改设置仍在计划中。[API-37](../api-catalog.md#现在能用的-api)：设置文字的包内翻译 |
| 权限 | 声明设置不需要额外权限。设置不会改变运行的程序，所以不进入安装审查的程序列表 |
| 激活事件 | 不需要。值按设置的 `effect` 在下一次启动、模型重载、下一次运行或 `immediate` 推送时生效 |
| 桌面端 | 已声明 `settings`：按语言和构建系统分页、分组、全部控件类型、项目层、生效方式、页面按钮和设置区域 `settingRegions`（搜索关键词和插件视图）都已呈现，并按界面语言显示包内翻译 `l10n/` |

### 设置类型

| `type` | 字段 | 规则 |
| --- | --- | --- |
| `integer` | `minimum`、`maximum`、`unit`（可选） | `minimum` 和 `maximum` 必填 |
| `enum` | `options`，每项 `{value, title}` | 1–16 个选项；值只含字母、数字、`.`、`_`、`-` |
| `boolean` | — | 值是 `true` 或 `false` |
| `multiSelect` | `options`，每项 `{value, title}` | 1–32 个选项；值是互不相同的选项值数组 |
| `text` | `pattern`（必填）、`maxLength`（可选）、`placeholder`（可选） | `pattern` 必须匹配整个值；`maxLength` 默认 256，最多 1024 个 Unicode 标量 |
| `file`、`directory` | `placeholder`（可选） | 绝对路径，最多 1024 个 Unicode 标量；空值表示“未设置” |

所有类型的 `title`、`description` 都是宿主显示的文字，用英文写；其他界面语言用包内翻译文件提供（见[翻译](#翻译)）。`text`、`file` 和 `directory` 的值不以 `-` 开头，也不含控制字符。`default` 的 JSON 类型必须符合 `type`，并且被这个声明接受。

```json
"settings": [
  { "id": "heapMB", "type": "integer", "title": "Maximum memory",
    "default": 2048, "minimum": 512, "maximum": 8192, "unit": "MB" },
  { "id": "logLevel", "type": "enum", "title": "Log level", "default": "info",
    "options": [{ "value": "info", "title": "Information" }, { "value": "debug", "title": "Debug" }] },
  { "id": "telemetry", "type": "boolean", "title": "Send usage data", "default": false }
]
```

因为每个值都是数字、布尔值或已声明的选项值，设置永远不能注入额外参数，也不能改变运行的包内文件。存储的值如果已经不被声明接受（例如更新后缩小了范围），会被默认值替换，启动不会因此失败。未声明的 ID 的值被忽略。

### 放置、层级与生效方式

设置还可以声明它显示在哪里、什么时候生效。宿主只提供通用的注册点：每种语言和构建系统一个页面、分组、每种类型一个控件、项目/全局切换和按钮。页面上出现什么，由清单决定。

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

| 字段 | 含义 |
| --- | --- |
| `scope` | `global`（默认）：所有项目共用一个值。`project`：打开的项目可以覆盖它 |
| `effect` | 修改何时生效。`restart`（默认）：插件进程下一次启动。`immediate`：通过 `workspaceConfiguration` 推送给运行中的语言服务器。`reload`：下一次构建模型重载，宿主会重载插件的构建模型。`nextRun`：下一次运行或构建命令 |
| `page` | `{ "languageID": … }` 或 `{ "buildSystemID": … }`：设置显示在哪个语言或构建系统的设置页上，与插件自己的页面并列。任何插件都可以往页面上加内容；只要有已启用的插件为它提供内容，宿主就显示该页面 |
| `section` | 设置在页面上所属分组的标题 |

`settingActions` 最多 16 个，按唯一的 `id` 排序。每个按钮显示在插件自己的页面和它声明的 `page` 上；点击后调用本插件的插件函数 `function`，参数为空，由本插件为当前项目运行的提供者进程执行（见[插件函数](backend.md)）。`confirm: true` 让宿主先询问用户。宿主只负责按钮本身，不知道函数做什么。声明按钮也算使用了 `settings`。

由 Core 在校验时检查的放置和使用规则：

- `immediate` 设置只能出现在语言服务器的 `workspaceConfiguration` 里，它从不进入命令行或 `initializationOptions`，所以修改它从不需要新进程。[后端决定启动方式](languages.md#后端决定启动方式launchkind-backend)的服务器，启动函数也会收到 `immediate` 设置；设置变化时，只有函数重新给出的 `workspaceConfiguration` 立即生效。
- `text`、`file`、`directory` 设置只能是一个完整的模板值，或某个 `name=` 参数的值，不能是较长参数的一部分。

### 设置区域

声明的行画不出来的内容放进设置区域 `settingRegions`（最多 16 个，`id` 唯一，每页最多一个）：搜索关键词、一个视图（后端或原生库），或两者都有。区域放在它的 `page` 上（和设置一样，另外可以写 `{ "compilerID": … }` 放到编译器页），不写 `page` 时放在插件自己的设置标签上。

```json
"settingRegions": [
  { "id": "plt", "page": { "languageID": "elixir" },
    "keywords": ["PLT", "dialyzer cache"], "view": { "function": "settings.plt" } }
]
```

- `keywords`：1–32 个，忽略大小写互不相同，每个 1–64 个字符、不换行、首尾没有空白。设置搜索除了页面标题和声明的行，也按这些词找到页面，并打开到这个插件的部分。
- `view`：`{function}`，插件后端的视图函数，画在页面标题和插件声明的行之间。视图可以放宿主控件、画布，也可以用绑定控件编辑本插件的设置（和声明的行改的是同一份草稿）、放本插件按钮和显示本插件工具解析结果的工具行，但不能放树。工具行带 `choose` 时同时是该工具的[选择器](../../contract/v1/README.md#tool-rows-and-pickers)，旧宿主会拒绝带它的视图，要等包含它的桌面端发布后再写。需要 `backend`、`ui` 0 和 `ui.contribute` 权限；页面打开时宿主启动后端。
- [`nativeView`](../../contract/v1/README.md#native-library-views)：`{library, sha256, maxPending?}`，与 `view` 互斥，可同时写关键词。需要 `settings`、`ui` 和 `nativeUI` 0 及 `ui.contribute`，后端可选。
- 只写关键词的区域不需要后端。区域本身不保存任何值。声明区域也算使用了 `settings`。
- 区域里的画布要跟随窗口宽度时，按事件里的 `width` 排版：`viewBox` 的宽度就设成 `width`，`height` 取在这个宽度下画出来需要的高度，并在画布的 `on` 里写 `resize`。用户调整窗口大小、停下 400 ms 后，宿主发 `resize` 和新的 `width`，插件按新宽度返回重新排版的场景，场景始终一个单位一个点。不写 `pan` 时，宿主在答复到达前按[画布](../../contract/v1/README.md#canvas)的规则显示整个 `viewBox`，不会放大到裁掉下半部分。事件里没有 `width` 的旧宿主不发 `resize`，也可能拒绝写了它的画布，所以这时不写 `resize`，按固定宽度排版：桌面端窗口最小时，语言页的区域约 610 点宽，构建系统页和编译器页右侧详情里的区域约 340 点宽。

### 两层保存与生效顺序

宿主为每个插件的每个设置保存一个全局值，并把项目值保存在项目的 `.lithe/plugin-settings.json` 里（格式 `{pluginID: {settingID: value}}`，适合通过版本控制共享）。宿主把两者都作为 `settings` 和 `projectSettings` 传给 Core。Core 按这个顺序合并：项目值（只对 `scope: "project"` 有效）、全局值、默认值；存储的值如果不被声明接受，就跳过。

`plugins.declarative.resolveSettings` 返回每个生效值及其 `source`（`project`、`global` 或 `default`）。

### 翻译

插件包里的 `l10n/<语言>.json`（如 `l10n/zh-Hans.json`，[schema](../../contract/v1/plugin-l10n.schema.json)）把设置文字翻译成别的界面语言，按 ID 对应清单里的条目。没有翻译的语言，以及文件里没写到的文字，都显示 `plugin.json` 的原文。

```json
{
  "settings": {
    "dialyzer": { "title": "Dialyzer 静态分析" },
    "checks": { "title": "检查项", "options": { "format": "格式检查" } }
  },
  "sections": { "Server": "服务器" },
  "settingActions": { "rebuildPlt": { "title": "重建 PLT" } }
}
```

| 成员 | 翻译的内容 |
| --- | --- |
| `settings.<id>` | 设置的 `title`、`description`、`placeholder`、`unit`；`options.<值>` 是 `enum`、`multiSelect` 选项的标题 |
| `sections.<标题>` | 分组标题，键与 `section` 里写的原文完全一致 |
| `settingActions.<id>` | 按钮的 `title`、`description` |
| `settingRegions.<id>` | `keywords`：追加在声明的关键词后面的本语言关键词，忽略大小写重复的去掉。区域视图里的文字不在这里翻译：视图事件带界面语言，后端按它返回文字 |

- ID、选项值和顺序、保存的值、分组和分组顺序在所有语言下都不变，翻译只换显示的文字。
- 界面语言是 `zh-Hans-CN` 时，依次找 `l10n/zh-Hans-CN.json`、`l10n/zh-Hans.json`、`l10n/zh.json`，显示第一个通过检查的文件，所以一份 `zh-Hans` 就能覆盖所有地区。
- 一个文件有任何问题都整份不用，并以 `plugin.settings.invalidLocalization` 记进宿主日志，页面改用下一个候选或清单原文，不会因为翻译坏了而看不到设置。问题包括：不是 JSON 对象、超过 1 MiB、键重复、出现 `null`；条目里有格式没定义的字段；写了清单没有的设置、选项值、分组或按钮；翻译了清单没写的字段，或给没有选项的设置写 `options`；标题、占位符、单位、分组为空或超过 120 个字符，说明为空或超过 480 个字符。
- 不需要声明能力或 `requires`；不读翻译的宿主照常显示清单原文。Core 忽略不认识的顶层成员，以后翻译更多插件文字时沿用同一份文件。
- 翻译文件可以写 `"$schema"`，方便编辑器校验。

### 契约章节

| 章节 | 内容 |
| --- | --- |
| [Plugin settings](../../contract/v1/README.md#plugin-settings) | 设置的字段、类型、模板 `${setting:<id>}` 和使用规则 |
| [Placement, scope, effect, and page buttons](../../contract/v1/README.md#placement-scope-effect-and-page-buttons) | 放置位置、层级、生效时机、页面按钮和校验规则 |
| [Settings regions](../../contract/v1/README.md#settings-regions) | 设置区域的字段、关键词规则和放置 |
| [远端原生设置](../../contract/v1/README.md#remote-native-settings-sourcesettings-2) | 设置辅助程序、远端文件作用域、保存确认和回读 |
| [Plugin views](../../contract/v1/README.md#plugin-views) | 区域视图的事件、结果、控件、画布和预算 |
| [Translations](../../contract/v1/README.md#translations) | 包内翻译文件的格式、语言候选顺序和拒绝规则 |
| [Workspace configuration](../../contract/v1/README.md#workspace-configuration) | `workspaceConfiguration` 的展开和推送 |
| [Executable resolution](../../contract/v1/README.md#executable-resolution) | `setting` 类型的可执行文件候选：引用全局 `file` 设置选择工具路径、候选顺序和严格选择 |
| [Launch templates](../../contract/v1/README.md#launch-templates) | 设置值在模板里的替换规则 |

### 示例与用例

| 文件 | 内容 |
| --- | --- |
| [`settings/settings.plugin.json`](../../contract/v1/fixtures/settings/settings.plugin.json) | 放在 Elixir 语言页和 Mix 构建系统页上的设置、`immediate` 设置、`settingActions` 按钮，以及 Elixir 页上只带关键词的设置区域 |
| [`settings/l10n/zh-Hans.json`](../../contract/v1/fixtures/settings/l10n/zh-Hans.json) | 上面这份清单的简体中文翻译：设置标题、选项标题、分组标题、按钮和设置区域的关键词 |
| [`settings/localization-cases.json`](../../contract/v1/fixtures/settings/localization-cases.json) | 15 个翻译用例：按语言挑选文件、坏文件回退，以及每种拒绝和它的字段（含设置区域的关键词） |
| [`languages/node-runtime.plugin.json`](../../contract/v1/fixtures/languages/node-runtime.plugin.json) | 带插件设置的语言服务器（`node` 运行时） |
| [`build-systems/build-tool-path.plugin.json`](../../contract/v1/fixtures/build-systems/build-tool-path.plugin.json) | 用 `file` 设置选择构建工具的可执行文件候选 |
| [`debug-adapters/debug-adapter.plugin.json`](../../contract/v1/fixtures/debug-adapters/debug-adapter.plugin.json) | 调试适配器用 `file` 设置（`nextRun`）选择要调试的程序 |

设置相关的拒绝用例在 [`manifest/invalid-manifests.json`](../../contract/v1/fixtures/manifest/invalid-manifests.json)。

### 相关指南

- [从零构建一个完整生命周期的 LSP 插件](../../guides/lsp-plugin-lifecycle.md)
- [为语言插件接入构建、运行与测试](../../guides/build-tool-integration.md)

---

## English

A plugin declares, in its manifest, the options a user may change. The host draws the controls, stores the values, keeps the global and project layers apart, and passes the effective values to Core. Core merges them and expands them into launch plans, `initializationOptions`, or a language server's `workspaceConfiguration`. The plugin writes no settings-page code, and the host never needs to know the plugin.

| Item | Value |
| --- | --- |
| Manifest fields | `settings`, `settingActions`, `settingRegions` |
| Capability | `settings`, version `0`. Expanding and pushing `workspaceConfiguration` is described in [Languages](languages.md) |
| Protocol | None of its own; `settingActions` and settings-region views call the plugin's own [plugin functions](backend.md), and the Core command `plugins.ui.applyResult` checks view results |
| API IDs | [API-19](../api-catalog.md#apis-usable-now): declarative settings and settings regions. `window.openSettings` opens settings or the marketplace. With `settings.watch`, the backend can call [`settings/watch`](../../contract/v1/README.md#workspace-actions-and-live-plugin-settings) and receive `settings/didChange` for its own effective values. Source inspection and writes are still planned. [API-37](../api-catalog.md#apis-usable-now): packaged translations of settings text |
| Permissions | Remote native settings helpers are included in the package program review. Declarative preferences require no permissions. |
| Activation | Not needed. Values take effect according to the setting's `effect`: at the next start, a model reload, the next run, or an `immediate` push |
| Desktop | Declares `settings`: pages per language and build system, sections, every control type, the project layer, effects, page buttons, and settings regions `settingRegions` (search keywords and plugin views) are presented, in the interface language from the packaged translations `l10n/` |

### Setting types

| `type` | Fields | Rule |
| --- | --- | --- |
| `integer` | `minimum`, `maximum`, `unit` (optional) | `minimum` and `maximum` are required |
| `enum` | `options`, each `{value, title}` | One to 16 options; values contain only letters, digits, `.`, `_`, `-` |
| `boolean` | — | The value is `true` or `false` |
| `multiSelect` | `options`, each `{value, title}` | One to 32 options; the value is an array of distinct option values |
| `text` | `pattern` (required), `maxLength` (optional), `placeholder` (optional) | `pattern` matches the whole value; `maxLength` defaults to 256 and is at most 1024 Unicode scalars |
| `file`, `directory` | `placeholder` (optional) | An absolute path of at most 1024 Unicode scalars, or empty for "not set" |

`title` and `description` are text the host shows; write them in English and translate them for other interface languages in the package (see [Translations](#translations)). Text and paths never start with `-` and contain no control characters. `default` must have the JSON type of `type` and must be accepted by the declaration.

```json
"settings": [
  { "id": "heapMB", "type": "integer", "title": "Maximum memory",
    "default": 2048, "minimum": 512, "maximum": 8192, "unit": "MB" },
  { "id": "logLevel", "type": "enum", "title": "Log level", "default": "info",
    "options": [{ "value": "info", "title": "Information" }, { "value": "debug", "title": "Debug" }] },
  { "id": "telemetry", "type": "boolean", "title": "Send usage data", "default": false }
]
```

Because every value is a number, a boolean, or one of the declared option values, a setting can never inject extra arguments or change which package file runs. A stored value the declaration no longer accepts (for example after an update narrowed a range) is replaced by the default, and a launch never fails for it. Values for undeclared IDs are ignored.

### Placement, scope, effect, and page buttons

A setting may also say where it is shown and when a change takes effect. The host offers only generic registration points: a page per language and per build system, sections, one control per setting type, a project/global switch, and buttons. What appears there comes from the manifest.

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
| `scope` | `global` (default): one value for every project. `project`: the open project may override it |
| `effect` | When a change takes effect. `restart` (default): the next start of the plugin's processes. `immediate`: pushed to the running language server through `workspaceConfiguration`. `reload`: the next build-model reload, which the host performs for the plugin's build models. `nextRun`: the next run or build command |
| `page` | `{ "languageID": … }` or `{ "buildSystemID": … }`: the settings page that shows the setting beside the plugin's own page. Any plugin may add to a page; the host shows the page while an enabled plugin contributes to it |
| `section` | Heading the setting is grouped under on its page |

`settingActions` (at most 16, sorted by unique `id`) are buttons the host draws on the plugin's page and on their `page`. Each invokes the plugin function `function` of the same plugin with empty params, served by the plugin's own provider process for the open project (see [plugin functions](backend.md)). `confirm: true` makes the host ask first. The host owns the button and knows nothing about what the function does. Declaring actions counts as using `settings`.

Placement and use rules that Core checks at validation:

- An `immediate` setting may appear only in a language server's `workspaceConfiguration`. It never reaches a command line or `initializationOptions`, so a change never needs a new process. A [backend-resolved launch](languages.md#backend-resolved-launch-launchkind-backend) function receives `immediate` settings too; when one changes, only the `workspaceConfiguration` the function gives again takes effect at once.
- A `text`, `file`, or `directory` setting is a whole template value, or the value of one `name=` argument; it is never part of a longer argument.

### Settings regions

Content that declared rows cannot draw goes in `settingRegions` (at most 16, unique `id`s, at most one per page): search keywords, one view (backend or native library), or both. A region sits on its `page` (as for settings, plus `{ "compilerID": … }` for a compiler page), or on the plugin's own Settings tab when it names no page.

```json
"settingRegions": [
  { "id": "plt", "page": { "languageID": "elixir" },
    "keywords": ["PLT", "dialyzer cache"], "view": { "function": "settings.plt" } }
]
```

- `keywords`: 1–32, distinct ignoring case, each 1–64 characters without line breaks or surrounding spaces. Settings search finds the page by them in addition to the page title and the declared rows, and opens the page at this plugin's part.
- `view`: `{function}`, a view function of the plugin's backend, drawn between the page header and the plugin's declared rows. The view may hold host controls and canvases, edit the plugin's own settings through bound controls (the same draft the declared rows edit), show the plugin's buttons and tool rows with how its tools resolve, but no tree. A tool row with `choose` is also the tool's [picker](../../contract/v1/README.md#tool-rows-and-pickers); an older host refuses a view that writes it, so write it once a desktop release that includes it is out. It needs `backend`, `ui` 0, and the `ui.contribute` permission; the host starts the backend when the page opens.
- [`nativeView`](../../contract/v1/README.md#native-library-views): `{library, sha256, maxPending?}` instead of `view`, with optional keywords. Requires `settings`, `ui` and `nativeUI` 0 and `ui.contribute`, but no backend.
- A region with keywords only needs no backend. A region stores no values. Declaring regions counts as using `settings`.
- A canvas in a region that follows the window lays itself out for the event's `width`: its `viewBox` is `width` wide, its `height` is what the scene needs at that width, and its `on` lists `resize`. Once the user stops resizing the window for 400 ms, the host sends `resize` with the new `width`, and the plugin answers the scene laid out again, so it always draws at one point a unit. Without `pan`, the host shows the whole `viewBox` until the answer arrives (see [canvas](../../contract/v1/README.md#canvas)), never scaled up so far that its bottom is cut off. An older host sends no `width` and no `resize` and may refuse a canvas that lists it, so without `width` a plugin leaves `resize` out and lays the scene out for a fixed width: in Lithe desktop's smallest window a region is about 610 points wide on a language page and about 340 in the detail pane of a build system or compiler page.

### Two layers and their order

The host stores one global value per plugin and setting, and a project value in the project's `.lithe/plugin-settings.json` (`{pluginID: {settingID: value}}`, meant to be shared through version control). It sends both as `settings` and `projectSettings`. Core merges them in this order: project (only for `scope: "project"`), then global, then default, skipping a stored value the declaration no longer accepts.

`plugins.declarative.resolveSettings` returns each effective value with its `source` (`project`, `global`, or `default`).

### Translations

`l10n/<language>.json` files in the package (such as `l10n/zh-Hans.json`, [schema](../../contract/v1/plugin-l10n.schema.json)) translate settings text into other interface languages, matched to manifest entries by ID. A language without a translation, and any text a file leaves out, shows the `plugin.json` text.

```json
{
  "settings": {
    "dialyzer": { "title": "Dialyzer 静态分析" },
    "checks": { "title": "检查项", "options": { "format": "格式检查" } }
  },
  "sections": { "Server": "服务器" },
  "settingActions": { "rebuildPlt": { "title": "重建 PLT" } }
}
```

| Member | Translates |
| --- | --- |
| `settings.<id>` | The setting's `title`, `description`, `placeholder`, and `unit`; `options.<value>` is the title of an `enum` or `multiSelect` option |
| `sections.<heading>` | A section heading, keyed by the exact text `section` writes |
| `settingActions.<id>` | The button's `title` and `description` |
| `settingRegions.<id>` | `keywords`: keywords in this language added after the declared ones, dropping repeats ignoring case. A region view's own text is not translated here: view events carry the interface language, and the backend returns text in it |

- IDs, option values and their order, stored values, and sections and their order are the same in every language; a translation changes only the shown text.
- For the interface language `zh-Hans-CN` the host looks for `l10n/zh-Hans-CN.json`, `l10n/zh-Hans.json`, and `l10n/zh.json`, and shows the first file that passes the checks, so one `zh-Hans` file serves every region.
- A file with any problem is not used at all and is logged by the host with `plugin.settings.invalidLocalization`; the page uses the next candidate or the manifest text, so a broken translation never hides a setting. Problems are: not a JSON object, larger than 1 MiB, a repeated key, or `null`; a field the format does not define inside an entry; a setting, option value, heading, or action the manifest does not declare; a translation of a field the manifest leaves out, or `options` for a setting without options; an empty title, placeholder, unit, or heading or one longer than 120 characters, or an empty description or one longer than 480.
- No capability or `requires` entry is needed; a host that does not read translations shows the manifest text. Core ignores top-level members it does not know, so translations of more plugin text will use the same files.
- A translation file may contain `"$schema"` for editor validation.

### Contract sections

| Section | Content |
| --- | --- |
| [Plugin settings](../../contract/v1/README.md#plugin-settings) | Setting fields, types, the `${setting:<id>}` template, and use rules |
| [Placement, scope, effect, and page buttons](../../contract/v1/README.md#placement-scope-effect-and-page-buttons) | Placement, layers, effect timing, page buttons, and validation rules |
| [Settings regions](../../contract/v1/README.md#settings-regions) | Settings region fields, keyword rules, and placement |
| [Remote native settings](../../contract/v1/README.md#remote-native-settings-sourcesettings-2) | Package helpers, host source scopes, save confirmation and read-back |
| [Plugin views](../../contract/v1/README.md#plugin-views) | Events, results, controls, canvases, and budgets of region views |
| [Translations](../../contract/v1/README.md#translations) | Packaged translation files: format, language candidate order, and rejection rules |
| [Workspace configuration](../../contract/v1/README.md#workspace-configuration) | Expanding and pushing `workspaceConfiguration` |
| [Executable resolution](../../contract/v1/README.md#executable-resolution) | `setting` executable candidates: a global `file` setting selects the tool path, candidate order, and strict selection |
| [Launch templates](../../contract/v1/README.md#launch-templates) | How setting values are substituted in templates |

### Examples and cases

| File | Content |
| --- | --- |
| [`settings/settings.plugin.json`](../../contract/v1/fixtures/settings/settings.plugin.json) | Settings on the Elixir language page and the Mix build-system page, an `immediate` setting, `settingActions` buttons, and a keywords-only settings region on the Elixir page |
| [`settings/l10n/zh-Hans.json`](../../contract/v1/fixtures/settings/l10n/zh-Hans.json) | Simplified Chinese translation of that manifest: setting, option, and section titles, a button, and settings-region keywords |
| [`settings/localization-cases.json`](../../contract/v1/fixtures/settings/localization-cases.json) | 15 translation cases: choosing a file by language, falling back past a broken file, and each rejection with its field (settings-region keywords included) |
| [`languages/node-runtime.plugin.json`](../../contract/v1/fixtures/languages/node-runtime.plugin.json) | A language server with plugin settings (`node` runtime) |
| [`build-systems/build-tool-path.plugin.json`](../../contract/v1/fixtures/build-systems/build-tool-path.plugin.json) | A `file` setting selects the build tool's executable candidate |
| [`debug-adapters/debug-adapter.plugin.json`](../../contract/v1/fixtures/debug-adapters/debug-adapter.plugin.json) | A debug adapter uses a `file` setting (`nextRun`) to pick the program to debug |

Settings rejections are in [`manifest/invalid-manifests.json`](../../contract/v1/fixtures/manifest/invalid-manifests.json).

### Related guides

- [Building an LSP plugin end to end](../../guides/lsp-plugin-lifecycle.md)
- [Build, run, and test for language plugins](../../guides/build-tool-integration.md)

## Native source editors / 真实配置来源

`sourceSettings: 0` adds native forms and per-module tables backed by actual
tool configuration. See the normative [source editor contract](../../contract/v1/README.md#source-backed-settings-editors)
for `sourceEditor`, compiler placement, upstream context, inheritance, limits,
staging and conflict handling. The plugin must translate its labels itself.
Read actions explain that they may execute the project tool or wrapper; opening
a page does not authorize that execution. Only explicit Save stages changes,
and the host publishes them conditionally before refreshing upstream facts.

### Module structure pages (`sourceSettings: 1`)

Version 1 lets a source editor look like an IDE's project structure dialog:
a list of modules on the left and, for the selected module, tabs such as
Sources, Paths and Dependencies. Put the modules in a group with
`layout: "sidebar"`, nest submodules with `parent`, and give each field a
`section` to choose its tab. A dependency list is an `entryList`:

- Declare one `entryKinds` item per add-menu entry. Use `file` (optionally with
  `extensions`) for archives, `directory` for class or source folders, and
  `choice` for things the plugin knows, such as libraries or other modules.
  List only the choices that can be added now; the host refuses any other new
  value of that kind.
- Declare per-entry columns such as an "Export" checkbox or a scope menu in
  `attributes`; leave a key out of an entry to keep your default.
- Give entries a `title` and `detail` for display. They are ignored when the
  host compares values and are not sent back on Save.
- Pickers return absolute native paths. Store them the way your tool expects,
  for example relative to the module, and show the stored spelling on the next
  read.
- A module whose dependencies belong to a build file (Maven, Gradle, a lock
  file) can still appear: make the source read-only and project the resolved
  dependencies as its `effectiveValue`, with `effectiveSource` naming the file
  to edit.

Require `sourceSettings: 1` when any snapshot uses these members; hosts that
only support version 0 then do not install the plugin. The example is
[`settings-sources-modules.json`](../../../../rust/fixtures/plugins/settings-sources-modules.json).
