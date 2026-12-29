# 界面：工具窗口、命令、网页与插件视图 / UI: tool windows, commands, web pages and plugin views

[中文](#中文) · [English](#english)

## 中文

插件可以在工作台里放工具窗口和命令。窗口的外壳（停靠、标题、活动栏、顺序、布局、主题、生命周期）始终归宿主；插件只提供窗口内容：纯文本、包内网页、原生库视图、插件视图，或由插件自己的进程画好的画面。插件还可以声明独立窗口，它属于整个应用而不是某个工作区。插件视图的后端函数返回界面树（宿主控件、树）和画布节点，由宿主用原生控件绘制。同样的插件视图也能放进设置页的设置区域。命令可以打开插件自己的窗口，也可以不打开窗口，只通知后端。

| 项目 | 内容 |
| --- | --- |
| 清单字段 | `ui.terminalProviders`、`ui.toolWindows`、`ui.windows`、`ui.commands`（可选 `icon`）、`ui.newItems`、`ui.commitActions`、`ui.customEditors`、`ui.fileMenus` |
| 能力版本 | `ui` 0；插件视图的结果形状见 [`plugin-ui.schema.json`](../../contract/v1/plugin-ui.schema.json)，不另带版本号。见[版本对照](../capabilities-and-versions.md#能力版本requires) |
| 协议 | 网页通过 `functions.*` 调用[插件后端](backend.md)；插件视图由宿主经 `lithe/function/invoke` 按事件调用视图函数，每个结果交给 Core 命令 `plugins.ui.applyResult` 校验；没有窗口的命令通过 `litheFunctions` 0 的 `lithe/host/commands/didRun` 通知后端；`processView` 打开时宿主经 `lithe/function/invoke` 把一个本机套接字的路径交给后端，画面和输入走这条连接 |
| API 编号 | API-02、03、13、14、17、24，见 [API 总表](../api-catalog.md#现在能用的-api) |
| 权限 | `ui.contribute`；终端提供者加 `terminal.provide`；网页加 `ui.web`；没有窗口的命令加 `backend.launch`；后端弹出消息用 `window.messages`；后端打开自己的窗口用 `window.show`；读取暂存改动用 `git.staged.read` |
| 激活事件 | 每个终端提供者 `onTerminalProvider:<id>`，每个窗口 `onView:<window-id>`，每个命令 `onCommand:<command-id>` |
| Lithe 桌面端 | 声明 `ui` 0，呈现文本、网页、插件视图和 `processView` 工具窗口、`ui.windows` 独立窗口，以及提交说明旁边的 `ui.commitActions` 按钮；插件视图用 Viva 原生绘制宿主控件、树和画布。命令出现在命令面板里，也可以绑定快捷键；`placements` 里的 `toolbar` 和 `menu` 还没有入口。`editor/openView` 不能打开 `processView`；远程工作区里的插件工具窗口只显示尚不支持的说明 |

### 规则


- **关闭窗口后释放空闲进程**。只依赖 `backend` 和 `ui`、仅由原生工具窗口激活的独立后端可以在关闭完成时返回[释放声明](../../contract/v1/README.md#idle-view-backends)。仍有可见视图、请求或进程替换时宿主保留进程。旧宿主忽略该声明。
- **在侧栏选人**。当宿主声明 `agentPicker: true`，可用 [agentPair 和 agentTarget](../../contract/v1/README.md#native-agent-picker) 选择两位成员和单独的收件人。只按用户选中的代号隔离草稿与历史。普通按钮的 `agentPreview` 允许直接预览该次点击的提案，仍需原生确认。
- **成对交接**。当工具窗口收到 `agentRelays: true`，可以提出[两条独立会话的有界交接](../../contract/v1/README.md#bounded-agent-relays)。用户确认两位参与者和范围后，宿主最多发送 6 次，15 分钟后失效。每次仅在相应事件里返回一个下一步。停止、关闭、出错和超时都要释放任务占用，不能用磁盘记录恢复授权。当事件还带有 `agentWorkspaceRelays: true` 时，可指定 `scope: "workspace"` 并省略文档及版本。用户确认后不能切换范围。
- **用户向 Agent 咨询**。工具窗口拿到 `agentDrafts: true` 后，可以给按钮提供 [Agent 草稿](../../contract/v1/README.md#user-directed-agent-drafts)。例如诊断视图可以让用户把报错摘要送到可编辑的输入框。每次请求使用新按钮 ID，按读者区分线程。只有用户主动分享最终回复时才会收到 `agentReply`。
- **[原生终端提供者](../../contract/v1/README.md#native-terminal-providers)**：`ui.terminalProviders[]` 另需 `nativeUI` 0、`terminal.provide` 和 `onTerminalProvider:<id>`。按完整组合选择，逐次授权；不授予 `terminal.create`。见[清单](../../contract/v1/fixtures/ui/native-terminal.plugin.json)。

- **工具窗口**：1–64 个。每个窗口有稳定的 `id`、`title`、初始 `placement`（`left`、`bottom` 或 `right`）、整数 `order`（默认 0），以及且只能有一种内容：`text`（纯文本）、`web`（包内网页）、`view`（插件视图）、`nativeView`（原生库视图）或 `processView`（插件进程画的视图）。
- **[插件进程画的视图](../../contract/v1/README.md#process-views)**：`processView: {function, protocol}`，两项都必填。插件在自己的后端进程里排版和绘制，把画好的画面发给宿主，崩溃或卡住都不影响 Lithe。打开窗口时宿主建一个只有当前用户能进的本机套接字，调用 `function` 并给出路径 `endpoint`，后端没启动就顺带启动。每个窗口一条连接，一个进程可以有多个窗口；任何一方断开连接就是关闭窗口。同一视图可以用 [`editor/openView`](editor.md) 的 `key` 在编辑器标签里同时开几个。宿主还经这条连接告诉插件当前主题的全部颜色、编辑器字体，以及窗口是否看得见。`protocol` 是 Viva 的 `remote.Protocol`，宿主不支持时照常安装插件，并在窗口里说明需要别的版本。这不是沙箱，后端仍以用户权限运行。
- **[独立窗口](../../contract/v1/README.md#application-windows)**：`ui.windows[]` 最多 16 个，内容必须是 `processView`，可选 `size` 和 `minimumSize`（每边 200–4096 点）。它不属于任何工作区，同一个窗口最多开一个，位置和大小由宿主记住。由带 `windowID` 的命令或后端的 [`window/showView`](../../contract/v1/README.md#showing-a-window) 打开，不会自己弹出。
- **[原生库视图](../../contract/v1/README.md#native-library-views)**：`nativeView: {library, sha256, maxPending?, dependencies?}` 也可放进设置区域。另需 `nativeUI` 0，后端可选。有后端时可通过 `views/notify`（权限 `views.refresh`）向本插件已打开的原生视图按 `topic` 广播轻量状态变更通知（经可选 `lithe_native_notify` 钩子投递），支持独立进程模式下的跨页面状态同步。必须逐次明确同意，加载前排除链接并核验文件摘要；不能用安装批准代替。可选的 `dependencies` 声明入口库导入的包内库（每项 `{library, sha256}`，1–32 项，文件名在所有平台互不相同，且不得是入口库自身路径；不同目录的同名文件允许，入口库以唯一加载器名暂存）；终端提供者不接受该字段。省略时宿主仍只加载入口库，宿主加载时逐个核验摘要，自身只解析这些已声明的文件（平台加载器固有的默认搜索不受此改变）。
- **命令**：最多 128 个，`placements` 非空，取值为 `commandPalette`、`toolbar`、`menu`。带 `toolWindowID` 的命令打开同一插件的一个工具窗口，带 `windowID` 的打开一个独立窗口，两者不能同时写；都省略的命令只通知后端，此时 `toolWindows` 可以为空或省略。
- **[项目树的新建菜单](../../contract/v1/README.md#new-files-and-directories)** 支持 `ui.newItems`。插件提供名称校验、类型选择和内容，宿主在用户选择的目录下创建一个文件或目录。需要 `project.generate` 和 `workspace.metadata` 等权限。
- **[提交说明旁边的按钮](../../contract/v1/README.md#staged-changes-and-commit-actions)**：`ui.commitActions[]` 最多 8 个，每个指定一个后端函数。点击时宿主调用它，并给出当前的提交说明；函数返回 `message` 时，宿主把它填进输入框，已有文字则先问用户。函数可以用 `git/stagedChanges` 读取下一次提交的内容，并把它给的 `token` 一起返回，暂存改动变了宿主就不会使用这条说明。
- **[自定义编辑器](../../contract/v1/README.md#custom-editors)**：`ui.customEditors[]` 最多 16 个，为匹配 `files` 的文件提供编辑器，画在文件自己的标签里；由用户选用，文档仍归宿主。见[编辑器](editor.md)。
- **[文件的右键菜单](../../contract/v1/README.md#file-menus)**：`ui.fileMenus[]` 最多 16 个，为匹配 `files` 的文件在编辑器正文、标签页或项目树的右键菜单里增加菜单项。默认追加在宿主的菜单后面；`mode: "replace"` 时改为显示插件的菜单，宿主的菜单项收进最后一个子菜单。
- **网页窗口**：`web.entry` 是包内 `.html` 文件的相对路径，需要 `ui.web` 权限。网页的桥接和生命周期见[网页内容](../../contract/v1/README.md#web-content)。
- **插件视图**：`view.function` 是插件后端的私有函数，清单需要 `backend`、`ui` 0 和 `ui.contribute` 权限。宿主按事件（`open`、`click`、`change`、`select`、`viewport` 等）调用它，为某个工作区显示的视图调用时带着该窗口的工作区上下文，函数返回整个视图或按节点 ID 的补丁。一个视图最多 512 个界面节点、深度 16、2000 个树项和 8 个画布，每个画布最多 2000 个节点；超出预算或违反界面规则的结果整体拒绝，宿主保留上一版视图并显示错误和重试。工具窗口里不能绑定设置，设置区域里不能放树。设置区域里的工具行带 `choose` 时是该工具的[选择器](../../contract/v1/README.md#tool-rows-and-pickers)。官方 SDK 都用 `view(id, handler)`（Go 是 `View(id, handler)`）声明视图函数（[Node.js](../../sdk/node/README.md#plugin-views)、[Rust](../../sdk/rust/README.md#plugin-views)、[Go](../../sdk/go/README.md#plugin-views)、[Java](../../sdk/java/README.md#plugin-views)）。
- **没有窗口的命令**：需要 `backend`（清单 `requires`）、`ui.contribute` 和 `backend.launch` 权限，以及 `onCommand:<command-id>` 激活事件。`commands/didRun` 只是事件，不代表命令的业务动作成功。
- 所有 ID 以插件 ID 加点开头。标题最多 256 字节，窗口文本最多 65536 字节，按原样显示，不作为 HTML 或脚本执行。

### 契约章节

| 章节 | 内容 |
| --- | --- |
| [宿主负责的工作台界面](../../contract/v1/README.md#host-owned-workbench-ui) | 工具窗口、命令、ID、限制、宿主负责的部分 |
| [网页内容](../../contract/v1/README.md#web-content) | 包内网页、桥接、状态和生命周期 |
| [插件进程画的视图](../../contract/v1/README.md#process-views) · [独立窗口](../../contract/v1/README.md#application-windows) | `processView` 的声明、打开、存续和关闭，`ui.windows` |
| [标题和提醒](../../contract/v1/README.md#workspace-actions-and-live-plugin-settings) | `processView` 工具窗口可用 `header: "plugin"` 自绘标题行。用 `window/setViewBadge` 在本插件工具窗口按钮或已有编辑器标签上显示或清除圆点 |
| [打开自己的窗口](../../contract/v1/README.md#showing-a-window) | 后端用 `window/showView` 打开自己的工具窗口或独立窗口 |
| [插件视图](../../contract/v1/README.md#plugin-views) | 事件、结果与补丁、宿主控件、画布、预算、生命周期与失败 |
| [设置区域](../../contract/v1/README.md#settings-regions) | 设置页上的插件视图和搜索关键词（`settingRegions`），见[设置](settings.md) |
| [不打开窗口的命令](../../contract/v1/README.md#backend-only-commands) | 没有工具窗口的命令与 `commands/didRun` |
| [暂存改动与提交按钮](../../contract/v1/README.md#staged-changes-and-commit-actions) | `ui.commitActions` 的声明、调用和结果，`git/stagedChanges` |
| [自定义编辑器](../../contract/v1/README.md#custom-editors) | `ui.customEditors` 的声明、匹配和选用，文档归谁，`documents/watch` |
| [文件的右键菜单](../../contract/v1/README.md#file-menus) | `ui.fileMenus` 的声明、追加与覆盖、调用参数 |
| [UI 图标](../../contract/v1/README.md#ui-icons) | 宿主图标 ID（如 `{"host": "database"}`）与自带 SVG/PNG |
| [公共文档、文件和窗口方法](../../contract/v1/README.md#public-document-file-and-window-methods) | 后端弹出的消息 `window/showInformation`、`showWarning`、`showError` |
| [现有社区商店的窗口](../../contract/v1/README.md#existing-community-store) | 给已有社区包增加宿主绘制视图的步骤 |

### 示例与用例

| 文件 | 内容 |
| --- | --- |
| [`manifest/hello-lithe.plugin.json`](../../contract/v1/fixtures/manifest/hello-lithe.plugin.json) | `ui` 0：一个文本窗口和打开它的命令 |
| [`ui/web-panel.plugin.json`](../../contract/v1/fixtures/ui/web-panel.plugin.json) | 两个网页窗口和一个命令 |
| [`ui/native-panel.plugin.json`](../../contract/v1/fixtures/ui/native-panel.plugin.json) · [`ui/native-settings.plugin.json`](../../contract/v1/fixtures/ui/native-settings.plugin.json) · [`ui/native-dependencies.plugin.json`](../../contract/v1/fixtures/ui/native-dependencies.plugin.json) | `nativeUI` 0: `nativeView`，最后一个带 `dependencies` |
| [`ui/view-panel.plugin.json`](../../contract/v1/fixtures/ui/view-panel.plugin.json) | 工具窗口和设置区域里的插件视图 |
| [`ui/process-view.plugin.json`](../../contract/v1/fixtures/ui/process-view.plugin.json) | 工具窗口和独立窗口里插件进程画的视图，以及打开独立窗口的命令 |
| [`ui/commit-actions.plugin.json`](../../contract/v1/fixtures/ui/commit-actions.plugin.json)、[`ui/commit-action-results.json`](../../contract/v1/fixtures/ui/commit-action-results.json) | 提交说明旁边的两个按钮，以及函数结果的接受和拒绝用例 |
| [`ui/custom-editor.plugin.json`](../../contract/v1/fixtures/ui/custom-editor.plugin.json) | 为文件提供编辑器 |
| [`ui/file-menu.plugin.json`](../../contract/v1/fixtures/ui/file-menu.plugin.json) | 文件右键菜单的追加、覆盖和子菜单 |
| [`ui/view-results.json`](../../contract/v1/fixtures/ui/view-results.json) | `plugins.ui.applyResult` 的接受与拒绝用例：整页视图、补丁、画布颜色、界面规则 |
| [`backend/backend.plugin.json`](../../contract/v1/fixtures/backend/backend.plugin.json) | 网页窗口调用 `backend` 0 |
| [`backend/command-backend.plugin.json`](../../contract/v1/fixtures/backend/command-backend.plugin.json) | 不打开窗口的后端命令 |
| [`plugin-ui.schema.json`](../../contract/v1/plugin-ui.schema.json) | 视图函数结果的 JSON Schema |

清单层面的界面拒绝用例在 [`manifest/invalid-manifests.json`](../../contract/v1/fixtures/manifest/invalid-manifests.json)，视图结果的拒绝用例在 `ui/view-results.json`。

### 相关指南

- [插件后端：工作区上下文与宿主服务](../../guides/plugin-backend-workspace.md)

---

## English

A plugin can place tool windows and commands in the workbench. The window shell (docking, title, activity bar, order, layout, theme, lifecycle) always belongs to the host; the plugin supplies only the content: plain text, a packaged web page, a native library view, a plugin view, or pictures its own process draws. A plugin can also declare application windows, which belong to Lithe as a whole rather than to a workspace. For a plugin view, a backend function returns a UI tree (host controls and trees) and canvas nodes that the host draws with native controls. The same plugin views can also sit in a settings region of a settings page. A command can open one of the plugin's windows, or open none and only notify the backend.

| Item | Value |
| --- | --- |
| Manifest fields | `ui.terminalProviders`, `ui.toolWindows`, `ui.windows`, `ui.commands` (optional `icon`), `ui.newItems`, `ui.commitActions`, `ui.customEditors`, `ui.fileMenus` |
| Capability versions | `ui` 0; the shape of plugin view results is [`plugin-ui.schema.json`](../../contract/v1/plugin-ui.schema.json), which carries no version of its own. See [versions](../capabilities-and-versions.md#capability-versions-requires) |
| Protocols | Pages call the [plugin backend](backend.md) through `functions.*`; for a plugin view the host calls the view function through `lithe/function/invoke` once per event and passes each result to the Core command `plugins.ui.applyResult`; a command without a window notifies the backend with `lithe/host/commands/didRun` (`litheFunctions` 0); when a `processView` opens, the host gives the backend the path of a local socket through `lithe/function/invoke`, and pictures and input use that connection |
| API IDs | API-02, 03, 13, 14, 17, 24; see the [API catalog](../api-catalog.md#apis-usable-now) |
| Permissions | `ui.contribute`; `terminal.provide` for terminal providers; `ui.web` for web pages; `backend.launch` for a command without a window; `window.messages` for messages shown by the backend; `window.show` for a backend that opens its own windows; `git.staged.read` to read the staged changes |
| Activation events | `onTerminalProvider:<id>` per provider, `onView:<window-id>` per window, `onCommand:<command-id>` per command |
| Lithe desktop | Declares `ui` 0 and presents text, web, plugin view, and `processView` tool windows, `ui.windows` application windows, and `ui.commitActions` buttons beside the commit message; plugin views draw their host controls, trees, and canvases natively with Viva. Commands appear in the command palette and can be bound to shortcuts; the `toolbar` and `menu` values of `placements` have no entry point yet. `editor/openView` cannot open a `processView`, and in a remote workspace a plugin tool window only says that it is not supported yet |

### Rules

- **Release an idle process.** A backend dedicated to native tool windows can [offer release on close](../../contract/v1/README.md#idle-view-backends). A visible sibling, pending request or replacement start keeps the process. Older hosts ignore the offer.

- **Choose participants.** Use [agentPair and agentTarget](../../contract/v1/README.md#native-agent-picker) only with `agentPicker: true`. Keep histories separate by opaque selection. A click with `agentPreview` may open a confirmation sheet for its direct response.
- **Pair two sessions.** Check `agentRelays: true` before proposing a [bounded exchange](../../contract/v1/README.md#bounded-agent-relays). The user confirms the participants and the scope of each run. Propose one step per response, never more than six sends or 15 minutes. Release task ownership on stop, closure, failure and expiry. Stored records do not grant another send. With `agentWorkspaceRelays: true` the user may authorize `scope: "workspace"` without a document or version. Scope is fixed for the run.
- **Ask an agent.** When a tool window receives `agentDrafts: true`, a button can offer an [editable agent draft](../../contract/v1/README.md#user-directed-agent-drafts), for example to explain a diagnostic. Use distinct thread keys per audience and a fresh button ID per request. Only an explicit user share can produce an `agentReply`.

- **[Native terminal providers](../../contract/v1/README.md#native-terminal-providers)**: `ui.terminalProviders[]` also requires `nativeUI` 0, `terminal.provide` and `onTerminalProvider:<id>`. Select whole variants, authorize each load; no `terminal.create` grant. See the [manifest](../../contract/v1/fixtures/ui/native-terminal.plugin.json).

- **Tool windows**: 1–64. Each has a stable `id`, `title`, initial `placement` (`left`, `bottom`, or `right`), integer `order` (default 0), and exactly one kind of content: `text` (plain text), `web` (a packaged page), `view` (a plugin view), `nativeView` (a native library), or `processView` (drawn by the plugin's process).
- **[Process views](../../contract/v1/README.md#process-views)**: `processView: {function, protocol}`, both required. The plugin lays out and paints in its own backend process and sends the host the finished pictures, so a crash or a hang leaves Lithe running. When the window opens, the host creates a local socket only the current user can reach and calls `function` with its path, `endpoint`, starting the backend if needed. Each window has a connection of its own, and one process may have many; closing the connection on either side closes the window. The `key` of [`editor/openView`](editor.md) opens the same view in several editor tabs. The connection also tells the plugin every color of the current theme, the editor font, and whether the window is in sight. `protocol` is Viva's `remote.Protocol`; a host that does not support it still installs the plugin and says in the window that another version is needed. It is not a sandbox: the backend runs with the user's rights.
- **[Application windows](../../contract/v1/README.md#application-windows)**: up to 16 `ui.windows[]`, whose body must be a `processView`, with optional `size` and `minimumSize` (200–4096 points a side). They belong to no workspace, each is open at most once, and the host keeps their place and size. A command with `windowID` or the backend's [`window/showView`](../../contract/v1/README.md#showing-a-window) opens one; it never opens by itself.
- **[Native library views](../../contract/v1/README.md#native-library-views)**: `nativeView: {library, sha256, maxPending?, dependencies?}` also works in settings regions. Requires `nativeUI` 0 in addition to `ui` 0. A backend is optional; when present, it can broadcast bounded topic notifications to the plugin's open native views with `views/notify` (permission `views.refresh`, delivered through the optional `lithe_native_notify` hook) to keep separate in-process or isolated views synchronized without shared globals. Check consent, reject links and verify the file digest before every load, independently of install approval. The optional `dependencies` declares the package libraries the entry library imports (each `{library, sha256}`, 1–32 entries, file names distinct on every platform and never the entry library's own path; a same-named file in another directory is allowed, as the entry is staged under a unique loader name). Terminal providers refuse the field. Omitting it keeps the host loading the entry library alone, and a host that resolves dependencies verifies each digest and itself resolves only those declared files (the platform loader's own defaults are unchanged).
- **Commands**: up to 128. `placements` is nonempty and takes `commandPalette`, `toolbar`, or `menu`. A command with `toolWindowID` opens one of the same plugin's tool windows and one with `windowID` an application window, never both. A command with neither only notifies the backend; `toolWindows` may then be empty or omitted.
- **[New in the project tree](../../contract/v1/README.md#new-files-and-directories)** accepts `ui.newItems`. The plugin supplies choices, validation and content. The host creates a file or directory under the selected folder. Permissions include `project.generate` and `workspace.metadata`.
- **[Buttons beside the commit message](../../contract/v1/README.md#staged-changes-and-commit-actions)**: up to 8 `ui.commitActions[]`, each naming a backend function. Pressing one calls it with the current message. When it returns a `message`, the host puts it into the field, asking first if the field has text. The function can read what is about to be committed with `git/stagedChanges` and return its `token`; the host then does not use the message once the staged changes have changed.
- **[Custom editors](../../contract/v1/README.md#custom-editors)**: up to 16 `ui.customEditors[]`, each an editor for the files its `files` match, drawn in the tab of the file. The user chooses it, and the document stays the host's. See [Editor](editor.md).
- **[Context menu of files](../../contract/v1/README.md#file-menus)**: up to 16 `ui.fileMenus[]` add entries for the files their `files` match, in the text, on the tab or in the project tree. They follow the host's entries; with `mode: "replace"` the plugin's menu is shown instead and the host's entries move into a submenu at the end.
- **Web windows**: `web.entry` is a package-relative `.html` path and requires the `ui.web` permission. The bridge and lifecycle are in [Web content](../../contract/v1/README.md#web-content).
- **Plugin views**: `view.function` is a private function of the plugin's backend; the manifest needs `backend`, `ui` 0, and the `ui.contribute` permission. The host calls it once per event (`open`, `click`, `change`, `select`, `viewport`, and so on), with the window's workspace context when the view is shown for a workspace, and it returns a whole view or patches by node ID. A view holds at most 512 UI nodes, depth 16, 2000 tree items and 8 canvases of at most 2000 nodes each; a result over budget or against a surface rule is refused whole, and the host keeps the last view with an error and Retry. A tool window cannot bind settings, and a settings region cannot show a tree. A tool row with `choose` in a settings region is the tool's [picker](../../contract/v1/README.md#tool-rows-and-pickers). All official SDKs declare a view function with `view(id, handler)` (`View(id, handler)` in Go) ([Node.js](../../sdk/node/README.md#plugin-views), [Rust](../../sdk/rust/README.md#plugin-views), [Go](../../sdk/go/README.md#plugin-views), [Java](../../sdk/java/README.md#plugin-views)).
- **Commands without a window**: require `backend` (in `requires`), `ui.contribute`, and `backend.launch`, plus the `onCommand:<command-id>` activation event. `commands/didRun` is an event; it does not show that the command's business action succeeded.
- Every ID starts with the plugin ID and a dot. Titles are at most 256 bytes and window text at most 65536 bytes; text is shown literally and never evaluated as HTML or script.

### Contract sections

| Section | Content |
| --- | --- |
| [Host-owned workbench UI](../../contract/v1/README.md#host-owned-workbench-ui) | Tool windows, commands, IDs, limits, and what the host owns |
| [Web content](../../contract/v1/README.md#web-content) | Packaged pages, bridge, state, and lifecycle |
| [Process views](../../contract/v1/README.md#process-views) · [Application windows](../../contract/v1/README.md#application-windows) | How a `processView` is declared, opened, kept and closed, and `ui.windows` |
| [Headers and badges](../../contract/v1/README.md#workspace-actions-and-live-plugin-settings) | A `processView` tool window can draw its title row with `header: "plugin"`. `window/setViewBadge` toggles a dot on an owned tool-window button or existing editor tab |
| [Showing a window](../../contract/v1/README.md#showing-a-window) | A backend opens its own tool window or application window with `window/showView` |
| [Plugin views](../../contract/v1/README.md#plugin-views) | Events, results and patches, host controls, canvas, budgets, lifecycle and failure |
| [Settings regions](../../contract/v1/README.md#settings-regions) | Plugin views and search keywords on settings pages (`settingRegions`); see [Settings](settings.md) |
| [Backend-only commands](../../contract/v1/README.md#backend-only-commands) | Commands without a tool window, and `commands/didRun` |
| [Staged changes and commit actions](../../contract/v1/README.md#staged-changes-and-commit-actions) | How `ui.commitActions` are declared, called and answered, and `git/stagedChanges` |
| [Custom editors](../../contract/v1/README.md#custom-editors) | How `ui.customEditors` are declared, matched and chosen, who owns the document, and `documents/watch` |
| [File menus](../../contract/v1/README.md#file-menus) | How `ui.fileMenus` are declared, added or shown instead, and called |
| [UI icons](../../contract/v1/README.md#ui-icons) | Host icon IDs (such as `{"host": "database"}`) and packaged SVG/PNG |
| [Public document, file and window methods](../../contract/v1/README.md#public-document-file-and-window-methods) | Backend messages `window/showInformation`, `showWarning`, `showError` |
| [Existing community store](../../contract/v1/README.md#existing-community-store) | Steps for adding a host-rendered view to an existing community package |

### Examples and cases

| File | Content |
| --- | --- |
| [`manifest/hello-lithe.plugin.json`](../../contract/v1/fixtures/manifest/hello-lithe.plugin.json) | `ui` 0: one text window and the command that opens it |
| [`ui/web-panel.plugin.json`](../../contract/v1/fixtures/ui/web-panel.plugin.json) | Two web windows and a command |
| [`ui/native-panel.plugin.json`](../../contract/v1/fixtures/ui/native-panel.plugin.json) · [`ui/native-settings.plugin.json`](../../contract/v1/fixtures/ui/native-settings.plugin.json) · [`ui/native-dependencies.plugin.json`](../../contract/v1/fixtures/ui/native-dependencies.plugin.json) | `nativeUI` 0: `nativeView`, the last one with `dependencies` |
| [`ui/view-panel.plugin.json`](../../contract/v1/fixtures/ui/view-panel.plugin.json) | Plugin views in a tool window and a settings region |
| [`ui/process-view.plugin.json`](../../contract/v1/fixtures/ui/process-view.plugin.json) | Process views in a tool window and in an application window, and the command that opens the latter |
| [`ui/commit-actions.plugin.json`](../../contract/v1/fixtures/ui/commit-actions.plugin.json), [`ui/commit-action-results.json`](../../contract/v1/fixtures/ui/commit-action-results.json) | Two buttons beside the commit message, and accepted and refused function results |
| [`ui/custom-editor.plugin.json`](../../contract/v1/fixtures/ui/custom-editor.plugin.json) | An editor for files |
| [`ui/file-menu.plugin.json`](../../contract/v1/fixtures/ui/file-menu.plugin.json) | Context menu entries of files: added, replacing, and a submenu |
| [`ui/view-results.json`](../../contract/v1/fixtures/ui/view-results.json) | Accepted and refused `plugins.ui.applyResult` cases: whole views, patches, canvas colors, surface rules |
| [`backend/backend.plugin.json`](../../contract/v1/fixtures/backend/backend.plugin.json) | A web window calling `backend` 0 |
| [`backend/command-backend.plugin.json`](../../contract/v1/fixtures/backend/command-backend.plugin.json) | A backend command without a window |
| [`plugin-ui.schema.json`](../../contract/v1/plugin-ui.schema.json) | JSON Schema for view function results |

Manifest-level UI rejections are in [`manifest/invalid-manifests.json`](../../contract/v1/fixtures/manifest/invalid-manifests.json); refused view results are in `ui/view-results.json`.

### Related guides

- [Plugin backend: workspace contexts and host services](../../guides/plugin-backend-workspace.md)
