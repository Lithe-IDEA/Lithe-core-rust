# 插件 API 总表（API-01–45） / Plugin API catalog (API-01–45)

[中文](#中文) · [English](#english)

## 中文

Lithe 的插件公共 API 按 [API 实施计划](https://github.com/1lck/Lithe-IDEA/blob/main/docs/development/macos-plugin-api-plan.md)统一编号为 API-01 到 API-45。本页列出每个编号**现在能用什么**、**还没有什么**，并把能用的部分链接到契约章节和功能页。参数、返回值、错误码以 [`contract/v1/README.md`](../contract/v1/README.md) 为准；版本号见[能力与协议版本对照](capabilities-and-versions.md)。内容以本仓库 `main` 上的契约和 Core 源码为准。

读这张表前先知道三件事：

- **本页描述契约，不描述某个宿主。** 所有 `lithe/host/*` 方法由 Rust Core 校验、宿主执行。当前的宿主是 Lithe 桌面端：它声明了哪些能力、哪些部分尚未呈现，见[版本对照页](capabilities-and-versions.md#能力版本requires)。包含 API-06–08 Core 与桌面改动的构建在窗口附着后提供本地工作区的 `workspace/readDirectory`、`stat`、`readFile`、`watch`、`findFiles`、`findText`；旧构建不会因此获得能力。新增工作流方法需要包含本次 Core 和桌面接线的构建；旧宿主不因此获得新能力。
- **运行时以 `getCapabilities` 为准。** 某个方法出现在本表，不代表当前宿主一定提供；后端调用前先查 `lithe/host/getCapabilities` 返回的 `services`。
- **计划中的条目没有可用方法名。** 第二张表只描述要做的能力，不列候选方法名；在契约正式写入之前，不要按猜测的名字调用。

状态含义：

| 状态 | 含义 |
| --- | --- |
| 已公开 | 方法已进入 Core 白名单，契约已定义，插件按权限可以调用；宿主是否注册见上面的说明 |
| 既有能力 | 在这次编号之前就已存在的契约能力，继续可用 |
| 部分完成 | 一部分已经可用，表中写明缺口 |
| 进行中 | 正在实现，尚不可用 |
| 未做 | 尚未开放；不代表 IDE 内部没有相关功能 |

### 现在能用的 API

| ID | 名称 | 状态 | 现在能用 | 尚未提供 | 功能页 |
| --- | --- | --- | --- | --- | --- |
| API-01 | 能力发现、激活与订阅 | 已公开 | [`getCapabilities`](../contract/v1/README.md#workspace-contexts-and-capability-discovery)、`backend` 的 `onWorkspaceOpen` 激活、`subscriptions/dispose` | 新安装的后端仍需重启后才能启动 | [插件后端](domains/backend.md) |
| API-02 | 命令 | 部分完成 | [`ui` 不打开工具窗口的命令](../contract/v1/README.md#backend-only-commands)和 `commands/didRun` 通知 | 运行期动态注册命令、带返回结果的执行 | [界面](domains/ui.md) |
| API-03 | 菜单、快捷键、上下文键、状态栏 | 部分完成 | 已有的命令放置位置（`ui.commands`）、[新建菜单](../contract/v1/README.md#new-files-and-directories)、[文件的右键菜单 `ui.fileMenus`](../contract/v1/README.md#file-menus)；`statusBar/setItem`、`removeItem` | 其他位置的菜单、快捷键贡献、上下文键 | [界面](domains/ui.md) |
| API-04 | 工作区与文档事件 | 部分完成 | `workspace/didChangeContexts`、`workspace/watch` 的文件事件、[`documents/watch`](../contract/v1/README.md#custom-editors) 的文档变化事件 | 选区、活动编辑器的变化事件 | [插件后端](domains/backend.md) |
| API-05 | 工作区上下文 | 已公开 | [`workspace/requestTrust`, `workspace/openFolder`](../contract/v1/README.md#workspace-actions-and-live-plugin-settings)；[`workspace/listContexts`、`getContext`、`getFolders`、`retain`](../contract/v1/README.md#workspace-contexts-and-capability-discovery)，带 `contextID`/`generation` 与 `rootID`；[`recentProjects.list`、`edit`、`setCapacity`](domains/recent-projects.md) 读取与管理最近项目列表及保留上限 | — | [插件后端](domains/backend.md)、[最近项目导入](domains/recent-projects.md) |
| API-06 | 文件读取 | 已公开 | [`workspace/readDirectory`、`stat`、`readFile`](../contract/v1/README.md#public-document-file-and-window-methods)；每次最多读 128 KiB；Core 执行有界分页和逐段拒绝链接的磁盘读取 | 远程工作区不支持；桌面端需包含 API-06 Core 与桌面改动的构建，Windows 原生行为待验收 | [插件后端](domains/backend.md) |
| API-07 | 文件监听 | 已公开 | `workspace/watch` 加 `subscriptions/notify`、`dispose`；上下文或会话结束时回收，溢出时要求重扫 | 远程工作区不支持；需包含 API-07 Core 与桌面改动的构建，macOS 原生事件已验证，Windows 原生验证未执行 | [插件后端](domains/backend.md) |
| API-08 | 搜索 | 部分完成 | `workspace/findFiles`、`findText`（分页、可取消）与 [`workspace/registerSearchProvider`](../contract/v1/README.md#custom-search-providers-workspaceregistersearchprovider-api-08)（注册自定义 Search Everywhere 搜索提供者，支持 `file` 与同插件 `function` 目标，由 Core 统一校验与排序） | 磁盘搜索不含未保存的修改、匹配精确范围目前是 `null`；自定义搜索提供者暂仅支持本地工作区 | [插件后端](domains/backend.md) |
| API-09 | 文档与选区读取 | 已公开 | `documents/list`、`documents/getSnapshot`、`editor/getActive`、`editor/getSelections`，包含未保存状态、版本、编码、换行符 | — | [编辑器](domains/editor.md) |
| API-10 | 版本化编辑 | 已公开 | `editor/applyEdits`、`replaceSelections`、`insertText`；校验版本，拒绝输入法组字中和只读文档，一批编辑是一次撤销 | — | [编辑器](domains/editor.md) |
| API-11 | 保存与文件变更 | 已公开 | [`documents/save`、`saveAs`、`close`](../contract/v1/README.md#saving-documents-and-changing-files)（权限 `documents.save`）和 `workspace/create`、`rename`、`copy`、`trash`（权限 `workspace.files.write`）；经文档所有者保存，关闭前先保存，从不覆盖、不丢弃修改、不永久删除，删除只移到系统废纸篓；需要用户选择时直接拒绝，不弹询问 | 一次保存全部文档、永久删除；保存前事件见 API-43 | [编辑器](domains/editor.md)、[插件后端](domains/backend.md) |
| API-12 | 多文件编辑、虚拟文档、diff | 部分完成 | [`editor/showWorkspaceChanges`](../contract/v1/README.md#workspace-actions-and-live-plugin-settings)；[内容提供者 `documents/registerContentProvider`](../contract/v1/README.md#content-providers)：把一个 URI scheme 绑定到后端函数，打开该 scheme 的文档时宿主取只读内容（≤1 MiB，每个工作区窗口每个 scheme 一个） ；`editor/showDiff` 对比有界只读内联文本 | 跨文件编辑 | [编辑器](domains/editor.md) |
| API-13 | 原生视图数据源 | 部分完成 | [原生参与者选择](../contract/v1/README.md#native-agent-picker)（需 `agentPicker`）、[单次授权的有界交接](../contract/v1/README.md#bounded-agent-relays)、[Agent 草稿和回复](../contract/v1/README.md#user-directed-agent-drafts)（工具窗口按宿主声明启用）、 [`header`, `window/setViewBadge`](../contract/v1/README.md#workspace-actions-and-live-plugin-settings)；[原生库视图](../contract/v1/README.md#native-library-views)（`nativeUI` 0，后端可选，含终端提供者）；[插件视图](../contract/v1/README.md#plugin-views)：工具窗口和[设置区域](../contract/v1/README.md#settings-regions)里，后端视图函数（经 `lithe/function/invoke` 按事件调用）返回界面树（宿主控件、树、显示插件工具解析结果的工具行）和画布节点，或按节点 ID 的补丁；Core 命令 `plugins.ui.applyResult` 按预算和界面规则校验每个结果，宿主用原生控件绘制；`views/refresh`、`views/notify`、懒加载分支和游标分页；[插件进程画的视图 `processView`](../contract/v1/README.md#process-views)、[独立窗口 `ui.windows`](../contract/v1/README.md#application-windows) 和打开它们的 `window/showView` | 更细粒度的按父节点分页 | [界面](domains/ui.md) |
| API-14 | 网页消息 | 部分完成 | [包内网页](../contract/v1/README.md#web-content)的桥接、状态和生命周期。`ui.themeChanged` 同步本页可用的主题变量 | 通用的页面双向消息 | [界面](domains/ui.md) |
| API-15 | 打开与定位 | 部分完成 | `editor/open`、`editor/reveal`，返回 `documentID` 和版本 | 传入范围时只把光标放到起点；不能替换预览标签 | [编辑器](domains/editor.md) |
| API-16 | HTML 预览与外部浏览器 | 已公开 | `preview/openMarkdown`、`preview/openHTML`（资源或内联文本，`editorAndPreview` 或 `previewOnly`）、`browser/openExternal`（HTTP(S) 地址或已保存的 HTML） | 需要包含本次 Core 与桌面接线的构建；HTML 需要原生 WebView | [编辑器](domains/editor.md) |
| API-17 | 消息、选择、输入 | 部分完成 | `window/showInformation`、`showWarning`、`showError`，带按钮和取消；`window/showQuickPick`、`showInputBox` | 经授权的文件句柄 | [界面](domains/ui.md) |
| API-18 | 剪贴板、文件管理器 | 已公开 | `clipboard/readText`、`writeText`、`workspace/reveal` | 需原生桌面适配器 | [工作流](../guides/plugin-workflows.md) |
| API-19 | 设置 | 部分完成 | [`window/openSettings`, `settings/watch`, `settings/didChange`](../contract/v1/README.md#workspace-actions-and-live-plugin-settings)；设置区域可选 [`nativeView`](../contract/v1/README.md#native-library-views)；[声明式设置 `settings`](../contract/v1/README.md#plugin-settings)；[设置区域 `settingRegions`](../contract/v1/README.md#settings-regions)：在语言、构建系统、编译器页或插件自己的设置标签上放搜索关键词和插件视图，设置搜索按关键词找到页面 | 查看来源和修改设置 | [设置](domains/settings.md) |
| API-20 | 存储 | 部分完成 | 插件级 `${stateDir}`、后端和工作区的可写目录（`stateDirectory`）、网页状态；语言服务器按工作区的状态目录，按声明的 [`state.retention`](../contract/v1/README.md#plugin-owned-sessions) 由宿主在后台回收（Core 决定） | 统一的键值存储、配额；用户可见的状态重置入口 | [插件后端](domains/backend.md) |
| API-21 | 凭据 | 既有能力 | [`credentials/get`、`set`、`delete`](../contract/v1/README.md#host-services)，按插件隔离 | — | [插件后端](domains/backend.md) |
| API-22 | 输出、日志、进度 | 部分完成 | [插件函数的进度和取消](../contract/v1/README.md#progress)；面向开发者的[结构化诊断日志 `litheLogging`](../contract/v1/README.md#structured-plugin-diagnostics)；[`languageServer/setStatus`](../contract/v1/README.md#language-server-host-methods) 在宿主状态界面显示插件自己的语言服务器准备状态（只有消息和百分比，没有 actions）；[`outputLinkMatchers`](../contract/v1/README.md#output-link-matchers)：插件声明的匹配器让 Run 与测试控制台的输出出现链接；`output/create / append / clear / show / dispose`、`progress/create / report / end` | 结构化输出附件 | [插件后端](domains/backend.md) |
| API-23 | 工具链与受管进程 | 部分完成 | [进程启动](../contract/v1/README.md#process-start)、运行时解析、[共享可执行文件候选](../contract/v1/README.md#executable-resolution)、工具定义、工具链提供者（`toolchainProviders`）；[按工具定义 ID 引用运行时](../contract/v1/README.md#tool-references)（清单 `requiresTools`）；后端发起的[`run/start`、`run/stop` 和 `run/didExit` 通知](../contract/v1/README.md#run-and-debug-sessions)，由宿主拥有 Run 会话（权限 `run.start`；工具解析不到可执行文件时返回 `plugin.host.toolUnresolved`）；[安装缺失的命令](../contract/v1/README.md#command-installers)（`commandInstallers`，权限 `commands.install`；版本 1 支持 `buildProvider: true` 和[下载安装](../contract/v1/README.md#download-installers)）；[受管运行时](../contract/v1/README.md#managed-runtimes)（`managedRuntimes`，权限 `runtimes.install`，Core 计划与应答校验，[可选版本下载](../contract/v1/README.md#optional-tool-downloads)，无新增宿主 RPC） | 后端可调用的通用工具链和进程服务；保存固定（pin）、`toolchainConsumers`；Lithe 桌面端未声明 `commandInstallers` 1（下载安装） | [工具链](domains/toolchains.md) |
| API-24 | 终端 | 部分完成 | [原生终端提供者](../contract/v1/README.md#native-terminal-providers) `ui.terminalProviders`、`terminal.provide`（Core 声明与准入）；[插件自有原生终端](../contract/v1/README.md#plugin-owned-native-terminals) `terminal/create`、`show`、`close`、`reopen`、`dispose`、`onExit`（本机工作区） | 向终端发送文本、读取终端输出 | [插件后端](domains/backend.md) |
| API-25 | 语言、语法、LSP | 部分完成 | [语言](../contract/v1/README.md#languages)与[语言服务器](../contract/v1/README.md#language-servers)；[`languages` 的包内 TextMate 语法和编辑器配置](../contract/v1/README.md#grammars-and-editor-configuration)及[无后缀文件首行关联](../contract/v1/README.md#first-line-matching)；[编辑器语言功能 Provider `editor/registerProviders`](../contract/v1/README.md#editor-language-feature-providers)，把 `definition`、`hover`、`completion`、`codeLens`、`foldingRange`、`semanticTokens`、`colorDecorations`、`documentLink` 这 8 种类型绑定到普通插件函数；`colorDecorations` 通过颜色 legend 提供可与语义标记叠加的 UTF-16 颜色范围，语言服务器优先、插件结果只补充；插件自有的语言服务器会话：[`languageServers` 的会话声明](../contract/v1/README.md#plugin-owned-sessions)给出后端可用的请求、命令、转发通知，[`languageServer/request`、`notify`、`setStatus`](../contract/v1/README.md#language-server-host-methods) 与 `languageServer/didChangeState`、`languageServer/didReceiveNotification` 两个通知，会话策略由 Core 执行；[`launch.kind: "backend"`](../contract/v1/README.md#backend-resolved-launch) 由插件后端决定启动方式 | 符号、格式化、重命名、Code Action、签名帮助、内联提示、运行期传入 JSON 动态注册高亮；远程工作区中由后端决定启动方式的服务器 | [语言](domains/languages.md)、[编辑器](domains/editor.md) |
| API-27 | 编辑器动作、主题、装饰 | 已完成 | [主题和颜色清单声明](../contract/v1/README.md#theme-contributions)，[运行时主题 `themes/register`](../contract/v1/README.md#runtime-themes)；[代码片段 `contributes.snippets`](../contract/v1/README.md#snippet-contributions)；[独立编辑器动作 `editor/registerActions`](../contract/v1/README.md#independent-editor-actions)，绑定普通函数和文件范围，不依赖 LSP、构建或运行；支持行首多图标、至多 4 个 `alternatives`、点击结果的 `reveal`；[`editor/registerProviders`](../contract/v1/README.md#editor-language-feature-providers) 的 `colorDecorations` 给文本范围提供明暗前景色，`lineDecorations` 给整行提供背景色和行号栏竖条 | — | [编辑器](domains/editor.md) |
| API-29 | 构建、任务、测试、运行准备 | 部分完成 | [独立应用程序](../contract/v1/README.md#workspace-applications)、[`run.editor`](../contract/v1/README.md#provider-run-editor)、[`buildSystems`](../contract/v1/README.md#build-systems)、[`buildProviders`](../contract/v1/README.md#build-providers)、[`buildModelInputs`](../contract/v1/README.md#optional-read-only-model-inputs)、[`runConfigurationTypes`](../contract/v1/README.md#run-configuration-types)、[`beforeLaunchTasks`](../contract/v1/README.md#before-launch-tasks) | 开发指南还不完整；`runConfigurationTypes` 自 [1lck/Lithe-IDEA#2148](https://github.com/1lck/Lithe-IDEA/pull/2148) 起声明，构建系统类型写了 `debug` 就能调试；`beforeLaunchTasks` 自 [1lck/Lithe-IDEA#2169](https://github.com/1lck/Lithe-IDEA/pull/2169) 起声明 | [声明式构建](domains/build-systems.md)、[构建提供者](domains/build-providers.md) |
| API-30 | 调试适配器 | 部分完成 | [`debugAdapters`](../contract/v1/README.md#debug-adapters) 与宿主的 DAP 会话；[`features`、`defaults`](../contract/v1/README.md#adapter-features-and-defaults)（热代码替换、步进过滤器）；后端发起的 [`debug/start`](../contract/v1/README.md#run-and-debug-sessions)（权限 `debug.start`） | 后端只能在本插件自己声明的适配器上启动会话，不能使用其他插件的适配器 | [调试适配器](domains/debug-adapters.md) |
| API-31 | VCS 提供者 | 既有能力 | [`vcsProviders`](../contract/v1/README.md#vcs-providers) | 不含内置 Git 的公共读取（见 API-42）；Lithe 桌面端未声明 `vcsProviders` | [VCS](domains/vcs.md) |
| API-33 | 项目生成器 | 既有能力 | [`projectGenerators`](../contract/v1/README.md#project-generators)、[文件与目录模板](../contract/v1/README.md#new-files-and-directories) | — | [项目生成器](domains/project-generators.md) |
| API-35 | 插件间调用与依赖 | 部分完成 | 第一阶段：[`pluginFunctions`](../contract/v1/README.md#cross-plugin-calls)（清单 `exports`、`calls` 声明，不授予清单权限）与 [`functions/providers`、`functions/invoke`](../contract/v1/README.md#discovery-and-invocation)：经 Core 中转，调用另一个已启用插件导出的函数；信任不传递，不是安装依赖；远程工作区的上下文同样中转。运行依赖：清单 [`pluginExtensions`](../contract/v1/README.md#extension-points) 声明扩展点和对它的扩展，依赖的插件没装、停用或版本不对时本插件不运行，并说明依赖哪个插件。插件间通道：[`channels/*`](../contract/v1/README.md#plugin-channels)，扩展点两侧的后端经 Core 建立长连接，双向按序传文本，对方后端没运行时由宿主启动 | 依赖与导出的安装闭包、版本求解、远程 Provider；桌面端尚未声明 `pluginExtensions`；在只于启动时注册后端插件的宿主上，新安装或更新的后端插件要重启 Lithe 后才会出现在 `providers` 里（见 [Hot activation](../contract/v1/README.md#hot-activation)） | [插件后端](domains/backend.md) |
| API-37 | 环境信息与语言包 | 部分完成 | `getCapabilities` 返回协议版本、可用方法、限制和后端运行位置（`backendAuthority`）；语言服务器、构建提供者、VCS 和插件后端在启动时通过标准 LSP `initialize.locale` 传入当前界面语言标签（未设置时省略），语言切换对新建会话生效、不重启运行中会话；插件设置文字的[包内翻译 `l10n/<语言>.json`](../contract/v1/README.md#translations)，按界面语言挑选，缺的回退到清单原文；翻译可为设置区域追加其他语言的搜索关键词；插件视图事件带界面语言，后端按它返回文字 | 设置以外插件文字的翻译、环境信息、语言和主题变化事件 | [插件后端](domains/backend.md)、[设置](domains/settings.md) |
| API-38 | 受管网络 | 部分完成 | `network/request`：可取消、有界 HTTP(S)；`network/download`：把响应写成文件，带进度、大小上限和 SHA-256 校验 | 身份验证会话 | [工作流](../guides/plugin-workflows.md) |
| API-40 | 工作区 authority | 部分完成 | [工作区上下文](../contract/v1/README.md#workspace-contexts-and-capability-discovery)带 `local` 或 `remote`，远程的另带远端主机的 `platform`（`os`、`arch`）；`workspace/getHostPaths` 单独给出根目录在远端主机上的路径；文件和编辑器方法对远程上下文明确返回 `plugin.host.authorityUnsupported`；远程专用的失败码 `remoteDisconnected`、`platformUnavailable` | 远程执行（进程、语言服务器、调试器在远端主机上运行）、贡献的运行位置 `placement` | [插件后端](domains/backend.md)、[远程工作区](../guides/plugin-backend-remote-workspaces.md) |
| API-41 | 激活事件与启动预算 | 部分完成 | [`onWorkspaceOpen`](../contract/v1/README.md#permissions-and-activation)、`onCommand`、[`onBuildSystem`](../contract/v1/README.md#permissions-and-activation)（工作区检测到该构建系统时按需启动后端）、后台两路并发启动、`initialize` 超时、有界通知队列 | 按其他工作区内容（如文件模式）匹配激活、全局冷启动预算 | [插件后端](domains/backend.md) |
| API-42 | 内置 Git 只读快照 | 部分完成 | [`git/stagedChanges`](../contract/v1/README.md#staged-changes-and-commit-actions)：下一次提交包含的文件和有上限的差异，附带一个代表当前状态的 token；[`ui.commitActions`](../contract/v1/README.md#staged-changes-and-commit-actions)：提交说明旁边的按钮，由后端函数返回要填入的说明；[`git/repositories`](../contract/v1/README.md#repositories-and-worktrees)：工作区所在的仓库、当前分支和工作树 | 工作区的文件状态、历史和变化事件 | [界面](domains/ui.md) |
| API-45 | Agent | 部分完成 | [`agents`](../contract/v1/README.md#agents) 声明用户自己安装的 Agent CLI，支持[独立模型目录 `targets.modelCatalog` 与 Lithe 列表 `provider.models`](../contract/v1/README.md#global-models)：[原生会话](../contract/v1/README.md#native-sessions)（Core 启动和回收 CLI，后端用 `agents/write`、`agents/report` 翻译 CLI 自己的协议）、终端形式、更新命令；用户逐个 Agent 同意后，Core 读取声明目录里的[会话记录](../contract/v1/README.md#session-records)，后端可用 `sessionSources[].convert` 将原始输入转为 JSON Lines 快照再解析（可选 [`paged`](../contract/v1/README.md#paged-conversion) 分页），Core 缓存、搜索和统计。宿主可用 `agentSessions.stats` 一次读取用量总计、分组和时间序列；`agents/usage` 汇总用量与额度，不含对话正文、标题、会话 ID 和目录；声明了 [`configuration`](../contract/v1/README.md#agent-configuration) 的 Agent 由宿主的资源库统一管理指令、技能、MCP 服务器、Hooks、子代理、斜杠命令、规则和环境变量，Core 只在用户操作时写进 CLI 自己的配置；`agentLibrary.read` 可选按文字、某个 Agent 是否已有、名称或已启用 Agent 数筛选排序（`agents` 0 内的补充）；再声明 [`configuration.providers`](../contract/v1/README.md#models-and-providers) 的 Agent 由宿主显示当前模型、模型供应商、配置档和登录账号标签，并按插件声明的操作经暂存副本修改（`agents` 0 内的补充），密钥只写不读（读取只报 `keySet`），请求头和查询参数只报名字，端点不得带用户信息、查询或片段，插件不读凭据文件和钥匙串；配置里只能放一个自定义端点的 CLI 由 Lithe 保存供应商列表（`listKeptBy: "lithe"`，密钥由插件存进自己的凭据），资源库和供应商的修改替换文件前都先备份（同一个文件只存一份原样，`agentLibrary.read` 与 `agentProviders.read` 带同一个 `backup`），`agentProviders.restore` 由用户恢复任何已授权 Agent 的原样（`agents` 0 内的补充）；[指令文件](../contract/v1/README.md#instruction-files)里 Core 只写自己标记的一块、块外用户文字不动，资源库有多套指令、各有开关和 Agent 列表，`agentLibrary.save` 保存后给每个跟随的 Agent 同步并逐个回答结果（不覆盖用户改过的块），`agentLibrary.apply` 的 `import` 把块外用户文字并入资源库，恢复放回指令文件时该 Agent 不再跟随（`agents` 0 内的补充）；已记录的会话可按插件声明的 `terminal.resumeArguments` 生成恢复命令（`agentSessions.resume`，转义后可复制，在终端继续需 `agents.run`）、导出为有大小上限、文字由宿主按界面语言传入的 Markdown（`agentSessions.export`）、按插件 `scan` 报告的线程列出子代理及其调用和用量（`agentSessions.subagents`），列表分组标出根目录、临时目录和隐藏文件夹（`category`），搜索命中可带片段和命中区间（`snippets`），这些操作对会话文件只读（`agents` 0 内的补充）；请求列表（`agentSessions.calls`）的行带文件的 `readBytes`、`generation`，可用 `agentSessions.page` 在会话里定位到这次调用，插件 `scan` 按 `promptRanges` 报告开启这一轮的提示范围后，带 `previews` 的请求给行加上提示摘要 `promptPreview`，Core 只存范围、不存正文（`agents` 0 内的补充）；插件可在 `providers` 快照里[列出模型](../contract/v1/README.md#listed-models)及其推理强度、速度档和上下文窗口，Core 检查选择在清单里、组合是插件允许的，换模型而没给推理强度或速度时，把新模型不支持的当前值换成新模型的默认值并在回答里列出（`replaced`），用户在 Lithe 选择器里显示或隐藏模型的开关由 Core 记住（`agentProviders.showModels`），插件声明 `setModelMenu` 时 CLI 自己的模型菜单跟着变，开关和选择可整组读出、写回（`agentProviders.readModelSettings`、`agentProviders.applyModelSettings`）（`agents` 0 内的补充）；插件用 `configuration.mcpServers` 声明 CLI 支持的 MCP 连接方式和能保存的字段，资源库的 [MCP 服务器](../contract/v1/README.md#mcp-servers)多了环境变量和请求头（值存在仅所有者可读写的 `library.json`，只写不读，不进回答、拒绝和日志）、备注、开关、禁用的工具、超时和图标，Core 只写 Agent 能保存的字段，放不进去时在 `stateDetails` 给出原因；`agentLibrary.apply` 的服务器 `import` 连同值从 Agent 导入，`agentLibrary.parseServers` 解析粘贴的 JSON，`agentLibrary.read` 带资源库目录和只在 Agent 里的条目分组 `found`（`agents` 0 内的补充）；声明了 [`latestVersion`](../contract/v1/README.md#cli-versions-and-installation) 的 Agent 由插件后端查 CLI 的最新版本，宿主用 `agents.cliVersions` 读取（用户打开 Agent 页时回答满 6 小时才问，或用户点检查），Core 只在内存里按安装保存、按语义化版本比较，并列出“全部更新”要在终端逐个运行的更新命令；`agents.catalog` 给出安装区 `install`（提供该工具的命令安装器 ID 和插件声明的安装说明页）（`agents` 0 内的补充）；用户可把每个 Agent 的模型和资源库开关保存为[方案](../contract/v1/README.md#plans)，只存插件声明、用户设过的值，不存文字和像密钥的值，预览按 Agent 分组的差异后一步应用，逐项回答结果、部分失败如实报告，Core 判断哪个方案与当前一致（`agentPlans.*`，`agents` 0 内的补充）；插件可在快照里列出[供应商预设](../contract/v1/README.md#provider-presets)供用户添加（插件不列就没有，Core 不内置名单和地址），声明 `editsHeaders` 后供应商的[请求头](../contract/v1/README.md#request-headers)可随添加和修改保存（值只写不读），声明 `probe` 后用户点击时由插件后端[联网探测](../contract/v1/README.md#probes)：获取模型列表（`agentProviders.fetchModels`）或测试连接（`agentProviders.testConnection`），Core 自己不联网，只检查请求、限定时间和回答大小，回答只有封闭的结果类别、状态码和耗时（`agents` 0 内的补充）；插件可在调用上报告账号 `account`、用途 `purpose`、是否取消 `cancelled` 和工具调用次数 `toolUses`，`agentSessions.stats` 可按账号和用途分组筛选，并给出按会话的分位数统计（p50、p90、p99）、最贵的会话和每小时或每天的消息数，`agentSessions.calls` 每行带上下文占用和定位用的 `generation`、`size`；Agent 声明 [`usage`](../contract/v1/README.md#usage-features) 说明插件实现了哪些用量功能：用户要求时读取额度（`agentUsage.refreshRateLimits`）、给出汇率（`agentUsage.refreshExchangeRates`、`agentUsage.setCurrency`）、用户自定义模型价格（`agentUsage.setPrice`）和额度提醒（`agentUsage.setAlert`），没声明的功能以 `agentUsage.notDeclared` 拒绝，Core 不为这些功能联网；Core 在平台数据目录里保存额度历史（`agentUsage.rateLimitHistory`）（`agents` 0 内的补充）；资源库的[技能](../contract/v1/README.md#library-skills)可以新建（`agentLibrary.createSkill`，生成带 `name`、`description` 的 front matter）、整份读写 `SKILL.md`（`agentLibrary.readSkill`、`agentLibrary.writeSkill`，带 `revision`、有大小上限、校验 front matter，写前备份，技能里其他文件只列名字和大小），从本机文件夹安装时用不跟随链接的句柄拷贝、拒绝特殊文件并在仅所有者可读写的 `sources.json` 记下来源，之后可检查来源是否变化（`agentLibrary.checkSkillSources`）并从来源重新安装（`agentLibrary.reinstallSkill`，换下的目录留作备份）；技能的操作都不联网（`agents` 0 内的补充）；资源库的 [Hooks](../contract/v1/README.md#hooks) 可以有只留在资源库里的名称和描述，可以用通用事件（`turn-end`、`after-tool`、`before-tool`、`prompt-submit`、`session-start` 及各自的匹配器）书写，插件用 `configuration.hooks` 声明 CLI 的叫法，Core 写入时换成 CLI 的事件名和匹配器、读回时还原并按通用事件归组，放不进某个 Agent 时逐个给出原因码，`agentLibrary.apply` 可按 `id` 移除（`agents` 0 内的补充）；资源库的[子代理、斜杠命令和规则](../contract/v1/README.md#subagents-commands-and-rules)每项是一份文档，插件用 `configuration.subagents`、`commands`、`rules` 声明 CLI 的目录、文件扩展名和能保存的字段，Core 列目录、按写入记录判断状态，插件的 `read` 和 `edit` 负责 CLI 的文件格式；[环境变量](../contract/v1/README.md#environment-variables)的值存在资源库、只写不读，由插件写进 `targets.environment` 指定的文件；四类都可按 Agent 写入、移除、从 Agent 导入，放不进时给出原因码（`agents` 0 内的补充）；宿主在用户操作时[检查资源库的 MCP 服务器](../contract/v1/README.md#server-checks-and-processes)（`agentLibrary.checkServer`：`stdio` 只在本机启动、检查后结束整个进程树，`http`、`sse` 只查回环地址），回答结果类别和工具列表供编辑 `disabledTools`，标准错误只在请求时回传去掉变量值的摘要；并用各系统自己的接口列出、结束本机运行资源库服务器的进程（`agentLibrary.serverProcesses`、`agentLibrary.endServerProcess`）（`agents` 0 内的补充）；Core 统一处理[输入框触发与引用](../contract/v1/README.md#composer-items-and-prompt-references)：`/`、`$`/`¥`、`@`、CLI 候选或冷启动已启用资源库条目的确定性匹配、字节区间、高亮、插入文字和提示引用（`agents` 0 内的补充） | ACP 客户端（`acp` 只校验、列入审查）、MCP 会话搜索、远程工作区；Lithe 桌面端尚未声明 `agents` | [Agent](domains/agents.md) |

### 计划中的 API

| ID | 名称 | 状态 | 计划提供 |
| --- | --- | --- | --- |
| API-26 | 诊断集合 | 未做 | 后端推送的诊断集合，带文档版本；现有的 LSP 诊断不属于这个 API |
| API-28 | 自定义编辑器 | 部分完成 | [为某类文件提供编辑器 `ui.customEditors`](../contract/v1/README.md#custom-editors)：按文件名或路径匹配，由用户选用；文本、撤销、未保存状态和保存归宿主，改动经 `editor/applyEdits` 写回，经 `documents/watch` 得知变化。[在编辑器标签里打开本插件的工具窗口视图 `editor/openView`](../contract/v1/README.md#editor-views-of-a-plugin-window) | 不能当作文本读取的文件（如二进制文件）的编辑器；`view`、`web` 主体 | [编辑器](domains/editor.md) |
| API-32 | 服务 | 未做 | 通用服务提供者（仍是提案） |
| API-34 | IDE/AI/MCP | 部分完成 | [一次性文本生成 `ai/generate`](../contract/v1/README.md#one-shot-text-generation)：用用户已配置的 AI 供应商生成文本，权限 `ai.generate`，插件拿不到供应商、模型和密钥 | 其余 IDE、AI、MCP 能力与授权 | [AI 文本生成](domains/ai.md) |
| API-36 | WASM | 未做 | WASM/WASI 运行时 |
| API-39 | 身份验证 | 未做 | 身份验证会话和提供者 |
| API-43 | 保存前事件 | 未做 | 保存前事件，以及有时限的保存前编辑 |
| API-44 | Agent 侧贡献 | 未做 | 插件贡献 Skills、Hooks、MCP，并单独审查授权 |

清单、市场、包信任、快捷键导入是安装和打包层面的契约，不在 API-01–45 编号内，见各自的功能页：[清单](domains/manifest.md)、[市场](domains/marketplace.md)、[包信任](domains/package-trust.md)、[快捷键导入](domains/keymap-import.md)。

### 已公开的宿主方法

后端向宿主发送的请求，前缀都是 `lithe/host/`，下表省略前缀。一个 API 编号下可以有多个方法，每个方法单独一行，按 API 编号排列。

- **“API”列是规划编号**，来自 [API 实施计划](https://github.com/1lck/Lithe-IDEA/blob/main/docs/development/macos-plugin-api-plan.md)，和“协议”列的 `litheFunctions` 版本、清单里的能力版本分开记录。同一个 API 的方法可以分几个 PR 陆续加入；向后兼容地新增方法不升协议版本（见契约 [Extending the host services](../contract/v1/README.md#extending-the-host-services)）。每个方法哪天、由哪个 PR 首次加入，见[插件协议更新记录](protocol-changelog.md#宿主方法按-api-编号)。
- **“协议”列**是方法所属的 `litheFunctions` 版本，现在都是 0。除 `getCapabilities`、`subscriptions/dispose`、`workspace/listContexts`、`credentials/*`、`run/stop`、`functions/providers`、`channels/*`、`agents/*` 外，其余方法都要带 `context: {contextID, generation}`；`agents/*` 改用 `session` 指明会话，由 Core 直接回答，不经过宿主。`functions/*` 只对声明了至少一个 `calls` 的后端开放；官方 SDK 都已封装 `functions/providers` 和 `functions/invoke`。`channels/*` 对声明了 `pluginExtensions` 的后端开放，用 `channelID` 指明通道，由 Core 直接回答。
- **“权限”列**：每个权限都要求清单声明 `backend`（`requires.backend` 为 0），否则安装时拒绝。`functions/*` 没有清单权限，由清单 `pluginFunctions` 段的 `calls` 是否声明了该函数决定；`channels/*` 也没有，由两个插件的 `pluginExtensions` 是否在同一扩展点的两侧决定；`tools/resolve` 同样没有，由清单 `requiresTools` 是否列出该工具决定。另有两条前置条件：`debug.start` 还要求已声明的 `debugAdapters` 条目；`languageServer.request` 只在某个语言服务器列出 `requestMethods` 或 `forwardNotifications` 时才能声明。

| API | 方法 | 用途 | 权限 | 协议 |
| --- | --- | --- | --- | --- |
| API-01、API-37 | `getCapabilities` | 查询协商的协议版本、后端运行位置（`backendAuthority`）、当前可用的服务和限制；由 Core 直接回答 | 每个插件会话都有 | 0 |
| API-01 | `subscriptions/dispose` | 取消一个订阅，即 `workspace/watch`、`documents/watch`、`editor/registerActions`、`terminal/onExit` 返回的 `subscriptionID`；未知或已取消的 ID 也返回 `null` | 每个插件会话都有 | 0 |
| API-03 | `statusBar/setItem` | 创建或替换状态项；命令须属于本插件清单 | `statusBar.write` | 0 |
| API-03 | `statusBar/removeItem` | 移除自己的状态项 | `statusBar.write` | 0 |
| API-04 | `documents/watch` | 订阅一个已打开文档的变化：内容、未保存状态、路径等变化时收到最新摘要，关闭时收到 `{closed:true}`；事件经 `subscriptions/notify` 送达，正文用 `documents/getSnapshot` 读取 | `documents.read` | 0 |
| API-05 | `workspace/listContexts` | 列出当前的工作区上下文，带变化序号 `revision` | `workspace.metadata` | 0 |
| API-05 | `workspace/getContext` | 读取一个工作区上下文，`trusted` 表示用户是否信任它 | `workspace.metadata` | 0 |
| API-05 | `workspace/requestTrust` | 请宿主向用户确认信任，插件不能传入决定 | `workspace.requestTrust` | 0 |
| API-05 | `workspace/openFolder` | 由宿主选择或确认另一个文件夹，不继承信任 | `workspace.openFolder` | 0 |
| API-05 | `workspace/getFolders` | 列出上下文的根目录，每个根目录带 `rootID` | `workspace.metadata` | 0 |
| API-05 | `workspace/retain` | 为指定工作区上下文申请保活租约（返回 `subscriptionID`），在工作区保持打开期间阻止宿主因闲置回收后端；经 `subscriptions/dispose`、工作区关闭或会话结束释放，单独方法授权 | `workspace.metadata` | 0 |
| API-05 | `workspace/setDirectoryTypes` | 注册或替换本插件会话在当前上下文提供的自定义目录类型（最多 32 个，`id` 以 `plugin.` 开头） | `workspace.directoryMarks` | 0 |
| API-05 | `workspace/setDirectoryMarks` | 注册或替换本插件会话在当前上下文的动态目录标记与可选配色（最多 500 条），优先级低于用户与项目共享规则、高于 Glob 与 `.gitignore` | `workspace.directoryMarks` | 0 |
| API-05 | `workspace/recentProjects.list` | 读取起始页最近项目列表与当前保留上限；远程项目只返回显示名 `remote.name`，不含连接信息 | `workspace.recentProjects.read` | 0 |
| API-05 | `workspace/recentProjects.edit` | 按操作批量修改列表（upsert/remove/setPinned/setTags），整批原子、可 dryRun 预览；作用于最新列表，不存在的路径忽略 | `workspace.recentProjects.write` | 0 |
| API-05 | `workspace/recentProjects.setCapacity` | 修改未置顶项目保留上限（1–200），可 dryRun 预览；调低立即裁剪未置顶项目，置顶保留 | `workspace.recentProjects.write` | 0 |
| API-06 | `workspace/readDirectory` | 分页列出目录项；执行/校验补充见 [#190](https://github.com/Lithe-IDEA/Lithe-core-rust/pull/190) | `workspace.files.read` | 0 |
| API-06 | `workspace/stat` | 读取文件或目录的类型、大小和修改时间；执行/校验补充见 [#190](https://github.com/Lithe-IDEA/Lithe-core-rust/pull/190) | `workspace.files.read` | 0 |
| API-06 | `workspace/readFile` | 读取磁盘上的文件，返回文本或 base64，超过上限时截断；执行/校验补充见 [#190](https://github.com/Lithe-IDEA/Lithe-core-rust/pull/190) | `workspace.files.read` | 0 |
| API-07 | `workspace/watch` | 监听文件或目录的变化，事件经 `subscriptions/notify` 送达；执行/校验补充见 [#190](https://github.com/Lithe-IDEA/Lithe-core-rust/pull/190) | `workspace.files.watch` | 0 |
| API-08 | `workspace/findFiles` | 在一个根目录下按名称查找文件，分页；执行/校验补充见 [#190](https://github.com/Lithe-IDEA/Lithe-core-rust/pull/190) | `workspace.search` | 0 |
| API-08 | `workspace/findText` | 在磁盘内容中搜索文本，按行返回匹配，分页；执行/校验补充见 [#190](https://github.com/Lithe-IDEA/Lithe-core-rust/pull/190) | `workspace.search` | 0 |
| API-08 | `workspace/registerSearchProvider` | 为本地工作区注册自定义 Search Everywhere 搜索提供者（绑定插件函数，Core 统一校验、去重与排序，支持 `file` 与同插件 `function` 目标），返回 `subscriptionID` | `workspace.searchProviders` | 0 |
| API-09 | `documents/list` | 列出已打开文档的摘要 | `documents.read` | 0 |
| API-09 | `documents/getSnapshot` | 读取文档当前缓冲区的全文，包含未保存的修改；超过 128 KiB 时用 `offset` 分段读取 | `documents.read` | 0 |
| API-09 | `editor/getActive` | 读取前台文本标签的文档摘要，没有时为 `null` | `documents.read` | 0 |
| API-09 | `editor/getSelections` | 读取文档选区和主选区，查询是否支持随编辑保存选区 | `documents.read` | 0 |
| API-10 | `editor/applyEdits` | 校验 `expectedVersion` 后批量编辑，可附带编辑前后的主选区 | `editor.edit` | 0 |
| API-10 | `editor/replaceSelections` | 替换选区的文本：一个替换文本用于全部选区，或每个选区一个 | `editor.edit` | 0 |
| API-10 | `editor/insertText` | 在指定位置插入文本 | `editor.edit` | 0 |
| API-11 | `documents/save` | 保存打开的文档，写入当前全部内容；可带 `expectedVersion`；文件在磁盘上变了时返回 `plugin.host.diskChanged`，不写入 | `documents.save` | 0 |
| API-11 | `documents/saveAs` | 把文档当前内容写到一个不存在的新文件并打开它；目标已存在时返回 `plugin.host.alreadyExists` | `documents.save` | 0 |
| API-11 | `documents/close` | 先保存再关闭文档的标签，从不丢弃修改 | `documents.save` | 0 |
| API-11 | `workspace/create` | 新建文件（可带不超过 128 KiB 的文本）、目录或符号链接，不覆盖已有项 | `workspace.files.write` | 0 |
| API-11 | `workspace/rename` | 重命名或移动文件、目录；先保存其下打开的文档，文档跟着文件走 | `workspace.files.write` | 0 |
| API-11 | `workspace/copy` | 复制文件或目录到一个不存在的目标，符号链接保持为链接 | `workspace.files.write` | 0 |
| API-11 | `workspace/trash` | 先保存并关闭其下打开的文档，再把文件或目录移到系统废纸篓；不永久删除 | `workspace.files.write` | 0 |
| API-12 | `editor/showDiff` | 对比两份只读内联文本 | `editor.open` | 0 |
| API-12 | `editor/showWorkspaceChanges` | 打开整个工作区改动，不返回差异内容 | `editor.open` | 0 |
| API-12 | `documents/registerContentProvider` | 把一个 URI scheme 绑定到后端函数，打开该 scheme 的文档时宿主调用函数取只读内容（≤1 MiB），返回 `subscriptionID`；用 `subscriptions/dispose` 撤销 | `documents.contentProvider` | 0 |
| API-13 | `views/refresh` | 使当前会话拥有的可见视图失效 | `views.refresh` | 0 |
| API-13 | `views/notify` | 向本插件已打开的原生视图按 `topic` 广播有界轻量通知（可选 `payload` ≤4 KiB，省略 `context` 时覆盖全部工作区与设置区域；隐藏页面按 `topic` 合并，最多保留 32 个） | `views.refresh` | 0 |
| API-13 | `window/showView` | 打开或唤到前台本插件的一个窗口：带 `context` 是 `ui.toolWindows` 的条目，不带是 `ui.windows` 的条目，返回 `{shown:true}`；不是本插件声明的 ID 为 `plugin.host.invalidParams` | `window.show` | 0 |
| API-13 | `window/setViewBadge` | 控制本插件工具窗口按钮或编辑器标签的提醒圆点 | `window.show` | 0 |
| API-15 | `editor/open` | 在编辑器中打开文件，没有缓冲区时从磁盘读取；可以前台或后台打开，并定位光标 | `editor.open` | 0 |
| API-15 | `editor/reveal` | 参数和 `editor/open` 相同，但只处理已打开的文件；文件没打开时返回 `plugin.host.notFound`，不会从磁盘打开 | `editor.open` | 0 |
| API-16 | `preview/openMarkdown` | 预览 Markdown 资源（`.md`、`.markdown`、`.mdown`）或只读内联文本 | `preview.open` | 0 |
| API-16 | `preview/openHTML` | 预览 HTML 资源（`.html`、`.htm`、`.xhtml`）的实时缓冲区或只读内联文本；默认 `editorAndPreview` | `preview.open` | 0 |
| API-16 | `browser/openExternal` | 在外部浏览器打开 HTTP(S) 地址或已保存的 HTML 文件；默认 `requireSaved` | `browser.open` | 0 |
| API-17 | `window/showQuickPick` | 选择一个或多个稳定条目 ID | `window.input` | 0 |
| API-17 | `window/showInputBox` | 请求文本或掩码密码输入 | `window.input` | 0 |
| API-17 | `window/showInformation` | 显示信息消息，可以带按钮，返回用户点的按钮序号 | `window.messages` | 0 |
| API-17 | `window/showWarning` | 显示警告消息，用法同 `showInformation` | `window.messages` | 0 |
| API-17 | `window/showError` | 显示错误消息，用法同 `showInformation` | `window.messages` | 0 |
| API-18 | `clipboard/readText` | 读取系统剪贴板文本 | `clipboard.read` | 0 |
| API-18 | `clipboard/writeText` | 写入系统剪贴板文本 | `clipboard.write` | 0 |
| API-18 | `workspace/reveal` | 在文件管理器中显示已保存资源 | `workspace.reveal` | 0 |
| API-19 | `window/openSettings` | 打开设置、插件设置或市场 | `window.openSettings` | 0 |
| API-19 | `settings/watch` | 读取本插件生效值并接收后续快照 | `settings.watch` | 0 |
| API-21 | `credentials/get` | 读取本插件保存的密钥，没有时为 `null` | `credentials.store` | 0 |
| API-21 | `credentials/set` | 保存密钥，最多 16 KiB | `credentials.store` | 0 |
| API-21 | `credentials/delete` | 删除密钥，没有保存过也返回 `null` | `credentials.store` | 0 |
| API-22 | `operations/readOutput` | 按游标或匹配行读取有界输出 | `operations.read` | 0 |
| API-22 | `output/create` | 创建独立输出通道 | `output.write` | 0 |
| API-22 | `output/append` | 追加有界输出文本 | `output.write` | 0 |
| API-22 | `output/clear` | 清空输出通道 | `output.write` | 0 |
| API-22 | `output/show` | 显示输出通道 | `output.write` | 0 |
| API-22 | `output/dispose` | 释放输出通道 | `output.write` | 0 |
| API-22 | `progress/create` | 创建可取消的进度 | `window.progress` | 0 |
| API-22 | `progress/report` | 更新进度消息和百分比 | `window.progress` | 0 |
| API-22 | `progress/end` | 结束进度 | `window.progress` | 0 |
| API-22、API-25 | `languageServer/setStatus` | 在宿主状态界面显示插件自己的语言服务器准备状态（`preparing`、`ready`、`degraded`、`failed`，可带消息和百分比） | `languageServer.request` | 0 |
| API-23 | `tools/resolve` | 查询清单要求的一个工具装在哪里：可执行文件、主目录、版本和需要的环境变量，供后端自己启动它；可以带上下文，用该工作区的选择 | 无清单权限，工具须列在 `requiresTools` 里 | 0 |
| API-23 | `operations/list` | 列出保留的执行记录 | `operations.read` | 0 |
| API-23 | `operations/stop` | 停止指定执行 | `operations.stop` | 0 |
| API-23 | `run/start` | 启动宿主拥有的 Run 会话（Run 窗口条目、控制台、停止按钮）；可执行文件只能是工具定义 ID 或插件包内文件，可带临时文件、输出编码、调试和再次运行，返回 `runID` | `run.start` | 0 |
| API-23 | `run/stop` | 按 `runID` 或 `sessionID` 停止本插件启动的运行或调试会话；不带 `context` | `run.start` | 0 |
| API-24 | `terminal/create` | 经执行确认创建插件自有原生终端，返回 `terminalID` 和 `generation` | `terminal.create` | 0 |
| API-24 | `terminal/show` | 显示并选中本插件的终端 | `terminal.create` | 0 |
| API-24 | `terminal/close` | 结束进程树并关闭标签，按字节预算保留显示历史和启动配置 | `terminal.create` | 0 |
| API-24 | `terminal/reopen` | 经重新确认，用原启动配置创建新进程，`generation` 加 1，并恢复有界的显示历史 | `terminal.create` | 0 |
| API-24 | `terminal/dispose` | 关闭终端，彻底释放句柄、启动配置和历史 | `terminal.create` | 0 |
| API-24 | `terminal/onExit` | 订阅终端每个 `generation` 的退出结果 | `terminal.create` | 0 |
| API-25 | `editor/registerProviders` | 注册编辑器语言功能 Provider：把 `definition`、`hover`、`completion`、`codeLens`、`foldingRange`、`semanticTokens`、`colorDecorations`、`lineDecorations`、`documentLink` 绑定到后端的普通函数和文件范围（`selector`）；颜色范围用单独的明暗色 legend，跨来源按稳定 sourceId 字典序合并，返回 `subscriptionID`；语言服务器优先，插件结果只补充 | `editor.providers`（同时需要 `documents.read`） | 0 |
| API-25 | `diagnostics/read` | 读取已发布的工作区诊断，或按可选 `operationID` 读取指定保留执行的结构化编译错误 | `diagnostics.read` | 0 |
| API-25 | `diagnostics/checkDocument` | 核对磁盘文本和指定版本的文档诊断 | `diagnostics.check` | 0 |
| API-25 | `symbols/query` | 查询定义、引用、符号或大纲 | `symbols.read` | 0 |
| API-25 | `languageServer/request` | 向本插件自己的语言服务器发 JSON-RPC 请求，受会话策略检查，返回 `{value}` | `languageServer.request` | 0 |
| API-25 | `languageServer/notify` | 向本插件自己的语言服务器发通知，返回 `{delivered}` | `languageServer.request` | 0 |
| API-27 | `editor/registerActions` | 注册编辑器动作：把后端的普通函数绑定到文件范围（`selector`），返回 `subscriptionID` | `editor.actions`（同时需要 `documents.read`） | 0 |
| API-28 | `editor/openView` | 在本插件的编辑器标签里打开自己声明的工具窗口视图，返回 `{opened:true}`；`processView` 可以用 `key` 同时开几个标签；`viewID` 必须是本插件清单 `ui.toolWindows` 的条目，否则 `plugin.host.invalidParams` | `editor.open` | 0 |
| API-29 | `tests/start` | 插件启动原生测试，完成及重跑时回调原会话 | `tests.start` | 0 |
| API-29 | `tests/results` | 完成回调期间分页读取本次用例结果 | `tests.start` | 0 |
| API-29 | `run/ensureConfiguration` | 复用或创建本插件声明的 `runConfigurationTypes` 本地运行配置（不覆写用户已编辑选项），可选刷新并选中标题栏或通过宿主启动运行/调试 | `run.start` | 0 |
| API-29 | `build/inspect` | 读取构建概要或单页明细 | `build.model.read` | 0 |
| API-29 | `build/reload` | 重新加载已有构建实例 | `build.execute` | 0 |
| API-29 | `build/setOption` | 设置或重置已声明的构建选项 | `build.options.write` | 0 |
| API-29 | `build/execute` | 执行已有构建任务，可有界等待 | `build.execute` | 0 |
| API-29 | `run/listConfigurations` | 列出已有配置及就绪状态 | `run.configurations.read` | 0 |
| API-29 | `run/startConfiguration` | 启动指定运行配置 | `run.configurations.execute` | 0 |
| API-29 | `run/restartOperation` | 重启保留的运行记录 | `run.configurations.execute` | 0 |
| API-29 | `build/getOptions` | 读取本插件构建实例的生效选项 | `build.options.read` | 0 |
| API-29 | `build/watchConfiguration` | 订阅构建选项与配置文件变更 | `build.configuration.watch` | 0 |
| API-29 | `lithe/build/prepareRun`（提供者方法） | 准备宿主启动的运行计划，可选 `outputEncoding` 声明进程管道编码；参数、失败码和生命周期见[运行准备](../contract/v1/README.md#provider-run-preparation) | `process.build` | `litheBuild` 0、1 |
| API-30 | `debug/start` | 在本插件自己声明的调试适配器上启动 launch 或 attach 调试会话，返回 `sessionID` | `debug.start` | 0 |
| API-34 | `ai/generate` | 用用户配置的 AI 供应商一次性生成文本，返回 `{text}`；`prompt` 非空且不超过 32000 字节，`system` 可选且不超过 16000 字节 | `ai.generate` | 0 |
| API-42 | `git/stagedChanges` | 下一次提交包含什么：各仓库的分支、文件和差异，返回 `{repositories, token}`；`maximumCharacters` 限制差异总字符数（1000–120000，默认 32000），可能含密钥的文件只列出、不给内容 | `git.staged.read` | 0 |
| API-42 | `git/repositories` | 工作区所在的仓库、当前分支和它的全部工作树，返回 `{repositories: [{root, branch?, worktrees: [{root, branch?}]}]}`；不在仓库里时为空 | `git.repositories.read` | 0 |
| API-35 | `functions/providers` | 列出导出某函数、已启用、且不是调用方自己的插件及其导出版本 | 无清单权限，需在 `pluginFunctions.calls` 声明该函数 | 0 |
| API-35 | `functions/invoke` | 经 Core 调用另一个插件导出的函数，可带 `parentOperationID` 标明所属调用链，返回 `{value}` | 无清单权限，需在 `pluginFunctions.calls` 声明该函数 | 0 |
| API-35 | `channels/peers` | 列出扩展点另一侧已启用、版本相同的插件，带扩展声明的 `data`；对方后端不必运行；由 Core 直接回答 | 无清单权限，需声明 `pluginExtensions` | 0 |
| API-35 | `channels/open` | 打开到其中一个插件后端的通道，没运行就先启动；返回 `{channelID, version}` | 无清单权限，两个插件须在同一扩展点的两侧且版本相同 | 0 |
| API-35 | `channels/send` | 发送一条文本；对方后端的标准输入收下后才回答，所以等回答就能按对方的速度发送 | 同上 | 0 |
| API-35 | `channels/close` | 关闭通道；两端随后都收到 `channels/didClose` | 同上 | 0 |
| API-38 | `network/request` | 使用宿主代理策略发送有界 HTTP 请求 | `network.request` | 0 |
| API-38 | `network/download` | 把 GET 响应写到上下文 `stateDirectory` 下的文件，返回 `subscriptionID`；进度和结果经 `subscriptions/notify` 送达，`subscriptions/dispose` 取消 | `network.request` | 0 |
| API-27 | `themes/register` | 提供运行时生成的主题，返回 `subscriptionID`；订阅、上下文或会话结束即撤回 | `themes.register` | 0 |
| API-40 | `workspace/getHostPaths` | 远程上下文的根目录在远端主机上的绝对路径 `hostPath`，可用 `rootIDs` 指定根目录和顺序；只用在远端运行的进程参数、工作目录和语言服务器、调试器配置里；本地上下文返回 `plugin.host.authorityUnsupported` | `workspace.metadata`，单独的方法授权（只有服务授权得到 `permissionDenied`） | 0 |
| API-45 | `agents/write` | 写本插件原生会话里 CLI 的标准输入：1–256 行，合计不超过 16 MiB，不含换行符，由 Core 补上；Core 直接回答 | `agents.native`，单独的方法授权 | 0 |
| API-45 | `agents/report` | 报告本插件原生会话的事件（会话、消息、工具调用、计划、权限请求、用量、额度、回合结束、提示、会话设置、交互能力、结构化提问与交付确认）：1–256 个，一起校验，一个被拒就全部不生效；停止中抑制有效当前轮次提问，允许同批结束；Core 直接回答；含不带轮次的 `composerItems` 全量候选替换 | `agents.native`，单独的方法授权 | 0 |
| API-45 | `agents/usage` | 按小时、天、Agent 或模型汇总用户已开启记录的 Agent 的用量，带最近的额度窗口；只有数字和模型名，不含对话正文、标题、会话 ID 和目录；Core 直接回答 | `agents.usage.read`，单独的方法授权 | 0 |

快捷键导入提供者另有 `lithe/host/keymapImport/listInputs`、`lithe/host/keymapImport/readChunk` 两个方法，属于 `litheKeymapImport` 协议，不在 API-01–45 内，见[快捷键导入](domains/keymap-import.md)。

宿主发给后端的通知（后端不回复），前缀同样是 `lithe/host/`：

| API | 通知 | 用途 | 授予条件 |
| --- | --- | --- | --- |
| API-02 | `commands/didRun` | 用户运行了本插件的命令；只是事件，不表示命令的业务操作已经成功 | 每个插件会话都有 |
| API-04、API-05 | `workspace/didChangeContexts` | 工作区上下文有变化，带新的 `revision`；后端再调用 `listContexts` 读取 | `workspace.metadata` |
| API-04、API-07、API-24 | `subscriptions/notify` | 送达一个订阅的事件，例如文件变化（`workspace/watch`）、文档变化（`documents/watch`）、终端退出（`terminal/onExit`） | 每个插件会话都有 |
| API-19 | `settings/didChange` | 推送本插件生效值 `{context,revision,values}` | `settings.watch` |
| API-23 | `run/didExit` | 后端用 `run/start` 启动的运行结束，带 `exitCode` 或 `signal`（宿主丢失进程时两者都没有）；每次运行只发一次 | `run.start` |
| API-25 | `languageServer/didChangeState` | 本插件某个语言服务器的状态变化（`starting`、`running`、`stopped`、`crashed`），带 `generation` | `languageServer.request` |
| API-25 | `languageServer/didReceiveNotification` | 转发服务器发出、`forwardNotifications` 列出的通知；超过 `limits.notificationBytes` 时只送一次 `truncated: true`，不带 `params` | `languageServer.request` |
| API-35 | `channels/didOpen` | 另一个插件打开了到本后端的通道，带 `channelID`、`pluginID`、`point`、`version` | 声明 `pluginExtensions` |
| API-35 | `channels/didReceive` | 通道对方发来的一条文本，按发送顺序 | 声明 `pluginExtensions` |
| API-35 | `channels/didClose` | 通道结束，带原因 `code` 和 `message`；两端各收到一次，是该通道的最后一条消息 | 声明 `pluginExtensions` |
| API-35 | `channels/didChangePeers` | 某个扩展点另一侧的插件变了，后端再调用 `channels/peers` 读取 | 声明 `pluginExtensions` |
| API-45 | `agents/didStart` | Core 为本插件启动了一个原生会话，带 `session`、`agentID`、`cwd`，续接时带 `resume`；可选 `composerItems: true` 宣告候选报告与提示引用支持 | `agents.native` |
| API-45 | `agents/didOutput` | CLI 标准输出的完整行，按顺序；每条最多 64 行或 4 MiB | `agents.native` |
| API-45 | `agents/didPrompt` | 提示正文和附件；省略 `mode` 开始新回合（包括队列派发），`mode: "steer"` 与 `input` 向当前 `turn` 补充，插件在 CLI 确认后报告 `inputResolved`；Core 核对最终正文后可带非空 `references`（空时省略） | `agents.native` |
| API-45 | `agents/didCancel` | 用户停止当前回合并暂停剩余队列；Core 等待工具报告真实结束，主动取消不记错误终态 | `agents.native` |
| API-45 | `agents/didAnswerQuestion` | 用户回答或取消结构化提问，带 `turn`、`request`、`answers`、`cancelled`；SDK 在处理器成功交付后自动报告 `questionAnswered`，失败保留提问供重试 | `agents.native` |
| API-45 | `agents/didDecidePermission` | 用户回答了权限请求，带所选的 `option`；后端照此回复 CLI，自己不做决定 | `agents.native` |
| API-45 | `agents/didSetConfigOption` | 用户为后端报告的会话设置（模型、推理等级、模式等）选了一个值，带 `option` 和 `value`；后端在 CLI 能接受时应用，再报告一次设置 | `agents.native` |
| API-45 | `agents/didExit` | CLI 进程退出，可能带 `exitCode`；会话因后端结束而结束时不发 | `agents.native` |

### 限制

| 项目 | 上限 |
| --- | --- |
| 单次文件读取、文档快照 | 128 KiB 源文本或字节 |
| 发给编辑器动作收集函数的文档 | 宿主的 `limits.editorActionSourceBytes`；宿主未报告时 128 KiB |
| 一批编辑或选区 | 1,000 项 |
| 目录分页 | 默认 200，最多 1,000 |
| 搜索分页 | 默认 100，最多 200（搜索总结果 200） |
| 机器请求的宿主时限 | 30 秒（等待用户选择的消息不计） |
| 窗口消息 | 每个插件每 10 秒 5 条，每个插件最多 3 条待回答，每个窗口最多 10 条；正文 2,000 字符，最多 3 个按钮，每个 40 字符 |
| 未回答的宿主请求 | 每个会话 16 个；`channels/open`、`send`、`close` 不计 |
| 通知队列 | 每个会话 128 条 |
| 插件自有终端 | 每个插件最多保留 8 个句柄 |
| 编辑器 Provider 注册 | 每个选择器 1–32 项，每个插件跨上下文最多 32 个注册 |
| 编辑器 Provider 单次调用时限 | hover、completion 400 ms，definition 1500 ms，其余类型 2000 ms；迟到的答复直接丢弃，注册不能自定义时限 |
| `languageServer/request` | `timeoutMilliseconds` 1–300000 ms，默认 60000；每个会话最多 128 个等待 gate 打开的请求，第 129 个返回 `plugin.host.busy` |
| `languageServer/setStatus` | `message` 按字符边界截到 1024 字节 |
| `run/start` | 测试进程可传当前独立测试执行器的 `testRunID`（1–128 个不含空格的可打印 ASCII 字符）。`label` 1–256 字符；`temporaryFiles` 最多 4 个，每个文本或 base64 字节 ≤4 MiB；`rerun.data` 和可选的 `rerun.alternateData` 分别 ≤64 KiB |
| `debug/start` | `configuration` ≤256 KiB |
| 内容提供者 | 提供的内容 ≤1 MiB，宿主等待 30 秒 |
| `functions/invoke` | `timeoutMilliseconds` 默认 60000 ms，上限 600000 ms；`parentOperationID` 1–128 字节 |
| `channels/send` | 一条文本 16 MiB，序列化后的请求 32 MiB；每一端在途的文本合计 16 MiB 或 1,024 条，没有在途文本时总是接受一条 |
| 插件间通道 | 每个后端 64 个，包括别人打开的；等待对方后端启动 30 秒 |
| 扩展的 `data` | 16 KiB JSON |
| `agents/write` | 1–256 行，合计 16 MiB；等待 CLI 读取的写入最多 64 个 |
| `agents/report` | 1–256 个事件；`composerItems` 每次最多 512 项（同类 ID 唯一），引用最多 64 项；标签和 ID 1 字节到 1 KiB，正文最多 1 MiB；待回答权限请求最多 16 个；提问批次最多 8 个，每批 1–8 题，每题最多 16 选项；问题/回答正文 16 KiB，选项说明 4 KiB |
| `agents/didOutput` | 每条最多 64 行或 4 MiB；超过 16 MiB 的单行被丢弃 |
| `agents/usage` | 默认 30 天，最多 366 天 |
| Agent 原生启动函数 | `timeoutMilliseconds` 1000–120000 ms，默认 15000 |

失败时的错误码和处理方式见契约的 [Outcomes and error codes](../contract/v1/README.md#outcomes-and-error-codes) 与[宿主失败码表](../contract/v1/README.md#workspace-contexts-and-capability-discovery)。取消或超时**不保证回滚**：编辑可能已经生效，不要自动重放。

---

## English

Lithe numbers its public plugin APIs API-01 to API-45 in the [API implementation plan](https://github.com/1lck/Lithe-IDEA/blob/main/docs/development/macos-plugin-api-plan.md). This page lists, for each ID, **what is usable now** and **what is still missing**, and links the usable parts to contract sections and domain pages. [`contract/v1/README.md`](../contract/v1/README.md) is normative for params, results, and error codes; versions are in [Capability and protocol versions](capabilities-and-versions.md). It follows the contract and Core source on this repository's `main`.

Three things to know before reading the tables:

- **This page describes the contract, not one host.** Rust Core checks every `lithe/host/*` method and the host executes it. The current host is the Lithe desktop client: which capabilities it declares and which parts it does not present yet are in the [version page](capabilities-and-versions.md#capability-versions-requires). Builds containing both the API-06–08 Core and desktop changes provide `workspace/readDirectory`, `stat`, `readFile`, `watch`, `findFiles`, and `findText` for local workspaces once a window attaches; older builds do not gain these methods. `preview/openHTML` is not registered, and the host refuses a plugin that asks for the matching permission.
- **At runtime, `getCapabilities` decides.** A method listed here is not necessarily offered by the current host; check `services` from `lithe/host/getCapabilities` before calling it.
- **Planned entries have no usable method names.** The second table only describes the capability to come and lists no candidate method names; until the contract defines them, do not call guessed names.

Status meanings:

| Status | Meaning |
| --- | --- |
| Public | The method is on Core's allowlist and defined by the contract; a plugin with the permission can call it, and whether the host registers it is covered above |
| Existing | A contract capability that predates the numbering and stays available |
| Partial | Part of it is usable; the table names the gaps |
| In progress | Being implemented, not usable yet |
| Not started | Not open yet; this does not mean the IDE lacks the feature internally |

### APIs usable now

| ID | Name | Status | Usable now | Not yet | Domain page |
| --- | --- | --- | --- | --- | --- |
| API-01 | Capability discovery, activation, subscriptions | Public | [`getCapabilities`](../contract/v1/README.md#workspace-contexts-and-capability-discovery), `onWorkspaceOpen` activation of `backend`, `subscriptions/dispose` | A newly installed backend still needs a restart before it can start | [Plugin backend](domains/backend.md) |
| API-02 | Commands | Partial | [`ui` commands without a tool window](../contract/v1/README.md#backend-only-commands) and the `commands/didRun` notification | Registering commands at runtime, result-bearing execution | [UI](domains/ui.md) |
| API-03 | Menus, keybindings, context keys, status bar | Partial | Existing command placements (`ui.commands`), [New menu](../contract/v1/README.md#new-files-and-directories), [context menu of files `ui.fileMenus`](../contract/v1/README.md#file-menus); `statusBar/setItem`, `removeItem` | Menus in other places, keybinding contributions, context keys | [UI](domains/ui.md) |
| API-04 | Workspace and document events | Partial | `workspace/didChangeContexts`, file events from `workspace/watch`, document changes from [`documents/watch`](../contract/v1/README.md#custom-editors) | Selection and active editor change events | [Plugin backend](domains/backend.md) |
| API-05 | Workspace contexts | Public | [`workspace/requestTrust`, `workspace/openFolder`](../contract/v1/README.md#workspace-actions-and-live-plugin-settings); [`workspace/listContexts`, `getContext`, `getFolders`, `retain`](../contract/v1/README.md#workspace-contexts-and-capability-discovery) with `contextID`/`generation` and `rootID`; [`recentProjects.list`, `edit`, `setCapacity`](domains/recent-projects.md) read and manage the recent projects list and retention capacity | — | [Plugin backend](domains/backend.md), [Recent projects import](domains/recent-projects.md) |
| API-06 | File reads | Public | [`workspace/readDirectory`, `stat`, `readFile`](../contract/v1/README.md#public-document-file-and-window-methods); at most 128 KiB per read; Core executes bounded paging and disk reads that refuse link traversal | Remote workspaces are unsupported; the desktop needs both API-06 Core and desktop changes, and native Windows verification is pending | [Plugin backend](domains/backend.md) |
| API-07 | File watching | Public | `workspace/watch` with `subscriptions/notify` and `dispose`; reclaimed when the context or session ends, with a rescan request on overflow | Remote workspaces are unsupported; requires both API-07 Core and desktop changes. Native macOS events are verified; native Windows verification was not run | [Plugin backend](domains/backend.md) |
| API-08 | Search | Partial | `workspace/findFiles` and `findText` (paged and cancellable), plus [`workspace/registerSearchProvider`](../contract/v1/README.md#custom-search-providers-workspaceregistersearchprovider-api-08) (custom Search Everywhere providers backed by plugin functions with `file` and same-plugin `function` targets, validated and ranked by Core) | Disk search excludes unsaved buffers and reports `range: null`; custom search providers currently support local workspaces only | [Plugin backend](domains/backend.md) |
| API-09 | Documents and selections | Public | `documents/list`, `documents/getSnapshot`, `editor/getActive`, `editor/getSelections`, with dirty state, version, encoding, and line ending | — | [Editor](domains/editor.md) |
| API-10 | Versioned edits | Public | `editor/applyEdits`, `replaceSelections`, `insertText`; version checks, refusal during IME composition and in read-only documents, one undo step per batch | — | [Editor](domains/editor.md) |
| API-11 | Save and file operations | Public | [`documents/save`, `saveAs`, `close`](../contract/v1/README.md#saving-documents-and-changing-files) (permission `documents.save`) and `workspace/create`, `rename`, `copy`, `trash` (permission `workspace.files.write`); saves go through the document's owner, a close saves first, nothing is overwritten, discarded or deleted permanently, and a delete only moves to the system trash; a change that needs the user's choice is refused without asking | Saving all documents at once, permanent deletes; pre-save events are API-43 | [Editor](domains/editor.md), [Plugin backend](domains/backend.md) |
| API-12 | Multi-file edits, virtual documents, diff | Partial | [`editor/showWorkspaceChanges`](../contract/v1/README.md#workspace-actions-and-live-plugin-settings); [Content providers `documents/registerContentProvider`](../contract/v1/README.md#content-providers): bind a URI scheme to a backend function, and the host fetches read-only content from it when a document of that scheme opens (≤1 MiB, one provider per scheme per workspace window) ; `editor/showDiff` compares bounded read-only inline texts | Cross-file edits, a diff view | [Editor](domains/editor.md) |
| API-13 | Native view data sources | Partial | [native agent picker](../contract/v1/README.md#native-agent-picker) (requires `agentPicker`), [bounded agent relays](../contract/v1/README.md#bounded-agent-relays), [Agent drafts and replies](../contract/v1/README.md#user-directed-agent-drafts) for opted-in tool windows, [`header`, `window/setViewBadge`](../contract/v1/README.md#workspace-actions-and-live-plugin-settings); [Native library views](../contract/v1/README.md#native-library-views) (`nativeUI` 0, optional backend, including terminal providers); [Plugin views](../contract/v1/README.md#plugin-views) in tool windows and [settings regions](../contract/v1/README.md#settings-regions): a backend view function, called through `lithe/function/invoke` once per event, returns a UI tree (host controls, trees, and tool rows showing how the plugin's tools resolve) and canvas nodes, or patches by node ID; the Core command `plugins.ui.applyResult` checks each result against budgets and surface rules, and the host draws it with native controls; `views/refresh`, `views/notify`, lazy branches and cursor pagination; [views the plugin's own process draws, `processView`](../contract/v1/README.md#process-views), [application windows, `ui.windows`](../contract/v1/README.md#application-windows), and `window/showView` to open either | Finer-grained per-parent pagination | [UI](domains/ui.md) |
| API-14 | Webview messaging | Partial | The [package web page](../contract/v1/README.md#web-content) bridge, state, and lifecycle, including the page's `ui.themeChanged` event | General two-way page messaging | [UI](domains/ui.md) |
| API-15 | Open and reveal | Partial | `editor/open` and `editor/reveal`, returning `documentID` and version | A range only places the caret at its start; no preview-tab replacement | [Editor](domains/editor.md) |
| API-16 | Markdown/HTML preview and external browser | Public | `preview/openMarkdown`, `preview/openHTML` (resources or inline text, `editorAndPreview` or `previewOnly`), `browser/openExternal` (HTTP(S) URLs or saved HTML) | Requires a build containing these Core methods and desktop adapters; HTML needs a native WebView | [Editor](domains/editor.md) |
| API-17 | Messages, quick pick, input | Partial | `window/showInformation`, `showWarning`, `showError` with buttons and dismissal; `window/showQuickPick`, `showInputBox`| Authorized file handles | [UI](domains/ui.md) |
| API-18 | Clipboard and file manager | Published | `clipboard/readText`, `writeText`, `workspace/reveal` | Requires native desktop adapters | [Workflows](../guides/plugin-workflows.md) |
| API-19 | Settings | Partial | [`window/openSettings`, `settings/watch`, `settings/didChange`](../contract/v1/README.md#workspace-actions-and-live-plugin-settings); Optional [`nativeView`](../contract/v1/README.md#native-library-views) in settings regions; [Declarative settings `settings`](../contract/v1/README.md#plugin-settings); [settings regions `settingRegions`](../contract/v1/README.md#settings-regions): search keywords and plugin views on a language, build system or compiler page or on the plugin's own Settings tab, by which settings search finds the page | Inspecting sources and updating settings at runtime | [Settings](domains/settings.md) |
| API-20 | Storage | Partial | The plugin-wide `${stateDir}`, writable backend and workspace directories (`stateDirectory`), web page state; a language server's per-workspace state directories, which the host prunes in the background by the declared [`state.retention`](../contract/v1/README.md#plugin-owned-sessions) (Core decides) | A unified key-value store, quotas; a user-facing way to reset state | [Plugin backend](domains/backend.md) |
| API-21 | Credentials | Existing | [`credentials/get`, `set`, `delete`](../contract/v1/README.md#host-services), isolated per plugin | — | [Plugin backend](domains/backend.md) |
| API-22 | Output, log, progress | Partial | [Plugin function progress and cancellation](../contract/v1/README.md#progress); developer-facing [structured diagnostics `litheLogging`](../contract/v1/README.md#structured-plugin-diagnostics); [`languageServer/setStatus`](../contract/v1/README.md#language-server-host-methods) shows the plugin's own language server preparation state in the host's status UI (a message and a percentage only, no actions); [`outputLinkMatchers`](../contract/v1/README.md#output-link-matchers): matchers a plugin declares make output in the Run and Test consoles clickable；`output/create / append / clear / show / dispose`、`progress/create / report / end` | Structured output attachments | [Plugin backend](domains/backend.md) |
| API-23 | Toolchains and managed processes | Partial | [Process start](../contract/v1/README.md#process-start), runtime resolution, [shared executable candidates](../contract/v1/README.md#executable-resolution), tool definitions, toolchain providers (`toolchainProviders`); [references to runtimes by tool-definition ID](../contract/v1/README.md#tool-references) (manifest `requiresTools`); backend-started [`run/start`, `run/stop`, and the `run/didExit` notification](../contract/v1/README.md#run-and-debug-sessions), where the host owns the Run session (permission `run.start`; a tool that resolves to no executable returns `plugin.host.toolUnresolved`); [installing missing commands](../contract/v1/README.md#command-installers) (`commandInstallers`, permission `commands.install`; version 1 supports `buildProvider: true` and [download installers](../contract/v1/README.md#download-installers)); [managed runtimes](../contract/v1/README.md#managed-runtimes) (`managedRuntimes`, permission `runtimes.install`, Core plans, reply validation and [optional tool versions](../contract/v1/README.md#optional-tool-downloads) with no new host RPC) | A general toolchain and process service backends can call; saving pins, `toolchainConsumers`; the Lithe desktop client does not declare `commandInstallers` 1 (download installers) | [Toolchains](domains/toolchains.md) |
| API-24 | Terminals | Partial | [Native terminal providers](../contract/v1/README.md#native-terminal-providers) `ui.terminalProviders`, `terminal.provide` (Core declaration and admission); [Plugin-owned native terminals](../contract/v1/README.md#plugin-owned-native-terminals) `terminal/create`, `show`, `close`, `reopen`, `dispose`, `onExit` (local workspaces) | Sending text to a terminal, reading its output | [Plugin backend](domains/backend.md) |
| API-25 | Languages, grammars, LSP | Partial | [Languages](../contract/v1/README.md#languages) and [language servers](../contract/v1/README.md#language-servers); [packaged TextMate grammars and editor configuration in `languages`](../contract/v1/README.md#grammars-and-editor-configuration) and [first-line associations for extensionless files](../contract/v1/README.md#first-line-matching); [editor language-feature providers `editor/registerProviders`](../contract/v1/README.md#editor-language-feature-providers), binding 8 types (`definition`, `hover`, `completion`, `codeLens`, `foldingRange`, `semanticTokens`, `colorDecorations`, `documentLink`) to ordinary plugin functions; color ranges use a separate light/dark legend and merge across sources by stable `sourceId` lexical order; language-server answers take priority for language features, while color ranges layer independently over syntax and semantic tokens; plugin-owned language server sessions: [the session declaration of `languageServers`](../contract/v1/README.md#plugin-owned-sessions) lists the requests, commands, and forwarded notifications a backend may use, with [`languageServer/request`, `notify`, `setStatus`](../contract/v1/README.md#language-server-host-methods) and the `languageServer/didChangeState` and `languageServer/didReceiveNotification` notifications, and Core enforces the session policy; [`launch.kind: "backend"`](../contract/v1/README.md#backend-resolved-launch) lets the plugin backend decide how the server starts | Symbols, formatting, rename, code actions, signature help, inlay hints, dynamic registration of syntax highlighting from JSON passed at runtime; servers whose launch the backend decides in remote workspaces | [Languages](domains/languages.md), [Editor](domains/editor.md) |
| API-27 | Editor actions, themes, decorations | Complete | [Theme and color declarations](../contract/v1/README.md#theme-contributions), [runtime themes `themes/register`](../contract/v1/README.md#runtime-themes); [snippets `contributes.snippets`](../contract/v1/README.md#snippet-contributions); [Independent editor actions `editor/registerActions`](../contract/v1/README.md#independent-editor-actions), binding ordinary functions to file ranges without LSP, build, or run; several icons at a line start, up to 4 `alternatives`, and a `reveal` in the click result; on [`editor/registerProviders`](../contract/v1/README.md#editor-language-feature-providers), `colorDecorations` supplies light/dark foreground colors for text ranges and `lineDecorations` line backgrounds and gutter bars | — | [Editor](domains/editor.md) |
| API-29 | Build, tasks, tests, run preparation | Partial | [Workspace applications](../contract/v1/README.md#workspace-applications), [`run.editor`](../contract/v1/README.md#provider-run-editor), [`buildSystems`](../contract/v1/README.md#build-systems), [`buildProviders`](../contract/v1/README.md#build-providers), [`buildModelInputs`](../contract/v1/README.md#optional-read-only-model-inputs), [`runConfigurationTypes`](../contract/v1/README.md#run-configuration-types), [`beforeLaunchTasks`](../contract/v1/README.md#before-launch-tasks) | The developer guides are incomplete; it declares `runConfigurationTypes` since [1lck/Lithe-IDEA#2148](https://github.com/1lck/Lithe-IDEA/pull/2148) and debugs build system types that declare `debug`, and it declares `beforeLaunchTasks` since [1lck/Lithe-IDEA#2169](https://github.com/1lck/Lithe-IDEA/pull/2169) | [Build systems](domains/build-systems.md), [Build providers](domains/build-providers.md) |
| API-30 | Debug adapters | Partial | [`debugAdapters`](../contract/v1/README.md#debug-adapters) and the host's DAP sessions; [`features` and `defaults`](../contract/v1/README.md#adapter-features-and-defaults) (hot code replace, step filters); backend-started [`debug/start`](../contract/v1/README.md#run-and-debug-sessions) (permission `debug.start`) | A backend can start sessions only on adapters its own plugin declares, not on another plugin's adapters | [Debug adapters](domains/debug-adapters.md) |
| API-31 | VCS providers | Existing | [`vcsProviders`](../contract/v1/README.md#vcs-providers) | Public reads of built-in Git are not included (see API-42); the Lithe desktop client does not declare `vcsProviders` | [VCS](domains/vcs.md) |
| API-33 | Project generators | Existing | [`projectGenerators`](../contract/v1/README.md#project-generators), [file and folder templates](../contract/v1/README.md#new-files-and-directories) | — | [Project generators](domains/project-generators.md) |
| API-35 | Cross-plugin calls and dependencies | Partial | Phase one: [`pluginFunctions`](../contract/v1/README.md#cross-plugin-calls) (`exports` and `calls` in the manifest, granting no manifest permission) and [`functions/providers` and `functions/invoke`](../contract/v1/README.md#discovery-and-invocation): Core relays a call to a function another enabled plugin exports; trust is not transitive and this is not an install dependency; calls for a remote workspace's context are relayed too. Run-time dependencies: [`pluginExtensions`](../contract/v1/README.md#extension-points) in the manifest declares extension points and extensions of them, and a plugin does not run while the plugin it depends on is missing, switched off or another version; the host names that plugin. Channels: [`channels/*`](../contract/v1/README.md#plugin-channels), a lasting connection through Core between the backends at the two sides of an extension point, carrying ordered text both ways and starting the other backend when it does not run | The install closure of dependencies and exports, version solving, remote providers; the desktop does not declare `pluginExtensions` yet; on a host that registers backend plugins only when it launches, a newly installed or updated backend plugin appears in `providers` only after Lithe restarts (see [Hot activation](../contract/v1/README.md#hot-activation)) | [Plugin backend](domains/backend.md) |
| API-37 | Environment info and l10n | Partial | `getCapabilities` returns the protocol version, usable methods, limits, and where the backend runs (`backendAuthority`); standard LSP `initialize.locale` carries the startup UI language tag to language servers, build providers, VCS, and plugin backends when set (omitted when unset), and UI language switches apply to newly started sessions without restarting running ones; [packaged translations `l10n/<language>.json`](../contract/v1/README.md#translations) of plugin settings text, chosen by interface language and falling back to the manifest text; translations may add search keywords in other languages to settings regions; plugin view events carry the interface language, and the backend returns text in it | Translations of plugin text beyond settings, environment info, language and theme change events | [Plugin backend](domains/backend.md), [Settings](domains/settings.md) |
| API-38 | Managed network | Partial | `network/request`: bounded HTTP(S) with cancellation; `network/download`: writes the answer to a file, with progress, a size limit and a SHA-256 check | Authentication sessions | [Workflows](../guides/plugin-workflows.md) |
| API-40 | Workspace authority | Partial | [Workspace contexts](../contract/v1/README.md#workspace-contexts-and-capability-discovery) carry `local` or `remote`, and a remote one also the remote host's `platform` (`os`, `arch`); `workspace/getHostPaths` gives the roots' paths on the remote host on its own; file and editor methods refuse a remote context with `plugin.host.authorityUnsupported`; the remote failure codes `remoteDisconnected` and `platformUnavailable` | Remote execution (processes, language servers, and debuggers running on the remote host), the `placement` of contributions | [Plugin backend](domains/backend.md), [Remote workspaces](../guides/plugin-backend-remote-workspaces.md) |
| API-41 | Activation events and startup budget | Partial | [`onWorkspaceOpen`](../contract/v1/README.md#permissions-and-activation), `onCommand`, [`onBuildSystem`](../contract/v1/README.md#permissions-and-activation) (starts the backend on demand when workspace detection finds that build system), two concurrent background starts, `initialize` timeout, bounded notification queues | Activation by other workspace content (such as file patterns), a global cold-start budget | [Plugin backend](domains/backend.md) |
| API-42 | Built-in Git read-only snapshot | Partial | [`git/stagedChanges`](../contract/v1/README.md#staged-changes-and-commit-actions): the files of the next commit with bounded diffs, and a token that names this state; [`ui.commitActions`](../contract/v1/README.md#staged-changes-and-commit-actions): buttons beside the commit message, whose backend function returns the message to put there; [`git/repositories`](../contract/v1/README.md#repositories-and-worktrees): the repository of the workspace, its branch and its worktrees | File status of the working tree, history and change events | [UI](domains/ui.md) |
| API-45 | Agents | Partial | [`agents`](../contract/v1/README.md#agents) declares agent CLIs the user installed, including [separate `targets.modelCatalog` and Lithe-kept `provider.models`](../contract/v1/README.md#global-models): [native sessions](../contract/v1/README.md#native-sessions) (Core starts and reaps the CLI; the backend translates the CLI's own protocol with `agents/write` and `agents/report`), terminal forms, and update commands. After the user consents for an agent, Core reads the [session records](../contract/v1/README.md#session-records) in the declared directories, the backend optionally converts raw inputs to JSON Lines snapshots with `sessionSources[].convert` (optionally [paged](../contract/v1/README.md#paged-conversion)) before parsing, and Core caches, searches, and sums them. The host can read totals, groups and a time series in one `agentSessions.stats` overview; `agents/usage` sums usage and quotas without conversation text, titles, session IDs, or directories. For an agent that declares [`configuration`](../contract/v1/README.md#agent-configuration), the host's library manages instructions, skills, MCP servers, hooks, subagents, slash commands, rules, and environment variables, and Core writes them into the CLI's own configuration only on a user action; `agentLibrary.read` optionally filters and sorts library items by text, by whether one agent has them, by name, or by how many agents have them on (an addition within `agents` 0); for an agent that also declares [`configuration.providers`](../contract/v1/README.md#models-and-providers), the host shows the current model, model providers, profiles, and signed-in account label, and changes the operations the plugin declares through a staged copy (an addition within `agents` 0); keys are write-only (a read reports only `keySet`), headers and query parameters are reported by name only, endpoints carry no user info, query, or fragment, and plugins never read credential files or the keychain; for a CLI whose configuration holds one custom endpoint, Lithe keeps the list of providers (`listKeptBy: "lithe"`, the plugin keeping keys in its own credentials), Core backs a file up before a library or providers change replaces it (one original per file; `agentLibrary.read` and `agentProviders.read` carry the same `backup`), and `agentProviders.restore` puts any granted agent's files back on the user's request (an addition within `agents` 0); in the [instruction file](../contract/v1/README.md#instruction-files) Core writes only its own marked block and never the user's text outside it, the library holds several instruction sets each with its own switch and agent list, `agentLibrary.save` brings every following agent up to date and answers each agent's result (never writing over a block the user edited), the `import` of `agentLibrary.apply` moves the user's text outside the block into the library, and a restore that puts the instruction file back stops the agent following (an addition within `agents` 0); a recorded session can be continued with a quoted, copyable command built from the plugin's `terminal.resumeArguments` (`agentSessions.resume`; continuing in a terminal needs `agents.run`), exported as bounded Markdown whose words the host passes in the interface language (`agentSessions.export`), and broken down by subagent with each one's calls and usage from the threads the plugin's `scan` reports (`agentSessions.subagents`); list groups mark roots, temporary directories and hidden folders (`category`), and search hits can carry a snippet with the matched words (`snippets`); none of these writes a session file (an addition within `agents` 0); rows of the request list (`agentSessions.calls`) carry their file's `readBytes` and `generation`, so `agentSessions.page` locates the call in its session, and once the plugin's `scan` reports the range of the prompt that started the turn (`promptRanges`), a request with `previews` gives each row the start of that prompt, `promptPreview`; Core keeps the range, never the text (an addition within `agents` 0); the plugin may [list models](../contract/v1/README.md#listed-models) in the `providers` snapshot with their reasoning efforts, speeds, and context windows, Core checks that a pick is listed and a combination the plugin allows, a model change that gives no effort or speed has Core swap a current value the new model does not take for the new model's default and list it in the answer (`replaced`), Core keeps the switches with which the user shows or hides models in Lithe's pickers (`agentProviders.showModels`), the CLI's own model menu follows them when the plugin declares `setModelMenu`, and the switches and picks are read and written back as one group (`agentProviders.readModelSettings`, `agentProviders.applyModelSettings`) (an addition within `agents` 0); a plugin declares the MCP transports its CLI connects with and the server fields it keeps in `configuration.mcpServers`, the library's [MCP servers](../contract/v1/README.md#mcp-servers) gain environment variables and headers (values kept in the owner-only `library.json`, write-only, never in an answer, refusal or log), a note, a switch, tools left out, timeouts and an icon, Core writes only the fields the agent keeps and gives the reason in `stateDetails` when a server cannot be put, a server `import` of `agentLibrary.apply` takes an agent's server with its values, `agentLibrary.parseServers` reads pasted JSON, and `agentLibrary.read` gives the library directory and `found`, the groups of items only in agents (an addition within `agents` 0); for an agent that declares [`latestVersion`](../contract/v1/README.md#cli-versions-and-installation) the plugin backend looks up the newest CLI version, the host reads it with `agents.cliVersions` (asked when the user opens the agents page and the answer is six hours old, or when the user checks), Core keeps it in memory per installation, compares by semantic version, and lists the update commands "update all" runs one after another in the terminal; `agents.catalog` gives the install section `install` (the IDs of the command installers that provide the tool and the install page the plugin declares) (an addition within `agents` 0); the user can keep each agent's model and library switches as a [plan](../contract/v1/README.md#plans), holding only values the plugin declares and the user set and no text or value that looks like a key, preview the differences per agent and apply it in one step with each item's result and partial failures reported, and Core tells which plan matches now (`agentPlans.*`, an addition within `agents` 0); the plugin may list [provider presets](../contract/v1/README.md#provider-presets) in the snapshot for the user to add (none without a list from the plugin; Core keeps no list or address), a plugin that declares `editsHeaders` saves a provider's [request headers](../contract/v1/README.md#request-headers) with an add or update (values write-only), and a plugin that declares `probe` has its backend [reach a provider](../contract/v1/README.md#probes) on the user's click, to list the models it serves (`agentProviders.fetchModels`) or test the connection (`agentProviders.testConnection`); Core does no networking itself, checks the request, bounds the time and answer size, and answers only a closed result category, a status and a duration (an addition within `agents` 0); a plugin may report on a call its `account`, `purpose`, whether it was `cancelled` and its `toolUses`, `agentSessions.stats` groups and filters by account and purpose and gives per-session quantiles (p50, p90, p99), the costliest sessions and messages per hour or day, and each `agentSessions.calls` row gives the call's context occupancy and the `generation` and `size` that locate it; an agent's [`usage`](../contract/v1/README.md#usage-features) declares the usage features its plugin implements: reading rate limits when the user asks (`agentUsage.refreshRateLimits`), exchange rates (`agentUsage.refreshExchangeRates`, `agentUsage.setCurrency`), user-set model prices (`agentUsage.setPrice`) and rate-limit alerts (`agentUsage.setAlert`); a feature left out is refused with `agentUsage.notDeclared`, and Core makes no network request for them; Core keeps the rate-limit history in the platform's data directory (`agentUsage.rateLimitHistory`) (an addition within `agents` 0); library [skills](../contract/v1/README.md#library-skills) can be created (`agentLibrary.createSkill`, which writes front matter with `name` and `description`), their `SKILL.md` read and written whole (`agentLibrary.readSkill`, `agentLibrary.writeSkill`, with a `revision`, a size limit and checked front matter, backed up before a write, the skill's other files listed by name and size only), and a skill installed from a folder on this machine is copied through handles that never follow a link, refuses special files and has its source recorded in the owner-only `sources.json`, so the host can check whether the source changed (`agentLibrary.checkSkillSources`) and install it again from there (`agentLibrary.reinstallSkill`, which keeps the replaced directory as a backup); nothing about skills uses the network (an addition within `agents` 0); library [hooks](../contract/v1/README.md#hooks) may have a name and description that stay in the library and may name portable events (`turn-end`, `after-tool`, `before-tool`, `prompt-submit`, `session-start`, each with its matchers), which a plugin maps to its CLI's names in `configuration.hooks`; Core writes a hook under the CLI's event and matcher, reads agents' hooks back and groups them under the portable event, gives a reason code for each hook an agent cannot take, and `agentLibrary.apply` removes a hook by `id` (an addition within `agents` 0); library [subagents, slash commands and rules](../contract/v1/README.md#subagents-commands-and-rules) are documents, whose directory, file extension and kept fields a plugin declares in `configuration.subagents`, `commands` and `rules`, while Core lists the directories and tells states from what it recorded it wrote and the plugin's `read` and `edit` handle the CLI's file format; [environment variables](../contract/v1/README.md#environment-variables) keep their write-only values in the library and go into the file `targets.environment` names; all four can be put into, removed from and imported from each agent, with a reason code where an agent cannot take one (an addition within `agents` 0); on a user action the host [checks a library MCP server](../contract/v1/README.md#server-checks-and-processes) (`agentLibrary.checkServer`: a `stdio` server starts only on this machine and its whole process tree is ended after the check, an `http` or `sse` server is checked only at a loopback address), which answers the result category and the tools to edit `disabledTools` from, with a summary of standard error without the variables' values only on request, and lists and ends the processes of this machine that run library servers through each system's own interfaces (`agentLibrary.serverProcesses`, `agentLibrary.endServerProcess`) (an addition within `agents` 0); Core owns [composer triggers and references](../contract/v1/README.md#composer-items-and-prompt-references): `/`, `$`/`¥`, `@`, deterministic matching of CLI candidates or cold-start enabled library items, byte ranges, highlights, insertion text and prompt references (an addition within `agents` 0) | An ACP client (`acp` is only validated and reviewed), MCP session search, remote workspaces; the Lithe desktop client does not declare `agents` yet | [Agents](domains/agents.md) |

### Planned APIs

| ID | Name | Status | Planned |
| --- | --- | --- | --- |
| API-26 | Diagnostics collections | Not started | Diagnostics collections pushed by a backend, with document versions; existing LSP diagnostics are not this API |
| API-28 | Custom editors | Partial | [Offer an editor for files, `ui.customEditors`](../contract/v1/README.md#custom-editors): matched by name or path and chosen by the user; the text, undo history, unsaved state and saving are the host's, edits go through `editor/applyEdits`, and `documents/watch` reports changes. [Open one of the plugin's own tool window views in an editor tab, `editor/openView`](../contract/v1/README.md#editor-views-of-a-plugin-window) | Editors for files that are not text, such as binary files; `view` and `web` bodies | [Editor](domains/editor.md) |
| API-32 | Services | Not started | General service providers (still a proposal) |
| API-34 | IDE, AI, MCP | Partial | [One-shot text generation `ai/generate`](../contract/v1/README.md#one-shot-text-generation): generate text with the AI provider the user configured, permission `ai.generate`; the plugin learns neither the provider, the model nor the credential | The remaining IDE, AI and MCP capabilities and grants | [AI text generation](domains/ai.md) |
| API-36 | WASM | Not started | A WASM/WASI runtime |
| API-39 | Authentication | Not started | Authentication sessions and providers |
| API-43 | Will-save events | Not started | Will-save events and time-bounded edits before save |
| API-44 | Agent contributions | Not started | Skills, hooks, and MCP contributed by plugins, with separate authorization review |

The manifest, marketplace, package trust, and shortcut import are installation and packaging contracts outside API-01–45; see their domain pages: [Manifest](domains/manifest.md), [Marketplace](domains/marketplace.md), [Package trust](domains/package-trust.md), [Shortcut import](domains/keymap-import.md).

### Public host methods

Requests a backend sends to the host, all prefixed `lithe/host/`; the tables omit the prefix. One API ID can cover several methods; each method has its own row, ordered by API ID.

- **The “API” column holds planning IDs** from the [API implementation plan](https://github.com/1lck/Lithe-IDEA/blob/main/docs/development/macos-plugin-api-plan.md). They are recorded separately from the `litheFunctions` version in the “Protocol” column and from manifest capability versions. The methods of one API can arrive over several PRs, and adding a backward-compatible method does not bump the protocol version (see [Extending the host services](../contract/v1/README.md#extending-the-host-services) in the contract). The date and PR that first added each method are in the [protocol changelog](protocol-changelog.md#宿主方法按-api-编号) (Chinese only).
- **The “Protocol” column** is the `litheFunctions` version the method belongs to, and is 0 for every method today. Apart from `getCapabilities`, `subscriptions/dispose`, `workspace/listContexts`, `credentials/*`, `run/stop`, `functions/providers`, `channels/*`, and `agents/*`, every method takes `context: {contextID, generation}`; `agents/*` names its session with `session` instead and is answered by Core, never reaching the host. `functions/*` is open only to a backend whose plugin declares at least one `calls` entry; the official SDKs all wrap `functions/providers` and `functions/invoke`. `channels/*` is open to a backend whose plugin declares `pluginExtensions`, names its channel with `channelID`, and is answered by Core too.
- **The “Permission” column**: every permission requires the manifest to declare `backend` (`requires.backend` is 0), or installation refuses it. `functions/*` has no manifest permission; whether the manifest's `pluginFunctions` section lists the function under `calls` decides. Neither has `channels/*`: the `pluginExtensions` sections of the two plugins decide, which must be at the two sides of one extension point. Nor has `tools/resolve`: the manifest's `requiresTools` decides, which must list the tool. Two more preconditions: `debug.start` also requires a declared `debugAdapters` entry, and `languageServer.request` can be declared only when a language server lists `requestMethods` or `forwardNotifications`.

| API | Method | Purpose | Permission | Protocol |
| --- | --- | --- | --- | --- |
| API-01, API-37 | `getCapabilities` | Reports the negotiated protocol version, where the backend runs (`backendAuthority`), and the services and limits available now; Core answers it itself | Every plugin-owned session | 0 |
| API-01 | `subscriptions/dispose` | Cancels a subscription, that is, a `subscriptionID` returned by `workspace/watch`, `documents/watch`, `editor/registerActions`, or `terminal/onExit`; an unknown or already disposed ID also returns `null` | Every plugin-owned session | 0 |
| API-03 | `statusBar/setItem` | Create or replace a status item; commands must belong to the plugin manifest | `statusBar.write` | 0 |
| API-03 | `statusBar/removeItem` | Remove an owned status item | `statusBar.write` | 0 |
| API-04 | `documents/watch` | Follows one open document: the newest summary when its text, unsaved state, path or another member changes, and `{closed:true}` when it closes; events arrive through `subscriptions/notify`, and `documents/getSnapshot` reads the text | `documents.read` | 0 |
| API-05 | `workspace/listContexts` | Lists the current workspace contexts with the change counter `revision` | `workspace.metadata` | 0 |
| API-05 | `workspace/getContext` | Reads one workspace context; `trusted` says whether the user trusts it | `workspace.metadata` | 0 |
| API-05 | `workspace/requestTrust` | Ask the host to confirm trust with the user; the plugin cannot supply a decision | `workspace.requestTrust` | 0 |
| API-05 | `workspace/openFolder` | Let the host pick or confirm another folder without inheriting trust | `workspace.openFolder` | 0 |
| API-05 | `workspace/getFolders` | Lists the context's root folders, each with a `rootID` | `workspace.metadata` | 0 |
| API-05 | `workspace/retain` | Acquires a workspace keepalive lease (`subscriptionID`) so the host does not idle-stop the backend while the workspace stays open; released by `subscriptions/dispose`, context close, or session end; granted on its own | `workspace.metadata` | 0 |
| API-05 | `workspace/setDirectoryTypes` | Registers or replaces this plugin session's contributed directory types for the context (up to 32; `id` starts with `plugin.`) | `workspace.directoryMarks` | 0 |
| API-05 | `workspace/setDirectoryMarks` | Registers or replaces this plugin session's dynamic directory marks and optional colors for the context (up to 500); precedence sits below user/shared rules and above glob/VCS | `workspace.directoryMarks` | 0 |
| API-05 | `workspace/recentProjects.list` | Reads the welcome screen's recent projects list and retention capacity; a remote project returns only its display name `remote.name`, no connection info | `workspace.recentProjects.read` | 0 |
| API-05 | `workspace/recentProjects.edit` | Batch edits (upsert/remove/setPinned/setTags), atomic with an optional dryRun preview; applies to the latest list, unknown paths ignored | `workspace.recentProjects.write` | 0 |
| API-05 | `workspace/recentProjects.setCapacity` | Sets the unpinned retention capacity (1-200), optional dryRun preview; lowering trims unpinned projects at once, pinned kept | `workspace.recentProjects.write` | 0 |
| API-06 | `workspace/readDirectory` | Lists directory entries page by page; execution/validation details in [#190](https://github.com/Lithe-IDEA/Lithe-core-rust/pull/190) | `workspace.files.read` | 0 |
| API-06 | `workspace/stat` | Reads the kind, size, and modification time of a file or directory; execution/validation details in [#190](https://github.com/Lithe-IDEA/Lithe-core-rust/pull/190) | `workspace.files.read` | 0 |
| API-06 | `workspace/readFile` | Reads a file from disk as text or base64, truncated past the limit; execution/validation details in [#190](https://github.com/Lithe-IDEA/Lithe-core-rust/pull/190) | `workspace.files.read` | 0 |
| API-07 | `workspace/watch` | Watches a file or directory for changes; events arrive through `subscriptions/notify`; execution/validation details in [#190](https://github.com/Lithe-IDEA/Lithe-core-rust/pull/190) | `workspace.files.watch` | 0 |
| API-08 | `workspace/findFiles` | Finds files by name under one root, page by page; execution/validation details in [#190](https://github.com/Lithe-IDEA/Lithe-core-rust/pull/190) | `workspace.search` | 0 |
| API-08 | `workspace/findText` | Searches disk content for text and returns matching lines, page by page; execution/validation details in [#190](https://github.com/Lithe-IDEA/Lithe-core-rust/pull/190) | `workspace.search` | 0 |
| API-08 | `workspace/registerSearchProvider` | Registers a custom Search Everywhere provider for a local workspace context backed by a plugin function (Core validates, deduplicates, and ranks `file` or same-plugin `function` targets); returns `subscriptionID` | `workspace.searchProviders` | 0 |
| API-09 | `documents/list` | Lists summaries of the open documents | `documents.read` | 0 |
| API-09 | `documents/getSnapshot` | Reads the full text of a document's current buffer, unsaved changes included; over 128 KiB, `offset` reads it in parts | `documents.read` | 0 |
| API-09 | `editor/getActive` | Reads the document summary of the foreground text tab, or `null` | `documents.read` | 0 |
| API-09 | `editor/getSelections` | Reads selections, primary index and support for edit selections | `documents.read` | 0 |
| API-10 | `editor/applyEdits` | Applies a versioned edit batch with optional before/after selections | `editor.edit` | 0 |
| API-10 | `editor/replaceSelections` | Replaces the text of selections: one replacement for all of them, or one per selection | `editor.edit` | 0 |
| API-10 | `editor/insertText` | Inserts text at a position | `editor.edit` | 0 |
| API-11 | `documents/save` | Saves an open document, writing all of its current text; takes an optional `expectedVersion`; when the file changed on disk it returns `plugin.host.diskChanged` and writes nothing | `documents.save` | 0 |
| API-11 | `documents/saveAs` | Writes the document's current text to a new file that does not exist and opens it; an existing target returns `plugin.host.alreadyExists` | `documents.save` | 0 |
| API-11 | `documents/close` | Saves the document, then closes its tab; never discards edits | `documents.save` | 0 |
| API-11 | `workspace/create` | Creates a file (optionally with at most 128 KiB of text), a directory or a symbolic link, never over an existing item | `workspace.files.write` | 0 |
| API-11 | `workspace/rename` | Renames or moves a file or directory; saves the open documents under it first, and they follow the file | `workspace.files.write` | 0 |
| API-11 | `workspace/copy` | Copies a file or directory to a target that does not exist, keeping symbolic links as links | `workspace.files.write` | 0 |
| API-11 | `workspace/trash` | Saves and closes the open documents under the resource, then moves it to the system trash; never deletes permanently | `workspace.files.write` | 0 |
| API-12 | `editor/showDiff` | Compare two read-only inline texts | `editor.open` | 0 |
| API-12 | `editor/showWorkspaceChanges` | Open workspace-wide changes without returning diffs | `editor.open` | 0 |
| API-12 | `documents/registerContentProvider` | Binds a URI scheme to a backend function; when a document of that scheme opens, the host calls the function to get read-only content (≤1 MiB), and the call returns a `subscriptionID`, which `subscriptions/dispose` withdraws | `documents.contentProvider` | 0 |
| API-13 | `views/refresh` | Invalidate a visible owned view instance | `views.refresh` | 0 |
| API-13 | `views/notify` | Broadcast a bounded topic notification (`payload` ≤4 KiB, optional `context`) to this plugin's open native views; hidden views coalesce by `topic` (up to 32) | `views.refresh` | 0 |
| API-13 | `window/showView` | Opens or raises one of the plugin's own windows, answering `{shown:true}`: a `ui.toolWindows` entry with a `context`, a `ui.windows` entry without one; an ID the plugin does not declare is `plugin.host.invalidParams` | `window.show` | 0 |
| API-13 | `window/setViewBadge` | Toggle a dot on an owned tool-window button or editor tab | `window.show` | 0 |
| API-15 | `editor/open` | Opens a file in the editor, reading it from disk when no buffer exists; opens it in the foreground or background and can place the caret | `editor.open` | 0 |
| API-15 | `editor/reveal` | Takes the same params as `editor/open` but only handles files already open; a file that is not open returns `plugin.host.notFound` and is not opened from disk | `editor.open` | 0 |
| API-16 | `preview/openMarkdown` | Show a Markdown resource (`.md`, `.markdown`, `.mdown`) or read-only inline text | `preview.open` | 0 |
| API-16 | `preview/openHTML` | Preview an HTML resource (`.html`, `.htm`, `.xhtml`) live buffer or read-only inline text; defaults to `editorAndPreview` | `preview.open` | 0 |
| API-16 | `browser/openExternal` | Open an HTTP(S) URL or a saved HTML file externally; defaults to `requireSaved` | `browser.open` | 0 |
| API-17 | `window/showQuickPick` | Choose one or more stable item IDs | `window.input` | 0 |
| API-17 | `window/showInputBox` | Request text or a masked password | `window.input` | 0 |
| API-17 | `window/showInformation` | Shows an information message, optionally with buttons, and returns the index of the button the user chose | `window.messages` | 0 |
| API-17 | `window/showWarning` | Shows a warning message; used like `showInformation` | `window.messages` | 0 |
| API-17 | `window/showError` | Shows an error message; used like `showInformation` | `window.messages` | 0 |
| API-18 | `clipboard/readText` | Read system clipboard text | `clipboard.read` | 0 |
| API-18 | `clipboard/writeText` | Write system clipboard text | `clipboard.write` | 0 |
| API-18 | `workspace/reveal` | Reveal a saved resource in the file manager | `workspace.reveal` | 0 |
| API-19 | `window/openSettings` | Open settings, plugin settings or the marketplace | `window.openSettings` | 0 |
| API-19 | `settings/watch` | Read this plugin’s effective settings and watch for newer snapshots | `settings.watch` | 0 |
| API-21 | `credentials/get` | Reads a secret this plugin stored, or `null` | `credentials.store` | 0 |
| API-21 | `credentials/set` | Stores a secret of at most 16 KiB | `credentials.store` | 0 |
| API-21 | `credentials/delete` | Deletes a secret; also returns `null` when nothing was stored | `credentials.store` | 0 |
| API-22 | `operations/readOutput` | Read a bounded page or matching output lines | `operations.read` | 0 |
| API-22 | `output/create` | Create an independent output channel | `output.write` | 0 |
| API-22 | `output/append` | Append bounded output text | `output.write` | 0 |
| API-22 | `output/clear` | Clear an output channel | `output.write` | 0 |
| API-22 | `output/show` | Show an output channel | `output.write` | 0 |
| API-22 | `output/dispose` | Release an output channel | `output.write` | 0 |
| API-22 | `progress/create` | Create cancellable progress | `window.progress` | 0 |
| API-22 | `progress/report` | Update progress text or percentage | `window.progress` | 0 |
| API-22 | `progress/end` | Release progress | `window.progress` | 0 |
| API-22, API-25 | `languageServer/setStatus` | Shows the plugin's own language server preparation state (`preparing`, `ready`, `degraded`, `failed`, optionally with a message and a percentage) in the host's status UI | `languageServer.request` | 0 |
| API-23 | `tools/resolve` | Tells where a tool the manifest requires is installed, so the backend can start it itself: the executable, home, version and the environment it needs; with a context, the choice for that workspace counts | No manifest permission; `requiresTools` must list the tool | 0 |
| API-23 | `operations/list` | List retained executions | `operations.read` | 0 |
| API-23 | `operations/stop` | Stop an exact execution | `operations.stop` | 0 |
| API-23 | `run/start` | Starts a host-owned Run session (Run window entry, console, Stop button); the executable can only be a tool-definition ID or a file inside the plugin package, and the call can carry temporary files, an output encoding, debugging, and rerun, and returns a `runID` | `run.start` | 0 |
| API-23 | `run/stop` | Stops a run or debug session this plugin started, by `runID` or `sessionID`; takes no `context` | `run.start` | 0 |
| API-24 | `terminal/create` | Creates a plugin-owned native terminal after execution consent and returns `terminalID` and `generation` | `terminal.create` | 0 |
| API-24 | `terminal/show` | Shows and selects one of this plugin's terminals | `terminal.create` | 0 |
| API-24 | `terminal/close` | Ends the process tree and closes the tab, keeping display history within a byte budget and the launch settings | `terminal.create` | 0 |
| API-24 | `terminal/reopen` | After renewed consent, starts a new process with the original launch settings, increments `generation`, and restores bounded display history | `terminal.create` | 0 |
| API-24 | `terminal/dispose` | Closes the terminal and releases its handle, launch settings, and history for good | `terminal.create` | 0 |
| API-24 | `terminal/onExit` | Subscribes to the exit outcome of each `generation` of a terminal | `terminal.create` | 0 |
| API-25 | `editor/registerProviders` | Registers editor language-feature providers: binds `definition`, `hover`, `completion`, `codeLens`, `foldingRange`, `semanticTokens`, `colorDecorations`, `lineDecorations`, or `documentLink` to an ordinary backend function and file ranges (`selector`), and returns a `subscriptionID`; color ranges use a separate light/dark legend and merge by stable `sourceId` lexical order; the language server answers first for language features, while color ranges layer independently over syntax and semantic tokens | `editor.providers` (also needs `documents.read`) | 0 |
| API-25 | `diagnostics/read` | Read published workspace diagnostics, or structured compilation errors for a retained execution by optional `operationID` | `diagnostics.read` | 0 |
| API-25 | `diagnostics/checkDocument` | Check a document against disk and versioned diagnostics | `diagnostics.check` | 0 |
| API-25 | `symbols/query` | Look up definitions, references, symbols or an outline | `symbols.read` | 0 |
| API-25 | `languageServer/request` | Sends a JSON-RPC request to the plugin's own language server, checked against the session policy, and returns `{value}` | `languageServer.request` | 0 |
| API-25 | `languageServer/notify` | Sends a notification to the plugin's own language server and returns `{delivered}` | `languageServer.request` | 0 |
| API-27 | `editor/registerActions` | Registers editor actions that bind an ordinary backend function to file ranges (`selector`) and returns a `subscriptionID` | `editor.actions` (also needs `documents.read`) | 0 |
| API-28 | `editor/openView` | Opens one of the plugin's own declared tool window views in an editor tab, answering `{opened:true}`; a `processView` has a tab for each `key`; `viewID` must be a `ui.toolWindows` entry of the plugin's manifest, otherwise `plugin.host.invalidParams` | `editor.open` | 0 |
| API-29 | `tests/start` | Starts a native Tests run with session-owned completion and rerun routing | `tests.start` | 0 |
| API-29 | `tests/results` | Reads a page of per-case statuses during completion | `tests.start` | 0 |
| API-29 | `run/ensureConfiguration` | Reuses or creates a local configuration of one of this plugin's own declared `runConfigurationTypes` without overwriting user-edited options, optionally selecting it in the title bar or starting Run/Debug through the host | `run.start` | 0 |
| API-29 | `build/inspect` | Read build summaries or a page of details | `build.model.read` | 0 |
| API-29 | `build/reload` | Reload a known build instance | `build.execute` | 0 |
| API-29 | `build/setOption` | Set or reset a declared build option | `build.options.write` | 0 |
| API-29 | `build/execute` | Execute a declared task with an optional bounded wait | `build.execute` | 0 |
| API-29 | `run/listConfigurations` | List existing configurations and readiness | `run.configurations.read` | 0 |
| API-29 | `run/startConfiguration` | Start a named configuration | `run.configurations.execute` | 0 |
| API-29 | `run/restartOperation` | Restart a retained run | `run.configurations.execute` | 0 |
| API-29 | `build/getOptions` | Reads effective options of the calling plugin’s build instance | `build.options.read` | 0 |
| API-29 | `build/watchConfiguration` | Subscribes to changes to build options and configuration files | `build.configuration.watch` | 0 |
| API-29 | `lithe/build/prepareRun` (provider method) | Prepares a host-owned launch plan; optional `outputEncoding` declares the process pipe encoding; see [run preparation](../contract/v1/README.md#provider-run-preparation) for params, failures and lifecycle | `process.build` | `litheBuild` 0, 1 |
| API-30 | `debug/start` | Starts a launch or attach debug session on a debug adapter the plugin itself declares, and returns a `sessionID` | `debug.start` | 0 |
| API-34 | `ai/generate` | Generates text once with the AI provider the user configured, answering `{text}`; `prompt` is not blank and at most 32000 bytes, `system` is optional and at most 16000 bytes | `ai.generate` | 0 |
| API-42 | `git/stagedChanges` | What the next commit contains: the branch, files and diffs of each repository, answering `{repositories, token}`; `maximumCharacters` bounds the diffs together (1000–120000, 32000 by default), and files that may hold credentials are listed without their contents | `git.staged.read` | 0 |
| API-42 | `git/repositories` | The repository the workspace is in, its branch and all its worktrees, answering `{repositories: [{root, branch?, worktrees: [{root, branch?}]}]}`; empty outside a repository | `git.repositories.read` | 0 |
| API-35 | `functions/providers` | Lists the enabled plugins, other than the caller, that export a function, with their exported versions | No manifest permission; the function must be declared in `pluginFunctions.calls` | 0 |
| API-35 | `functions/invoke` | Calls a function another plugin exports, relayed by Core; can carry `parentOperationID` to name the call chain it belongs to, and returns `{value}` | No manifest permission; the function must be declared in `pluginFunctions.calls` | 0 |
| API-35 | `channels/peers` | Lists the enabled plugins at the other side of an extension point, in the same version, with the `data` an extension declares; their backends need not run; Core answers it itself | No manifest permission; needs `pluginExtensions` | 0 |
| API-35 | `channels/open` | Opens a channel to the backend of one of them, starting it when it does not run; returns `{channelID, version}` | No manifest permission; the two plugins must be at the two sides of one extension point in the same version | 0 |
| API-35 | `channels/send` | Sends one text; answered once the other backend's standard input took it, so a sender that waits is paced by its receiver | As above | 0 |
| API-35 | `channels/close` | Ends the channel; both ends then receive `channels/didClose` | As above | 0 |
| API-38 | `network/request` | Send a bounded HTTP request with host proxy policy | `network.request` | 0 |
| API-38 | `network/download` | Writes the answer to a GET request to a file below the context's `stateDirectory` and returns a `subscriptionID`; progress and the result arrive through `subscriptions/notify`, and `subscriptions/dispose` cancels | `network.request` | 0 |
| API-27 | `themes/register` | Offers themes made at run time and returns a `subscriptionID`; they go with the subscription, the context or the session | `themes.register` | 0 |
| API-40 | `workspace/getHostPaths` | Gives the absolute paths `hostPath` of a remote context's root folders on the remote host, optionally for the roots `rootIDs` names, in that order; used only in the arguments, working directories, and language server or debugger configuration of what runs on that host; a local context gets `plugin.host.authorityUnsupported` | `workspace.metadata`, as a method grant of its own (the service grant alone gets `permissionDenied`) | 0 |
| API-45 | `agents/write` | Writes the standard input of the CLI in one of this plugin's native sessions: 1–256 lines of at most 16 MiB together, without line breaks, which Core adds; answered by Core | `agents.native`, as a method grant of its own | 0 |
| API-45 | `agents/report` | Reports native-session events (session, message, tool call, plan, permission request, usage, rate limits, turn end, notice, settings, interaction capabilities, structured questions and delivery confirmations): 1–256, checked together, so when one is refused none applies; valid stopping-turn questions are suppressed without blocking a same-batch turn end; answered by Core; includes unturned `composerItems` replacements | `agents.native`, as a method grant of its own | 0 |
| API-45 | `agents/usage` | Sums the usage of the agents whose records the user enabled, by hour, day, agent, or model, with the latest quota windows; only numbers and model names, never conversation text, titles, session IDs, or directories; answered by Core | `agents.usage.read`, as a method grant of its own | 0 |

Shortcut import providers also have two methods, `lithe/host/keymapImport/listInputs` and `lithe/host/keymapImport/readChunk`. They belong to the `litheKeymapImport` protocol, outside API-01–45; see [Shortcut import](domains/keymap-import.md).

Notifications the host sends to a backend (the backend answers none), also prefixed `lithe/host/`:

| API | Notification | Purpose | Granted by |
| --- | --- | --- | --- |
| API-02 | `commands/didRun` | The user ran one of this plugin's commands; it is an event only and does not mean the command's business action succeeded | Every plugin-owned session |
| API-04, API-05 | `workspace/didChangeContexts` | The workspace contexts changed, with the new `revision`; the backend then calls `listContexts` to read them | `workspace.metadata` |
| API-04, API-07, API-24 | `subscriptions/notify` | Delivers an event of one subscription, such as a file change (`workspace/watch`), a document change (`documents/watch`) or a terminal exit (`terminal/onExit`) | Every plugin-owned session |
| API-19 | `settings/didChange` | Deliver effective settings as `{context,revision,values}` | `settings.watch` |
| API-23 | `run/didExit` | A run the backend started with `run/start` ended, with `exitCode` or `signal` (neither when the host lost the process); sent once per run | `run.start` |
| API-25 | `languageServer/didChangeState` | The state of one of this plugin's language servers changed (`starting`, `running`, `stopped`, `crashed`), with `generation` | `languageServer.request` |
| API-25 | `languageServer/didReceiveNotification` | Forwards a notification the server sent and `forwardNotifications` lists; past `limits.notificationBytes` it is delivered once with `truncated: true` and without `params` | `languageServer.request` |
| API-35 | `channels/didOpen` | Another plugin opened a channel to this backend, with `channelID`, `pluginID`, `point` and `version` | `pluginExtensions` in the manifest |
| API-35 | `channels/didReceive` | One text from the channel's other end, in the order it was sent | `pluginExtensions` in the manifest |
| API-35 | `channels/didClose` | The channel ended, with the reason's `code` and `message`; each end receives it once, as the last message about the channel | `pluginExtensions` in the manifest |
| API-35 | `channels/didChangePeers` | The plugins at the other side of an extension point changed; the backend reads them again with `channels/peers` | `pluginExtensions` in the manifest |
| API-45 | `agents/didStart` | Core started a native session for this plugin, with `session`, `agentID`, `cwd`, and `resume` when it continues one; optional `composerItems: true` announces candidate reports and prompt references | `agents.native` |
| API-45 | `agents/didOutput` | Complete lines of the CLI's standard output, in order; at most 64 lines or 4 MiB per notification | `agents.native` |
| API-45 | `agents/didPrompt` | Prompt text and attachments; absent `mode` starts a new turn (including queued dispatch), while `mode: "steer"` and `input` supplement the current `turn`, confirmed by the plugin's `inputResolved` after the CLI responds; carries nonempty `references` after Core reconciles final text (omitted when empty) | `agents.native` |
| API-45 | `agents/didCancel` | The user stopped the active turn and paused the remaining queue; Core waits for the tool to report its actual end, without an error outcome for user cancellation | `agents.native` |
| API-45 | `agents/didAnswerQuestion` | The user's answer or cancellation of a structured question, with `turn`, `request`, `answers`, `cancelled`; the SDK reports `questionAnswered` after handler delivery, retaining failed questions for retry | `agents.native` |
| API-45 | `agents/didDecidePermission` | The user answered a permission request with `option`; the backend relays it to the CLI and decides nothing itself | `agents.native` |
| API-45 | `agents/didSetConfigOption` | The user picked a value, `value`, for a session setting the backend reported, `option` (a model, reasoning level, mode, and so on); the backend applies it when the CLI can take it and reports the settings again | `agents.native` |
| API-45 | `agents/didExit` | The CLI process exited, with `exitCode` when there is one; not sent when the session ended because the backend did | `agents.native` |

### Limits

| Item | Limit |
| --- | --- |
| One file read or document snapshot | 128 KiB of source text or bytes |
| The document sent to an editor action collector | The host's `limits.editorActionSourceBytes`; 128 KiB when the host does not report it |
| One batch of edits or selections | 1,000 entries |
| Directory pages | 200 by default, at most 1,000 |
| Search pages | 100 by default, at most 200 (200 search results in total) |
| Host deadline for machine requests | 30 seconds (messages waiting on the user are exempt) |
| Window messages | 5 per plugin per 10 seconds, at most 3 pending per plugin and 10 per window; 2,000 text characters, at most 3 buttons of 40 characters |
| Unanswered host requests | 16 per session; `channels/open`, `send` and `close` do not count |
| Notification queue | 128 entries per session |
| Plugin-owned terminals | At most 8 retained handles per plugin |
| Editor provider registrations | 1–32 selector entries per registration, at most 32 registrations per plugin across contexts |
| Editor provider call budget | 400 ms for hover and completion, 1500 ms for definition, 2000 ms for the other types; a late answer is dropped, and a registration cannot set its own budget |
| `languageServer/request` | `timeoutMilliseconds` 1–300000 ms, default 60000; at most 128 requests per session waiting for a gate to open, and the 129th returns `plugin.host.busy` |
| `languageServer/setStatus` | `message` is cut to 1024 bytes on a character boundary |
| `run/start` | Optional `testRunID` of the active standalone runner contains 1–128 printable ASCII bytes excluding spaces. `label` 1–256 characters; `temporaryFiles` at most 4, each up to 4 MiB of text or base64 bytes; `rerun.data` and optional `rerun.alternateData` up to 64 KiB each |
| `debug/start` | `configuration` up to 256 KiB |
| Content providers | Provided content up to 1 MiB; the host waits 30 seconds |
| `functions/invoke` | `timeoutMilliseconds` defaults to 60000 ms, capped at 600000 ms; `parentOperationID` is 1–128 bytes |
| `channels/send` | 16 MiB of text a message and 32 MiB a serialized request; each end has at most 16 MiB or 1,024 messages on their way, and one is always taken when none is |
| Plugin channels | 64 a backend, those others opened included; 30 seconds of waiting for the other backend to start |
| An extension's `data` | 16 KiB of JSON |
| `agents/write` | 1–256 lines, 16 MiB together; at most 64 writes waiting for the CLI |
| `agents/report` | 1–256 events; at most 512 items per `composerItems` replacement (IDs unique per kind), 64 prompt references; labels and IDs 1 byte to 1 KiB, texts at most 1 MiB; 16 pending permission requests; 8 pending question batches, 1–8 questions per batch, 16 options each; question/answer bodies 16 KiB, option descriptions 4 KiB |
| `agents/didOutput` | At most 64 lines or 4 MiB per notification; a single line over 16 MiB is dropped |
| `agents/usage` | 30 days by default, at most 366 days |
| Agent native launch function | `timeoutMilliseconds` 1000–120000 ms, default 15000 |

For failure codes and how to handle them, see the contract's [Outcomes and error codes](../contract/v1/README.md#outcomes-and-error-codes) and the [host failure table](../contract/v1/README.md#workspace-contexts-and-capability-discovery). Cancellation or timeout **does not promise rollback**: an edit may already have taken effect, so do not replay it automatically.

宿主交互与联网的完整约束和用法 / Workflow and network details: [Plugin workflows](../guides/plugin-workflows.md).
