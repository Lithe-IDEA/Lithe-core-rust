# 编辑器、文档与预览 / Editor, documents, and previews

[中文](#中文) · [English](#english)

## 中文

### 声明主题与颜色

仅提供配色的插件在打包时写入 [`contributes.themes` 和 `contributes.colors`](../../contract/v1/README.md#theme-contributions)，声明 `requires.ui: 0` 和 `ui.contribute`。可从[合成示例](../../contract/v1/fixtures/manifest/themes.plugin.json)开始。无需后端或激活事件。以下方法适用于带后端的插件。

代码片段同样只写清单：[`contributes.snippets`](../../contract/v1/README.md#snippet-contributions) 给出前缀、正文和语言，由编辑器的补全提供，见[示例](../../contract/v1/fixtures/manifest/snippets.plugin.json)。后端在运行时生成的主题用 [`themes/register`](../../contract/v1/README.md#runtime-themes) 提供，权限是 `themes.register`。

插件后端通过插件函数协议读取打开的文档和选区、做版本化编辑、打开和定位文件、打开 HTML 预览或外部浏览器，并在编辑器里注册自己的动作和语言功能 Provider（定义、悬浮、补全等），还能把没有对应文件的文档（例如反编译出的库类源码）按 URI scheme 交给宿主打开。这些都是宿主方法，由 Rust Core 按权限校验、宿主执行；插件不直接操作编辑器。

| 项目 | 内容 |
| --- | --- |
| 清单字段 | 没有专用字段；用 `backend` 加下面的权限 |
| 能力 | `requires.backend: 0`，见[能力与协议版本](../capabilities-and-versions.md) |
| 协议 | `litheFunctions`，版本 `0` |
| API 编号 | API-09、10、11、12、15、16、25、27、28，见 [API 总表](../api-catalog.md) |
| 权限 | `documents.read`、`editor.edit`、`documents.save`、`editor.open`、`preview.open`、`browser.open`、`editor.actions`（同时需要 `documents.read`）、`editor.providers`（同时需要 `documents.read`）、`documents.contentProvider`（只授予 `documents/registerContentProvider`，不授予读写文档） |
| 激活事件 | 与后端相同：`onWorkspaceOpen`、`onCommand:<id>` 或网页调用 |
| Lithe 桌面端 | 已声明 `backend`；各方法是否可用由后端用 `getCapabilities` 在运行时发现，见[宿主现状](#宿主现状) |

### 方法对照

| 方法 | 权限 | API | 说明 |
| --- | --- | --- | --- |
| `documents/list`、`documents/getSnapshot`、`editor/getActive`、`editor/getSelections` | `documents.read` | API-09 | 包含未保存状态、版本、编码、换行符；一次最多 128 KiB，更长的文档用 `offset` 分段读取 |
| `editor/applyEdits`、`editor/replaceSelections`、`editor/insertText` | `editor.edit` | API-10 | 校验文档版本；输入法组字中和只读文档会被拒绝；一批编辑是一次撤销。`getSelections` 返回 `supportsEditSelections: true` 时，`applyEdits` 可成对提交 `selectionBefore` 和 `selectionAfter` |
| `documents/save`、`documents/saveAs`、`documents/close` | `documents.save` | API-11 | 经文档所有者保存，版本、撤销记录和语言会话不变；关闭前先保存，从不丢弃修改；另存为的目标必须不存在；文件在磁盘上变了时返回 `diskChanged`，不写入；不弹任何询问，见[契约](../../contract/v1/README.md#saving-documents-and-changing-files) |
| `editor/showWorkspaceChanges` | `editor.open` | API-12 | 打开[整个工作区改动](../../contract/v1/README.md#workspace-actions-and-live-plugin-settings)，不向插件返回路径或差异 |
| `editor/open`、`editor/reveal` | `editor.open` | API-15 | 返回 `documentID` 和版本；传入范围时只把光标放到起点 |
| `preview/openHTML` | `preview.open` | API-16 | `editorAndPreview` 或 `previewOnly` |
| `browser/openExternal` | `browser.open` | API-16 | HTTP(S) 地址或已保存的 HTML |
| `editor/registerActions` | `editor.actions` + `documents.read` | API-27 | 先用 `getCapabilities` 发现，再按工作区上下文注册；动作绑定普通函数和文件范围，不依赖 LSP、构建或运行。动作可以带多个图标、最多 4 个 `alternatives` 和点击结果 `reveal`，可用图标由宿主在 `services.editor.options.actionIcons` 中声明 |
| `editor/registerProviders` | `editor.providers` + `documents.read` | API-25 | 先用 `getCapabilities` 发现方法和 `services.editor.options.providerTypes`，再按工作区上下文注册；把 `definition`、`hover`、`completion`、`codeLens`、`foldingRange`、`semanticTokens`、`colorDecorations`、`lineDecorations`、`documentLink` 这 9 种类型绑定到普通函数；颜色范围通过单独的 `colorLegend` 定义明暗色并可与语义标记叠加；`lineDecorations` 用 `styleLegend` 定义整行背景和行号栏竖条，数据变了就注销并重新注册；不在 `providerTypes` 中的类型返回 `unsupportedOption`；语言服务器的语言功能结果优先，插件结果只补充；预算由宿主决定 |
| `documents/watch` | `documents.read` | API-04 | 订阅一个已打开文档的变化；给出最新摘要，正文用 `documents/getSnapshot` 读取，关闭时发 `{closed:true}` |
| `editor/openView` | `editor.open` | API-28 | 在本插件的编辑器标签里打开自己声明的工具窗口视图，返回 `{opened:true}`；`processView` 可以用可选的 `key` 同时开几个标签，同一个 `key` 选中原来的标签；`viewID` 必须是本插件清单 `ui.toolWindows` 的条目，否则在宿主看到请求前就以 `plugin.host.invalidParams` 拒绝；不需要新的清单字段，见[契约](../../contract/v1/README.md#editor-views-of-a-plugin-window) |

所有方法都要带 `context: {contextID, generation}`；除 `documents/registerContentProvider` 外，远程工作区上下文返回 `plugin.host.authorityUnsupported`。`documents/registerContentProvider` 见下一节。

### 编辑器动作与语言功能 Provider

| 项目 | 规则 |
| --- | --- |
| 动作形状 | 后端的采集函数返回 `{actions: [{id, range, title, icon, invoke}]}`：位置是 1 起算的 UTF-16，范围半开且不能切开代理对；至多 1000 个动作、序列化后至多 1 MiB，格式错误的结果整体被拒绝；同一行的动作共用一个菜单 |
| 图标 | `icon` 是宿主声明的展示标记，图标只表示一张图，不表示操作：测试图标不会让动作变成测试，宿主也不会因为图标启动任何东西 |
| 采集与点击 | 采集只读，不能发网络请求或执行业务；编辑会立即让旧动作失效并取消旧的采集；点击时宿主再次校验文档、上下文、会话和注册。点击要运行或调试代码，应在 `getCapabilities` 列出 `run/start`、`debug/start` 后通过这两个方法发起，让运行出现在宿主的 Run 和 Debug 窗口里，见[调试适配器](debug-adapters.md) |
| 动作校验 | 共享的 Core 命令 `plugins.editorActions.decode`，请求带 `version`（必须为 `0`）、`kind`（`registration`、`actions` 或 `invokeResult`）、宿主声明的 `icons` 和 `sourceBytes` |
| Provider 合并 | 语言服务器的结果在先：悬浮段落和补全项跟在语言服务器之后，定义把插件位置加到服务器的位置上，代码镜头、折叠范围和链接直接加入，语义标记只用于语言服务器没有语义标记的文件；颜色范围不取代语义标记。Core 命令 `plugins.editorProviders.decode` 的 `kind: "mergeColorDecorations"` 按 `<pluginID>/<registrationID>` 的字典序合并颜色来源，较早来源在重叠位置优先，后续范围裁切为未覆盖部分 |
| 预算 | 悬浮和补全 400 ms，定义 1500 ms，其余 2000 ms；迟到的或属于旧文档版本的答案被无声丢弃；注册不能自定预算 |
| 没有这些方法的宿主 | `getCapabilities` 没有列出 `editor/registerActions` 或 `editor/registerProviders` 时宿主不呈现对应功能，插件仍保留自己的命令和窗口入口；不认识 `editor.actions` 或 `editor.providers` 权限的宿主拒绝安装该包，不会悄悄授予 |

### 自定义编辑器（API-28）

插件可以用 [`ui.customEditors`](../../contract/v1/README.md#custom-editors) 为某类文件提供自己的编辑器，例如把 `*.md` 显示成实时渲染的页面。示例清单是 [`custom-editor.plugin.json`](../../contract/v1/fixtures/ui/custom-editor.plugin.json)。

| 项目 | 规则 |
| --- | --- |
| 匹配 | `files` 是 1–32 个文件名或工作区相对路径的模式，支持 `*`、`?`、`**`，忽略 ASCII 大小写；几个编辑器都匹配时，最具体的模式在前 |
| 选用 | 安装插件不改变打开方式；用户在文件的标签里切换，也可以设为这类文件的默认编辑器，随时可以回到文本 |
| 主体 | `processView` 或 `nativeView`，恰好一个，画在该文件自己的标签里 |
| 文档 | 归宿主：和文本编辑器共用缓冲区、撤销、未保存状态和保存。插件用 `editor/applyEdits` 改，用 `documents/watch` 得知别处的改动 |
| 权限 | `ui.contribute`、`documents.read` 和 `backend`；要修改文档还需要 `editor.edit` |

### 内容 Provider（API-12）

语言服务器可能给出没有文件的文档（例如库类的反编译源码）。插件把这些文档当作一个 URI scheme 提供，用 `documents/registerContentProvider`，权限 `documents.contentProvider`（需要 `backend`）。

| 方法 | 权限 | API | 参数 | 结果 |
| --- | --- | --- | --- | --- |
| `documents/registerContentProvider` | `documents.contentProvider` | API-12 | `{context, scheme, function}` | `{subscriptionID}` |

- 注册只记录绑定，不会调用后端；`function` 必须已经在当前会话里注册。用已有的 `subscriptions/dispose` 撤销。
- `scheme` 是 1 到 64 个小写 ASCII 字母、数字、`+`、`-` 或 `.`，以字母开头。宿主或平台自己解析的 scheme 会被拒绝：`about`、`blob`、`data`、`file`、`ftp`、`http`、`https`、`javascript`、`lithe`、`mailto`、`untitled`、`ws`、`wss`。scheme 不合法、保留或 `function` 不是函数 ID，返回 `plugin.host.invalidParams`。
- 每个工作区窗口里每个 scheme 只能有一个 Provider；再注册同一个 scheme 返回 `plugin.host.preconditionFailed`。
- 打开 URI 带这个 scheme 的文档时，宿主用工作区 `context` 和 `{uri}` 通过 `lithe/function/invoke` 调用该函数。函数返回字符串或 `{content: string}`，最多 1 MiB，文档以只读方式打开；其他返回、失败或超时（宿主等 30 秒）都会向用户显示错误，不打开任何文档。
- Provider 是文本的唯一来源：文档关闭后宿主不保留副本，重新打开时再问一次。会话结束或上下文关闭会撤销 Provider。
- 只有 `documents.contentProvider` 授予这个方法；聚合服务名 `documents` 和其他授权都不会放行，返回 `plugin.host.permissionDenied`（`-32010`）。

### 宿主现状

| 宿主 | 现状 |
| --- | --- |
| Lithe 桌面端 | 声明 `backend`。后端能调用的方法以 `getCapabilities` 的返回为准，它只列出权限允许、且宿主注册了处理器的方法。桌面端提供文档、编辑器读写和打开定位、`browser/openExternal`（仅 HTTP 和 HTTPS）、内容 Provider、编辑器动作和语言功能 Provider；不提供 `preview/openHTML`。能力清单见[桌面端源码](https://github.com/1lck/Lithe-IDEA/blob/main/desktop/internal/pluginhost/pluginhost.go) |

### 契约章节

| 章节 | 内容 |
| --- | --- |
| [Public document, file and window methods](../../contract/v1/README.md#public-document-file-and-window-methods) | 文档、编辑、打开、预览、浏览器方法的参数、限制和失败码 |
| [Independent editor actions](../../contract/v1/README.md#independent-editor-actions) | `editor/registerActions` 的注册、范围、调用和撤回，以及图标、`alternatives` 和点击结果 |
| [Editor language-feature providers](../../contract/v1/README.md#editor-language-feature-providers) | `editor/registerProviders` 的注册、选择器、结果形状、预算和合并规则，包括 [color decorations schema](../../contract/v1/editor-color-decorations.schema.json) 和 [line decorations schema](../../contract/v1/editor-line-decorations.schema.json) |
| [Content providers](../../contract/v1/README.md#content-providers) | `documents/registerContentProvider` 的 scheme 规则、调用、只读文档和撤回 |
| [Editor views of a plugin window](../../contract/v1/README.md#editor-views-of-a-plugin-window) | `editor/openView` 的视图声明校验、标题和标签行为 |
| [Workspace contexts and capability discovery](../../contract/v1/README.md#workspace-contexts-and-capability-discovery) | `contextID`/`generation` 与 `getCapabilities` |
| [Outcomes and error codes](../../contract/v1/README.md#outcomes-and-error-codes) | 结果与错误码 |

### 示例与用例

| 文件 | 内容 |
| --- | --- |
| [`editor/editor-actions.plugin.json`](../../contract/v1/fixtures/editor/editor-actions.plugin.json) | `backend` 加 `editor.actions`、`documents.read`：`onWorkspaceOpen` 启动后注册编辑器动作 |
| [`editor/editor-actions.json`](../../contract/v1/fixtures/editor/editor-actions.json) | `plugins.editorActions.decode` 的 9 个 Core 用例：宿主声明的图标（含接口实现/继承覆写导航图标）和源码上限、`alternatives`、点击结果 `reveal`，以及整个结果被拒绝的情形 |
| [`editor/editor-providers.plugin.json`](../../contract/v1/fixtures/editor/editor-providers.plugin.json) | `backend` 加 `editor.providers`、`documents.read`：`onWorkspaceOpen` 启动后注册编辑器语言功能 Provider |
| [`editor/editor-providers.json`](../../contract/v1/fixtures/editor/editor-providers.json) | Core 注册、结果与合并用例：8 个注册用例、14 个结果用例，以及颜色来源排序、裁切和重复来源 ID 校验 |
| [`backend/command-backend.plugin.json`](../../contract/v1/fixtures/backend/command-backend.plugin.json) | 无工具窗口的 `ui` 命令读取文档并编辑 |
| [`backend/editor-view-ai-generate.plugin.json`](../../contract/v1/fixtures/backend/editor-view-ai-generate.plugin.json) | 声明 `editor.open`、`ai.generate` 和一个工具窗口视图的后端插件 |
| [`backend/function-protocol.json`](../../contract/v1/fixtures/backend/function-protocol.json) | `editor/applyEdits`、`editor/registerActions` 的标准请求与回复，以及 `versionConflict`、`readOnly` 等宿主失败码；还有 `documents/registerContentProvider` 的用例：需要 `documents.contentProvider` 授权、聚合名 `documents` 不够、保留 scheme、大写或数字开头的 scheme、非法函数名、缺少 `context` |

### 相关指南

- [插件后端：工作区上下文与宿主服务](../../guides/plugin-backend-workspace.md)

---

## English

### Theme and color declarations

For a palette-only package declare [`contributes.themes` and `contributes.colors`](../../contract/v1/README.md#theme-contributions), `requires.ui: 0` and `ui.contribute`. Start with the [manifest fixture](../../contract/v1/fixtures/manifest/themes.plugin.json). No backend or activation event is needed. The following methods apply to plugins with a backend.

Snippets need only the manifest too: [`contributes.snippets`](../../contract/v1/README.md#snippet-contributions) gives a prefix, a body and languages, and editor completion offers them; see the [example](../../contract/v1/fixtures/manifest/snippets.plugin.json). Themes a backend makes at run time are offered with [`themes/register`](../../contract/v1/README.md#runtime-themes) and the permission `themes.register`.

Through the plugin-function protocol, a plugin backend reads open documents and selections, applies versioned edits, opens and reveals files, opens an HTML preview or an external browser, and registers its own editor actions and language-feature providers (definition, hover, completion, and so on). It can also serve documents that have no file (such as the decompiled source of a library class) to the host as a URI scheme. These are host methods: Rust Core checks permissions and the host executes them. The plugin never drives the editor directly.

| Item | Value |
| --- | --- |
| Manifest field | None of its own; use `backend` with the permissions below |
| Capability | `requires.backend: 0`; see [capabilities and protocol versions](../capabilities-and-versions.md) |
| Protocol | `litheFunctions`, version `0` |
| API IDs | API-09, 10, 11, 12, 15, 16, 25, 27, 28; see the [API catalog](../api-catalog.md) |
| Permissions | `documents.read`, `editor.edit`, `documents.save`, `editor.open`, `preview.open`, `browser.open`, `editor.actions` (also needs `documents.read`), `editor.providers` (also needs `documents.read`), `documents.contentProvider` (grants only `documents/registerContentProvider`, not reading or editing documents) |
| Activation | As for the backend: `onWorkspaceOpen`, `onCommand:<id>`, or a page call |
| Lithe desktop | Declares `backend`; a backend finds which methods are usable with `getCapabilities` at runtime. See [Host status](#host-status) |

### Methods compared

| Method | Permission | API | Notes |
| --- | --- | --- | --- |
| `documents/list`, `documents/getSnapshot`, `editor/getActive`, `editor/getSelections` | `documents.read` | API-09 | Includes unsaved state, version, encoding, line endings; at most 128 KiB per call, longer documents in parts with `offset` |
| `editor/applyEdits`, `editor/replaceSelections`, `editor/insertText` | `editor.edit` | API-10 | Checks the document version; refused during IME composition and on read-only documents; one batch is one undo step. When `getSelections` reports `supportsEditSelections: true`, `applyEdits` accepts the pair `selectionBefore` and `selectionAfter` |
| `documents/save`, `documents/saveAs`, `documents/close` | `documents.save` | API-11 | Saves through the document's owner, keeping its version, undo history and language session; a close saves first and never discards edits; a save-as target must not exist; a file changed on disk returns `diskChanged` with nothing written; nothing asks the user, see the [contract](../../contract/v1/README.md#saving-documents-and-changing-files) |
| `editor/showWorkspaceChanges` | `editor.open` | API-12 | Open [workspace-wide changes](../../contract/v1/README.md#workspace-actions-and-live-plugin-settings) without returning paths or diffs |
| `editor/open`, `editor/reveal` | `editor.open` | API-15 | Returns `documentID` and version; a range only places the caret at its start |
| `preview/openHTML` | `preview.open` | API-16 | `editorAndPreview` or `previewOnly` |
| `browser/openExternal` | `browser.open` | API-16 | An HTTP(S) URL or saved HTML |
| `editor/registerActions` | `editor.actions` + `documents.read` | API-27 | Discover it with `getCapabilities`, then register per workspace context; actions bind ordinary functions and file scopes, independent of LSP, build, or run. An action can carry multiple icons, up to 4 `alternatives`, and a click result `reveal`; the host declares the usable icons in `services.editor.options.actionIcons` |
| `editor/registerProviders` | `editor.providers` + `documents.read` | API-25 | Discover the method and `services.editor.options.providerTypes` with `getCapabilities`, then register per workspace context; binds the 9 types `definition`, `hover`, `completion`, `codeLens`, `foldingRange`, `semanticTokens`, `colorDecorations`, `lineDecorations`, and `documentLink` to ordinary functions; `lineDecorations` takes a `styleLegend` of line backgrounds and gutter bars (register again when its data changes); color ranges use a separate `colorLegend` for light and dark appearances and can layer over semantic tokens; a type outside `providerTypes` returns `unsupportedOption`; language-server language-feature results come first and plugin results only add to them; the host sets the budgets |
| `documents/watch` | `documents.read` | API-04 | Follows one open document: events carry the newest summary, `documents/getSnapshot` reads the text, and `{closed:true}` comes when it closes |
| `editor/openView` | `editor.open` | API-28 | Opens one of the plugin's own declared tool window views in an editor tab, answering `{opened:true}`; with the optional `key` a `processView` has several tabs, and a key that has one selects it; `viewID` must be a `ui.toolWindows` entry of the plugin's manifest, otherwise Core refuses it with `plugin.host.invalidParams` before the host sees the request; it needs no new manifest field, see the [contract](../../contract/v1/README.md#editor-views-of-a-plugin-window) |

Every method takes `context: {contextID, generation}`; except for `documents/registerContentProvider`, a remote workspace context returns `plugin.host.authorityUnsupported`. `documents/registerContentProvider` is described in the next section.

### Editor actions and language-feature providers

| Topic | Rule |
| --- | --- |
| Action shape | The backend's collection function returns `{actions: [{id, range, title, icon, invoke}]}`: positions are one-based UTF-16, ranges are half-open and cannot split a surrogate pair; at most 1000 actions and 1 MiB serialized, and a malformed answer is refused whole; actions on the same line share one menu |
| Icons | `icon` is a presentation token the host declares; an icon names a picture, not an operation: a test icon does not make the action a test, and the host never starts anything because of an icon |
| Collection and click | Collection is read-only, with no network request or business execution; an edit invalidates the old actions immediately and cancels older collection; a click makes the host validate document, context, session, and registration again. A click that runs or debugs code should use `run/start` and `debug/start` once `getCapabilities` lists them, so the run appears in the host's Run and Debug windows; see [Debug adapters](debug-adapters.md) |
| Action validation | The shared Core command `plugins.editorActions.decode`; its request carries `version` (must be `0`), `kind` (`registration`, `actions`, or `invokeResult`), and the host-declared `icons` and `sourceBytes` |
| Provider merging | Language-server results come first: hover sections and completion items follow the server's, definitions add plugin locations to the server's, code lenses, folding ranges, and links are added, and semantic tokens apply only to files whose language server has none; color ranges do not replace semantic tokens. The Core command `plugins.editorProviders.decode` with `kind: "mergeColorDecorations"` merges colors by `<pluginID>/<registrationID>` in lexical order; the earlier source wins at overlapping positions and later ranges are clipped to uncovered portions |
| Budgets | Hover and completion 400 ms, definition 1500 ms, the rest 2000 ms; a late answer, or one for an older document version, is dropped without an error; a registration cannot set its own budget |
| A host without these methods | A host whose `getCapabilities` does not list `editor/registerActions` or `editor/registerProviders` presents no such feature, and the plugin keeps its own command and window entry points; a host that does not recognize the `editor.actions` or `editor.providers` permission refuses the package instead of granting it silently |

### Custom editors (API-28)

With [`ui.customEditors`](../../contract/v1/README.md#custom-editors) a plugin offers its own editor for some files, such as a live-rendered page for `*.md`. The example manifest is [`custom-editor.plugin.json`](../../contract/v1/fixtures/ui/custom-editor.plugin.json).

| Item | Rule |
| --- | --- |
| Matching | `files` holds 1–32 patterns of file names or workspace-relative paths with `*`, `?` and `**`; ASCII case is ignored. When several editors match, the closest pattern comes first |
| Choosing | Installing a plugin changes nothing. The user switches in the tab of the file, can make the editor the default for such files, and can always go back to the text |
| Body | Exactly one of `processView` and `nativeView`, drawn in the tab of the file |
| Document | The host's: one buffer, undo history, unsaved state and saving with the text editor. The plugin edits with `editor/applyEdits` and learns of other changes with `documents/watch` |
| Permissions | `ui.contribute`, `documents.read` and `backend`; also `editor.edit` to change the document |

### Content providers (API-12)

A language server may hand out documents that have no file (such as the decompiled source of a library class). The plugin serves them as a URI scheme with `documents/registerContentProvider`, granted by `documents.contentProvider` (needs `backend`).

| Method | Permission | API | Params | Result |
| --- | --- | --- | --- | --- |
| `documents/registerContentProvider` | `documents.contentProvider` | API-12 | `{context, scheme, function}` | `{subscriptionID}` |

- Registration only records the binding and never calls the backend; `function` must already be registered on the session. Withdraw it with the existing `subscriptions/dispose`.
- `scheme` is 1 to 64 lowercase ASCII letters, digits, `+`, `-`, or `.`, and starts with a letter. The schemes the host or the platform resolves are refused: `about`, `blob`, `data`, `file`, `ftp`, `http`, `https`, `javascript`, `lithe`, `mailto`, `untitled`, `ws`, and `wss`. A malformed or reserved scheme, or a `function` that is not a function ID, returns `plugin.host.invalidParams`.
- A scheme has one provider per workspace window; registering it again returns `plugin.host.preconditionFailed`.
- When a document whose URI has that scheme is opened, the host calls the function through `lithe/function/invoke` with the workspace `context` and `{uri}`. The function answers a string, or `{content: string}`, of at most 1 MiB, and the document opens read-only. Any other answer, a failure, or a timeout (the host waits 30 seconds) shows the user an error and opens nothing.
- The provider is the only source of the text: the host keeps no copy once the document closes and asks again when it is reopened. Ending the session or closing the context withdraws the provider.
- Only `documents.contentProvider` grants this method; the aggregate service name `documents` and other grants do not, and return `plugin.host.permissionDenied` (`-32010`).

### Host status

| Host | Status |
| --- | --- |
| Lithe desktop | Declares `backend`. The methods a backend can call are whatever `getCapabilities` returns, which lists only methods the permissions allow and the host has registered a handler for. The desktop provides documents, editor reads and edits, open and reveal, `browser/openExternal` (HTTP and HTTPS only), content providers, editor actions, and language-feature providers; it does not provide `preview/openHTML`. The capability list is in the [desktop source](https://github.com/1lck/Lithe-IDEA/blob/main/desktop/internal/pluginhost/pluginhost.go) |

### Contract sections

| Section | Content |
| --- | --- |
| [Public document, file and window methods](../../contract/v1/README.md#public-document-file-and-window-methods) | Parameters, limits, and failure codes for document, edit, open, preview, and browser methods |
| [Independent editor actions](../../contract/v1/README.md#independent-editor-actions) | Registering, scoping, invoking, and withdrawing `editor/registerActions`, plus icons, `alternatives`, and click results |
| [Editor language-feature providers](../../contract/v1/README.md#editor-language-feature-providers) | Registering `editor/registerProviders`, selectors, result shapes, budgets, and merge rules, including the [color decorations schema](../../contract/v1/editor-color-decorations.schema.json) and the [line decorations schema](../../contract/v1/editor-line-decorations.schema.json) |
| [Content providers](../../contract/v1/README.md#content-providers) | Scheme rules, invoking, read-only documents, and withdrawing for `documents/registerContentProvider` |
| [Editor views of a plugin window](../../contract/v1/README.md#editor-views-of-a-plugin-window) | How `editor/openView` checks the declared view, and the tab title |
| [Workspace contexts and capability discovery](../../contract/v1/README.md#workspace-contexts-and-capability-discovery) | `contextID`/`generation` and `getCapabilities` |
| [Outcomes and error codes](../../contract/v1/README.md#outcomes-and-error-codes) | Outcomes and error codes |

### Examples and cases

| File | Content |
| --- | --- |
| [`editor/editor-actions.plugin.json`](../../contract/v1/fixtures/editor/editor-actions.plugin.json) | `backend` with `editor.actions` and `documents.read`: registers editor actions after `onWorkspaceOpen` |
| [`editor/editor-actions.json`](../../contract/v1/fixtures/editor/editor-actions.json) | 9 Core cases for `plugins.editorActions.decode`: the host-declared icons (including interface implementation and inheritance override navigation tokens) and source limit, `alternatives`, click-result `reveal`, and results refused whole |
| [`editor/editor-providers.plugin.json`](../../contract/v1/fixtures/editor/editor-providers.plugin.json) | `backend` with `editor.providers` and `documents.read`: registers editor language-feature providers after `onWorkspaceOpen` |
| [`editor/editor-providers.json`](../../contract/v1/fixtures/editor/editor-providers.json) | Core cases for registrations, results, and merges, including color legend and range validation and stable source priority |
| [`backend/command-backend.plugin.json`](../../contract/v1/fixtures/backend/command-backend.plugin.json) | A `ui` command without a tool window that reads and edits documents |
| [`backend/editor-view-ai-generate.plugin.json`](../../contract/v1/fixtures/backend/editor-view-ai-generate.plugin.json) | A backend plugin declaring `editor.open`, `ai.generate` and one tool window view |
| [`backend/function-protocol.json`](../../contract/v1/fixtures/backend/function-protocol.json) | Canonical requests and replies for `editor/applyEdits` and `editor/registerActions`, plus host failure codes such as `versionConflict` and `readOnly`; also the `documents/registerContentProvider` cases: it needs the `documents.contentProvider` grant, the aggregate `documents` name is not enough, reserved schemes, an uppercase or digit-first scheme, a malformed function name, and a missing `context` |

### Related guides

- [Plugin backend: workspace contexts and host services](../../guides/plugin-backend-workspace.md)
