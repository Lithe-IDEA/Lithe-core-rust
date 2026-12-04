# 能力与协议版本对照 / Capability and protocol versions

[中文](#中文) · [English](#english)

## 中文

本页把插件会碰到的所有版本号放在一起：`pluginAPIVersion`、清单格式、各项能力、进程协议和文档格式。**各系列从 `0` 开始，已有 `1`、`2` 等版本按下表和目标宿主的实际支持选择；不要一律填 `0`。** 规范以 [`contract/v1/README.md`](../contract/v1/README.md) 的 [Versioning](../contract/v1/README.md#versioning)、[Capabilities](../contract/v1/README.md#capabilities)、[Host capabilities](../contract/v1/README.md#host-capabilities) 和 [Publishing](../contract/v1/README.md#publishing) 为准；本页与契约不一致时以契约为准，并请到 [Lithe-core-rust 的 Issues](https://github.com/Lithe-IDEA/Lithe-core-rust/issues) 反馈。

Core 列以本仓库 `main` 上的 Core 源码为准（[`capabilities.rs`](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/rust/crates/plugin-model/src/capabilities.rs) 的 `SUPPORTED_CAPABILITIES`，[`plugin-manifest/src/lib.rs`](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/rust/crates/plugin-manifest/src/lib.rs) 的 `SUPPORTED_PLUGIN_API_VERSIONS`）；Lithe 桌面端列以桌面端的[声明与说明](https://github.com/1lck/Lithe-IDEA/blob/main/desktop/internal/pluginhost/pluginhost.go)为准。Core 能校验不等于宿主能运行：宿主未声明的能力不会提供给插件，市场按实际声明筛选版本。

### 四类版本号

| 版本号 | 写在哪里 | 谁检查 | 不满足时 |
| --- | --- | --- | --- |
| 插件 API 版本 `pluginAPIVersion` | `plugin.json` | Core | `plugin.api.unsupported`，`field` 为 `pluginAPIVersion` |
| 能力版本 `requires.<能力>` | `plugin.json`（必填） | Core 的支持表，再和宿主的 `hostCapabilities` 取交集 | `plugin.api.unsupported`，`field` 为 `requires.<能力>`；市场不提供这个插件版本 |
| 进程协议版本 `experimental.lithe*` | 不写进清单；进程启动时在 LSP `initialize` 里协商 | 宿主给出版本列表，后端从中选一个 | 该协议不启用，例如不向这个进程发构建请求 |
| 文档格式版本 | 各文档自己的 `schemaVersion` 或 `version` 字段 | Core | 解析失败 |

能力版本决定**能不能安装**；协议版本决定**进程启动后能说什么**。进程协议没有独立的版本，它的版本就是拥有它的能力的版本，宿主给出的列表来自 Core 对该能力的支持表。

以后的变化遵循契约的规则：

- 先在 API-01–45 所属领域复用和兼容扩展。插件、语言服务器、构建工具等特有需求不得提升任何系统 API 版本；公共、非特有的变化也只有在兼容扩展无法安全表达时才可提出升版，见 [API PR 提交指南](../guides/plugin-api-pr-guide.zh-CN.md#3-api-版本怎么处理)。
- 确需引入新版本时，只涉及拥有公共变化的版本，清单段与所属协议保持一致；其他插件继续选择原来所需的已有版本，不回退或删除已有的 `1`、`2` 等版本。
- 已发布的能力版本不改变含义，宿主一直支持它。
- 插件只声明自己用到的能力，每个能力取能覆盖它用法的**最低**版本。没用到新内容就提高版本，只会让旧宿主装不上。
- 把插件改到新的能力版本必须发新的插件版本；市场索引保留上一个旧要求的版本，旧宿主仍有版本可装。
- 支持某个版本的宿主先发布，声明它的插件后发布。

### 插件 API 版本与清单格式

| 版本 | 内容 | Core | Lithe 桌面端 | 详见 |
| --- | --- | --- | --- | --- |
| `pluginAPIVersion` `0` | 基础字段：`schemaVersion`、`id`、`displayName`、`version`、`vendor`、`permissions`、`activationEvents`、`requires`、`requiresTools`；同时是 `litheLogging` 的版本。其他取值一律被拒绝 | ✅ | ✅ | [清单与打包](domains/manifest.md)、[Versioning](../contract/v1/README.md#versioning) |
| `schemaVersion` `0` | `plugin.json` 的文件格式；其他取值是 `plugin.schema.unsupported` | ✅ | ✅ | [`plugin-manifest.schema.json`](../contract/v1/plugin-manifest.schema.json) |

### 能力版本（`requires`）

每一行是一个能力。`requires` 必须**恰好**列出清单用到的能力：漏一个或多列一个都是 `plugin.manifest.invalid`；每个能力的值是能覆盖插件实际用法的已有最低版本，按下表选择 `0`、`1`、`2` 等取值。启动进程（[Process start](../contract/v1/README.md#process-start)）和可执行文件解析（[Executable resolution](../contract/v1/README.md#executable-resolution)）属于基础契约，不是能力；写 `requires.serverProcess` 会像未知能力一样被拒绝。

| 版本 | 内容 | Core | Lithe 桌面端 | 详见 |
| --- | --- | --- | --- | --- |
| `languages` `0` | `languages[]`：语言 ID、文件扩展名，以及包内 TextMate [`grammar` 与 `configuration`](../contract/v1/README.md#grammars-and-editor-configuration)；宿主从包里读取并在编辑器里应用，不启动进程 | ✅ | ✅ | [语言](domains/languages.md) |
| `packageTrust` `0` | `vendor.bundledSignatureRequirement`：随宿主发布的发布者签名插件副本按来源信任 | ✅ | 未声明 | [包信任](domains/package-trust.md)、[Trust](../contract/v1/README.md#trust) |
| `languageServers` `0` | `languageServers[]`（启动字段按[启动进程](../contract/v1/README.md#process-start)），包括[`workspaceConfiguration`](../contract/v1/README.md#workspace-configuration)、[`indexingExclusions`](../contract/v1/README.md#indexing-exclusions)和[插件自有服务器的会话字段](../contract/v1/README.md#plugin-owned-sessions) | ✅ | ✅¹ | [语言](domains/languages.md)、[Language servers](../contract/v1/README.md#language-servers) |
| `languageServers` `1` | 在 `0` 之上加 `languageServers[].executesProjectCode`：声明 `false` 的服务器可以在未信任的工作区启动；不写时按 `true`，只在信任后启动 | ✅ | 配套宿主接入后声明 | [工作区信任](../contract/v1/README.md#workspace-trust)、[Language servers](../contract/v1/README.md#language-servers) |
| `executionProviders` `0` | `executionProviders[]`：用声明的命令运行和发现测试 | ✅ | 未声明 | [语言](domains/languages.md)、[Execution providers](../contract/v1/README.md#execution-providers) |
| `settings` `0` | `settings[]`、`settingActions[]` 与 [`settingRegions[]`](../contract/v1/README.md#settings-regions)（设置页上的搜索关键词和插件视图），含[放置位置、作用域、生效方式、页面按钮](../contract/v1/README.md#placement-scope-effect-and-page-buttons) | ✅ | ✅¹ | [插件设置](domains/settings.md)、[Plugin settings](../contract/v1/README.md#plugin-settings) |
| `sourceSettings` `0` | 真实配置来源表单、编译器页、私有暂存与显式保存 | ✅ | ✅ | [Source-backed settings editors](../contract/v1/README.md#source-backed-settings-editors) |
| `sourceSettings` `1` | 在 `0` 之上加：模块列表布局 `sidebar`（来源可用 `parent` 嵌套）、字段 `section`（标签页或小标题）、有序类型化条目列表 `entryList`（添加菜单、文件/目录选择器、可选项、按条目的属性列） | ✅ | ✅ | [Entry lists](../contract/v1/README.md#source-backed-settings-editors) |
| `ui` `0` | [`ui`](../contract/v1/README.md#host-owned-workbench-ui)：文本、[包内网页](../contract/v1/README.md#web-content)和[插件视图](../contract/v1/README.md#plugin-views)的工具窗口、设置区域里的插件视图、命令，以及[不打开工具窗口的后端命令](../contract/v1/README.md#backend-only-commands)；视图函数的结果由 Core 命令 `plugins.ui.applyResult` 校验，形状见 [`plugin-ui.schema.json`](../contract/v1/plugin-ui.schema.json) | ✅ | ✅¹ | [界面](domains/ui.md) |
| `buildSystems` `0` | 不带 `provider` 的 [`buildSystems[]`](../contract/v1/README.md#build-systems)：检测、选项、项目模型、任务、运行入口、测试、诊断、依赖、同步和[声明式项目准备](../contract/v1/README.md#declarative-project-preparation) | ✅ | ✅¹ | [声明式构建系统](domains/build-systems.md) |
| `buildSystems` `1` | 新增 [命令式测试发现](../contract/v1/README.md#test-discovery)，复用声明的构建工具和测试选择器 | ✅ | 待宿主声明 | [声明式构建系统](domains/build-systems.md) |
| `buildSystems` `2` | 构建提供者的应用运行声明可使用 `debug.configurationType`，包括按源文件发现的入口 | ✅ | 待宿主接入 | [构建提供者](domains/build-providers.md) |
| `buildProviders` `0` | `buildSystems[].provider`：[构建提供者](../contract/v1/README.md#build-providers)，可以是自有进程或共享语言服务器；说 `litheBuild`，包含任务执行、测试执行与发现、运行准备、原生调试准备、原生配置、内联测试报告、语义测试选择器、类型化运行选项和注册表连接调试 | ✅ | ✅¹ | [构建提供者](domains/build-providers.md) |
| `buildProviders` `1` | 在 `0` 之上加：运行声明 `entrypoints: true`（入口运行，不需要目标），提供者用 `lithe/build/runEntrypoints` 回答一个源文件里可运行的入口，宿主把它保存为运行配置并按入口启动 | ✅ | ✅ | [Run entrypoints](../contract/v1/README.md#run-entrypoints-buildproviders-1) |
| `buildModelInputs` `0` | `buildSystems[].modelSharing` 与 `modelInputs`：[已启用工作区插件之间共享的只读模型输入](../contract/v1/README.md#optional-read-only-model-inputs)（可选） | ✅ | 未声明 | [构建提供者](domains/build-providers.md) |
| `runConfigurationTypes` `0` | `buildSystems[].runConfigurationTypes`：插件声明的运行配置类型（如 Go Build、Go Test），宿主按声明的字段画编辑器，Core 用 `build.runConfigurationPlan` 把保存的配置展开成命令行；`buildSystems[].run[]` 也可通过 `configurationType` 与 `values` 把模型发现的目标物化为同一声明类型的生成配置（共用分组、图标、表单与启动计划）；所有运行配置共用“允许多个实例”开关 | ✅ | ✅¹ | [Run configuration types](../contract/v1/README.md#run-configuration-types) |
| `beforeLaunchTasks` `0` | `buildSystems[].beforeLaunchTasks`：插件声明的启动前任务（如“运行 Go 命令”），列在运行配置“启动前”的“添加新任务”菜单里；宿主按声明的字段画任务表单，Core 用 `runConfig.checkBeforeLaunchTask` 校验值、`build.beforeLaunchTaskPlan` 在拥有这个步骤列表的配置的工作目录里展开命令行 | ✅ | ✅ | [Before-launch tasks](../contract/v1/README.md#before-launch-tasks) |
| `vcsProviders` `0` | [`vcsProviders[]`](../contract/v1/README.md#vcs-providers)；说 `litheVcs` | ✅ | ✅¹ | [版本控制提供者](domains/vcs.md) |
| `debugAdapters` `0` | [`debugAdapters[]`](../contract/v1/README.md#debug-adapters)：独立适配器、语言服务器内的适配器、[远程附加](../contract/v1/README.md#remote-attach)、参数和环境变量、[`features` 与 `defaults`](../contract/v1/README.md#adapter-features-and-defaults) | ✅ | ✅ | [调试适配器](domains/debug-adapters.md) |
| `managedRuntimes` `0` | 固定归档、插件后端资格检查、跨版本缓存与安装前准备；权限 `runtimes.install` | ✅ | ✅ | [Managed runtimes](../contract/v1/README.md#managed-runtimes) |
| `managedRuntimes` `1` | 在 `0` 基础上允许每个平台归档声明最多 8 个 HTTPS `mirrors` 镜像地址，不改变 `cacheKey` | ✅ | 配套宿主接入后声明 | [Managed runtimes](../contract/v1/README.md#managed-runtimes) |
| `commandInstallers` `0` | [`commandInstallers[]`](../contract/v1/README.md#command-installers)：用插件已依赖的工具安装 `systemCommand` 启动或 Agent 工具缺的裸命令（Agent 工具为 0 内的补充），装到 Lithe 管理的目录（`managed`）或工具默认位置（`toolDefault`），用户确认后才运行 | ✅ | ✅ | [工具链](domains/toolchains.md#安装缺失的命令) |
| `commandInstallers` `1` | 在 `0` 基础上新增[下载安装](../contract/v1/README.md#download-installers)：`download` 固定上游版本和每个平台的 HTTPS 归档（SHA-256、`zip`/`tar.gz`、可选镜像和 `stripPrefix`），宿主下载、校验、解压到 Lithe 管理的目录，用户确认版本和地址后才下载；没有当前平台归档的安装不提供 | ✅ | 配套宿主接入后声明 | [工具链](domains/toolchains.md#安装缺失的命令) |
| `outputLinkMatchers` `0` | [`outputLinkMatchers[]`](../contract/v1/README.md#output-link-matchers)：插件声明的匹配规则让 Run 和测试控制台的输出出现链接；Core 负责匹配，`resolve` 函数在点击时才调用 | ✅ | ✅ | [语言](domains/languages.md) |
| `projectGenerators` `0` | [`projectGenerators[]`](../contract/v1/README.md#project-generators)：新建项目窗口里的条目，含 [`tool` 字段](../contract/v1/README.md#tool-fields) | ✅ | ✅ | [项目生成器](domains/project-generators.md) |
| `backend` `0` | [`backend`](../contract/v1/README.md#plugin-backend)：插件自己的长驻进程，带或不带页面启动，按权限提供宿主服务，说 `litheFunctions` | ✅ | ✅¹ | [插件后端与插件函数](domains/backend.md) |
| `agents` `0` | [`agents[]`](../contract/v1/README.md#agents)：用户自己安装的 Agent CLI 的原生会话（后端翻译 CLI 自己的协议，Core 启动进程）、终端形式、更新命令和会话记录；权限 `agents.run`、`agents.native`、`agents.sessions.read`、`agents.usage.read`，激活事件 `onAgent:<id>`；`acp` 只校验、不运行。Agent 资源库的 `configuration` 声明和权限 `agents.configuration` 是 0 内的补充：不认识它们的 Core 以 `plugin.manifest.invalid` 拒绝声明了它们的清单，也不回答 `agentLibrary.*` 命令；提示附件（`agents.prompt` 的 `attachments`）和 `native.imageTypes` 也是 0 内的补充：不认识它们的 Core 同样拒绝声明了 `imageTypes` 的清单，也拒绝带 `attachments` 的 `agents.prompt`；`configuration.providers`（模型与模型供应商）和 `agentLibrary.read` 的筛选排序参数也是 0 内的补充：不认识它们的 Core 以 `plugin.manifest.invalid` 拒绝声明了 `providers` 的清单，以 `agents.invalidPayload` 拒绝带筛选参数的 `agentLibrary.read`，也不回答 `agentProviders.*` 命令；`configuration.providers.listKeptBy`、修改里的 `key`/`clearKey`/`model`、快照的 `keySet`/`model` 和 `agentProviders.restore` 同属这项补充；资源库修改前的备份、`agentLibrary.read` 的 `backup` 和对不声明 `providers` 的 Agent 的 `agentProviders.restore` 是其后的补充：旧 Core 只备份 `agentProviders.apply` 的修改，不回答这个 `backup`，并以 `agentProviders.notDeclared` 拒绝这种恢复；指令文件只写 Lithe 的块、指令集的 `on` 与 `agents`、`save` 回答的 `instructions`、`agentLibrary.apply` 的 `import` 和恢复回答的 `unfollowed` 是其后的补充；`terminal.resumeArguments`、`scan` 的 `threads`、`agentSessions.resume`/`export`/`subagents`、列表的 `resumable` 与分组 `category`、搜索的 `snippets` 也是 0 内的补充：不认识它们的 Core 以 `plugin.manifest.invalid` 拒绝声明了 `resumeArguments` 的清单，不向 `scan` 要 `threads`，也不回答这三个命令；插件在 `providers` 快照里列出的模型（`models`、`efforts`、`speeds`、`effort`、`speed`、`modelMenu`、`targets.modelMenu`）、操作 `setEffort`、`setSpeed`、`setModelMenu` 和 `setModel` 的 `effort`、`speed`，以及命令 `agentProviders.showModels`、`agentProviders.readModelSettings`、`agentProviders.applyModelSettings` 是其后的补充；`configuration.mcpServers`、资源库 MCP 服务器的环境变量与请求头（值只写不读）、备注、开关、`pausedAgents`、禁用的工具、超时和图标，`configuration.read` 报告的值、开关、禁用的工具和超时，`edit` 的服务器按声明带这些字段，`agentLibrary.apply` 的服务器 `import`、`agentLibrary.parseServers`，以及 `agentLibrary.read` 的 `directory`、`stateDetails`、`found` 和 `mcpServerSupport` 是其后的补充；Agent 的 `latestVersion`（查 CLI 最新版本的后端函数，安装审查列为 `agentLatestVersion`）、`install`（安装说明页）、`agents.catalog` 的 `checksLatestVersion` 与 `install`，以及命令 `agents.cliVersions` 是其后的补充；`agentPlans.*` 命令（保存、改名、删除、预览、应用方案和判断当前方案）是其后的补充；`configuration.providers` 的 `editsHeaders`、`probe`、`probes`，快照的供应商预设 `presets` 和供应商的 `headers`，`addProvider`、`updateProvider` 的 `headers`，以及命令 `agentProviders.fetchModels`、`agentProviders.testConnection` 是其后的补充；Agent 的 `usage` 声明、`scan` 调用的 `account`、`purpose`、`cancelled`、`toolUses`、`agentSessions.configure` 的 `dataDirectory`、`agentSessions.stats` 的账号和用途分组筛选、`sessions` 与 `messages`、`agentSessions.calls` 的 `context`、`generation`、`size`，以及 `agentUsage.*` 命令是其后的补充；资源库技能的 `agentLibrary.createSkill`、`agentLibrary.readSkill`、`agentLibrary.writeSkill`、`agentLibrary.checkSkillSources`、`agentLibrary.reinstallSkill`，`agentLibrary.importSkill {directory}` 记下的来源（`sources.json`，`agentLibrary.read` 技能的 `source`）和技能的备份是其后的补充；资源库 Hook 的 `name`、`description` 和通用事件，`configuration.hooks`，`agentLibrary.read` 的 `portableHookEvents`、`hookSupport` 和 Agent Hook 的 `portable`，`agentLibrary.apply` 按 `id` 移除 Hook，以及原因码 `agentLibrary.hooksNotDeclared`、`agentLibrary.unsupportedMatcher` 是最后的补充，对插件没有新要求 | ✅ | 待宿主接入 | [Agent](domains/agents.md) |
| `toolDefinitions` `0` | `toolDefinitions[]`：[工具身份、布局、发现和四层候选](../contract/v1/toolchains/README.md) | ✅ | ✅¹ | [工具链](domains/toolchains.md) |
| `toolDefinitions` `1` | 在 `0` 之上加：工具定义的 `category`（设置页「工具链」里的分组）和 `audience`（`plugin` 表示插件自用的运行时，单独放在最后一组），只影响显示位置 | ✅ | 未声明 | [Settings list](../contract/v1/toolchains/README.md#settings-list) |
| `toolchainProviders` `0` | `toolchainProviders[]`：[提供者声明和按权限校验应答](../contract/v1/toolchains/README.md)；说 `litheToolchains` | ✅ | ✅ | [工具链](domains/toolchains.md) |
| `toolchainProviders` `1` | 权限和 authority 错误改为独立号码 `-32082`、`-32083`，稳定字符串码不变；版本 0 保留旧码 | ✅ | 未声明 | [工具链](domains/toolchains.md) |
| `pluginFunctions` `0` | 清单顶层 [`pluginFunctions`](../contract/v1/README.md#cross-plugin-calls)：导出的函数（`exports`）和要调用的其他插件函数（`calls`）；不授予任何清单权限，调用经 Core 中转 | ✅ | ✅¹ | [插件后端与插件函数](domains/backend.md) |
| `keymapImportProviders` `0` | `keymapImportProviders[]`：[独立的快捷键导入提供者](../contract/v1/README.md#shortcut-import-providers-core-foundation)；说 `litheKeymapImport` | ✅ | 未声明 | [快捷键导入](domains/keymap-import.md) |

¹ 桌面端声明了这个能力，但其中有些部分还没有界面：对应的部分没有按钮、菜单或窗口，插件照常安装，也不会因此失败。尚未呈现的部分以桌面端源码里 `Declared()` 上方的注释为准（[`pluginhost.go`](https://github.com/1lck/Lithe-IDEA/blob/main/desktop/internal/pluginhost/pluginhost.go)）：

- 插件的 `foldingRange` 提供者未路由；语言服务器的诊断、补全、悬停、签名帮助、代码操作、内嵌提示、定义、引用、重命名、格式化、文档符号、文档链接和语义高亮均已呈现，`{kind: "tool"}` 启动按工作区工具链解析。
- `systemCommand` 启动的命令查找只读 `PATH` 和插件已安装的受管命令目录；依赖项目工具链或用户覆盖的启动应使用 `tool` 启动。
- 构建提供者的模型输入、原生配置、内联测试报告和运行期调试；构建系统的实例选项和任务准备。
- 插件声明的运行配置类型只能运行，不能调试。
- 不属于任何工具窗口的 `ui` 命令。
- VCS 提供者的逐行追溯（annotation）、文件历史、文件操作、元数据监听、认证、历史提交差异、项目树与编辑器行号栏状态，以及 `lithe/vcs/execution` 控制台输出。
- 后端宿主服务：包含 API-06–08 Core 与桌面改动的构建在窗口附着后提供本地磁盘 `workspace/readDirectory`、`stat`、`readFile`、`watch`、`findFiles`、`findText`；远程工作区明确拒绝，旧构建不提供。`preview/openHTML` 尚未注册，请求这些权限的插件被拒绝。`workspace/getHostPaths` 也尚未注册，`supports` 返回 false；它和 `listContexts` 共用 `workspace.metadata`，所以声明该权限的插件不会因此被拒绝，见[远程工作区](../guides/plugin-backend-remote-workspaces.md)。运行期以 `lithe/host/getCapabilities` 的返回为准，见 [API 总表](api-catalog.md)。

### 进程协议版本

这些协议在进程启动时协商，不写进清单。宿主在 `initialize` 的 `capabilities.experimental.<协议>` 里给出 `{ "versions": [0] }`，后端回答 `{ "version": 0 }`。回答了宿主没给出的版本，或格式不对，该协议整个不启用。每个协议的版本就是拥有它的能力的版本。

| 版本 | 内容 | Core | Lithe 桌面端 | 详见 |
| --- | --- | --- | --- | --- |
| `litheFunctions` `0`（`backend`） | 插件函数：注册、撤回、调用、结果、进度、取消；宿主服务 `lithe/host/*`（凭据、工作区上下文与能力发现、宿主通知、公共文档/文件/窗口方法、插件自有原生终端、独立编辑器动作、编辑器语言功能 Provider、运行与调试会话、语言服务器方法、内容提供者，以及由 Core 回答的 Agent 原生会话 `agents/write`、`agents/report`、`agents/usage` 和 `agents/did*` 通知）；跨插件调用 `functions/providers`、`functions/invoke`。提供给插件拥有的会话 | ✅ | ✅¹ | [Plugin functions](../contract/v1/README.md#plugin-functions) |
| `litheBuild` `0`（`buildProviders`） | `lithe/build/*`：模型与依赖、任务执行、测试执行与发现、运行准备、原生调试准备、只读模型输入、原生配置、内联测试报告、语义测试选择器、类型化运行选项、注册表连接调试。提供给构建提供者 | ✅ | ✅¹ | [Build providers](../contract/v1/README.md#build-providers) |
| `litheBuild` `1`（`buildProviders`） | 在 `0` 之上加 `lithe/build/runEntrypoints`：按源文件找运行入口 | ✅ | ✅ | [Run entrypoints](../contract/v1/README.md#run-entrypoints-buildproviders-1) |
| `litheVcs` `0`（`vcsProviders`） | VCS 提供者的能力和请求（`lithe/vcs/*`）。提供给 VCS 提供者 | ✅ | ✅¹ | [VCS providers](../contract/v1/README.md#vcs-providers) |
| `litheToolchains` `0`、`1`（`toolchainProviders`） | `toolchains/query`；后端从声明的提供者中选出子集。提供给声明了工具链提供者的插件会话 | ✅ | 版本 `0` | [Provider backend negotiation](../contract/v1/toolchains/README.md#provider-backend-negotiation) |
| `litheKeymapImport` `0`（`keymapImportProviders`） | 后端从声明的提供者中选出要启用的子集；`lithe/keymap/import`。提供给声明了 `keymapImportProviders` 的插件会话 | ✅ | 未声明 | [Shortcut import](../contract/v1/README.md#shortcut-import-providers-core-foundation) |
| `litheLogging` `0`（`pluginAPIVersion`） | 结构化诊断通知 `lithe/log`；官方 SDK 要求宿主提供它，否则拒绝初始化。提供给每个插件拥有的进程 | ✅ | ✅ | [Structured diagnostics](../contract/v1/README.md#structured-plugin-diagnostics) |

- `litheFunctions` 的宿主服务不靠版本号区分：后端调用 `lithe/host/getCapabilities` 得到宿主此刻注册了哪些方法，并受权限约束。新增宿主方法、通知或可选字段不需要新版本，见 [Extending the host services](../contract/v1/README.md#extending-the-host-services)。
- 构建提供者（`litheBuild`）里宿主不呈现的部分按上面的脚注¹处理：后端可以实现，宿主不会调用。
- 插件私有函数不需要清单字段，增删它们不改变任何版本。

### 文档格式版本

| 版本 | 内容 | Core | Lithe 桌面端 | 详见 |
| --- | --- | --- | --- | --- |
| 市场索引 `schemaVersion` `0` | 市场来源的索引文件 | ✅ | ✅ | [`plugin-index.schema.json`](../contract/v1/plugin-index.schema.json)、[插件市场](domains/marketplace.md) |
| 构建模型 `litheBuildModel`、依赖树 `litheDependencies`、测试结果 `litheTestResults`、测试发现 `litheTestDiscovery` 的 `version` `0` | 规范构建文档 | ✅ | ✅¹ | [Model and outputs](../contract/v1/README.md#model-and-outputs)、[Test discovery](../contract/v1/README.md#test-discovery) |
| 原生构建配置 `litheBuildConfiguration`、`litheConfigurationEdit` 的 `version` `0` | 基于真实来源的原生配置文档 | ✅ | 尚未呈现¹ | [Optional native configuration](../contract/v1/README.md#optional-native-configuration) |
| `modelInputs` 快照的 `version` `0` | 共享给其他工作区插件的只读模型输入 | ✅ | 未声明（`buildModelInputs`） | [Optional read-only model inputs](../contract/v1/README.md#optional-read-only-model-inputs) |
| `plugins.editorActions.decode` 请求的 `version` `0` | Core 命令的请求版本；必填，Core 只接受 `0` | ✅ | 尚未呈现¹ | [Independent editor actions](../contract/v1/README.md#independent-editor-actions) |
| 插件网页桥 `window.lithe.version` `0` | 包内网页可见的桥版本（`bridgeVersion`） | ✅ | ✅ | [Web content](../contract/v1/README.md#web-content) |
| 启动计划里的 `backend.version` | 取清单的 `requires.backend`，即 `0` | ✅ | ✅ | [Plugin backend](../contract/v1/README.md#plugin-backend) |

导出或调用的插件函数的 `version`（1 到 1000）不是契约版本：它归导出该函数的插件所有。

### 官方 SDK

Node.js SDK 0.5.0、Java SDK 0.5.0、Rust SDK 0.4.0 和还没发布的 Go SDK 说的是版本 `0` 的协议；`main` 上的 Node.js 和 Java SDK 源码另外支持 `litheBuild` `1`（`lithe/build/runEntrypoints`），`main` 上的 Rust SDK 源码新增了 `litheBuild` `0` 和 `1`，都回答宿主提供的最新版本，随下一次 SDK 发布提供；各 SDK 封装哪些协议见契约的 [Official backend SDK](../contract/v1/README.md#official-backend-sdk) 和各自的 [Node.js](../sdk/node/README.md)、[Java](../sdk/java/README.md)、[Rust](../sdk/rust/README.md)、[Go](../sdk/go/README.md) README。Node.js、Rust 的发布入口在 [Lithe-core-rust 的 Releases](https://github.com/Lithe-IDEA/Lithe-core-rust/releases)；Java SDK 按[获取说明](../sdk/java/README.md#getting-the-sdk)固定 Core commit 引入源码；Go SDK 不放 Releases，用 `go get` 按模块标签 `shared/plugins/sdk/go/v<版本>` 获取。新插件优先用 Rust 或 Go SDK，理由见[插件开发总览](../README.md)。

---

## English

This page puts every version number a plugin meets in one place: `pluginAPIVersion`, the manifest format, the capabilities, the process protocols, and the document formats. **Each series starts at `0`; choose existing `1`, `2`, or later entries from the table and the target host's actual support rather than forcing every value to `0`.** The normative text is [Versioning](../contract/v1/README.md#versioning), [Capabilities](../contract/v1/README.md#capabilities), [Host capabilities](../contract/v1/README.md#host-capabilities), and [Publishing](../contract/v1/README.md#publishing) in [`contract/v1/README.md`](../contract/v1/README.md). Where this page disagrees with the contract, the contract wins; please report it in the [Lithe-core-rust issues](https://github.com/Lithe-IDEA/Lithe-core-rust/issues).

The Core column follows the Core source on this repository's `main` (`SUPPORTED_CAPABILITIES` in [`capabilities.rs`](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/rust/crates/plugin-model/src/capabilities.rs), `SUPPORTED_PLUGIN_API_VERSIONS` in [`plugin-manifest/src/lib.rs`](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/rust/crates/plugin-manifest/src/lib.rs)); the Lithe desktop column follows the desktop client's [declarations and notes](https://github.com/1lck/Lithe-IDEA/blob/main/desktop/internal/pluginhost/pluginhost.go). Validating a capability is not running it: the marketplace offers only versions whose requirements the host declares.

### Four kinds of version

| Version | Where it is written | Who checks it | When it is not met |
| --- | --- | --- | --- |
| Plugin API version `pluginAPIVersion` | `plugin.json` | Core | `plugin.api.unsupported` with `field: "pluginAPIVersion"` |
| Capability version `requires.<capability>` | `plugin.json` (required) | Core's support table, intersected with the host's `hostCapabilities` | `plugin.api.unsupported` with `field: "requires.<capability>"`; the marketplace does not offer that plugin version |
| Process protocol version `experimental.lithe*` | Not in the manifest; negotiated in LSP `initialize` when the process starts | The host offers a list, the backend picks one | The protocol is not enabled, for example no build request goes to that process |
| Document format version | The document's own `schemaVersion` or `version` field | Core | Decoding fails |

A capability version decides **whether a plugin installs**; a protocol version decides **what a running process can say**. A process protocol has no version of its own: its version is that of the capability that owns it, and the host's offer comes from Core's support table for that capability.

Future changes follow the contract's rules:

- Reuse and compatibly extend the appropriate API-01–45 domain first. A requirement specific to a plugin, language server, or build tool must not raise any system API version. Even a public, non-specific change may propose a new version only when compatible extensions cannot express it safely; see the [API PR guide (Chinese)](../guides/plugin-api-pr-guide.zh-CN.md#3-api-版本怎么处理).
- A necessary new version affects only the owner of that public change, with its manifest section and protocol kept together. Other plugins retain the existing versions they need; existing `1`, `2`, or later versions are not reset or removed.
- A released capability version never changes meaning, and hosts keep supporting it.
- A plugin declares only the capabilities it uses, each at the **lowest** version that covers its use. Raising one without using what it adds only cuts off older hosts.
- Moving a plugin to a new capability version needs a new plugin version; the index keeps the last version with the previous requirements so older hosts still have one to install.
- A host release that supports a version ships before any plugin that declares it.

### Plugin API version and manifest format

| Version | Content | Core | Lithe desktop | See |
| --- | --- | --- | --- | --- |
| `pluginAPIVersion` `0` | The base fields: `schemaVersion`, `id`, `displayName`, `version`, `vendor`, `permissions`, `activationEvents`, `requires`, `requiresTools`; also the version of `litheLogging`. Any other value is refused | ✅ | ✅ | [Manifest and packaging](domains/manifest.md), [Versioning](../contract/v1/README.md#versioning) |
| `schemaVersion` `0` | The file format of `plugin.json`; any other value is `plugin.schema.unsupported` | ✅ | ✅ | [`plugin-manifest.schema.json`](../contract/v1/plugin-manifest.schema.json) |

### Capability versions (`requires`)

Each row is one capability. `requires` lists **exactly** the capabilities a manifest uses: leaving one out or listing an unused one is `plugin.manifest.invalid`; each value is the lowest existing version that covers the plugin's actual use, selected from the `0`, `1`, `2`, or later entries below. [Process start](../contract/v1/README.md#process-start) and [Executable resolution](../contract/v1/README.md#executable-resolution) belong to the base contract and are not capabilities; `requires.serverProcess` is refused like any unknown capability.

| Version | Content | Core | Lithe desktop | See |
| --- | --- | --- | --- | --- |
| `languages` `0` | `languages[]`: language IDs, file extensions, and packaged TextMate [`grammar` and `configuration`](../contract/v1/README.md#grammars-and-editor-configuration); the host reads them from the package and applies them in the editor without starting a process | ✅ | ✅ | [Languages](domains/languages.md) |
| `packageTrust` `0` | `vendor.bundledSignatureRequirement`: origin-scoped trust for a host-sealed bundled copy of a publisher-signed plugin | ✅ | Not declared | [Package trust](domains/package-trust.md), [Trust](../contract/v1/README.md#trust) |
| `languageServers` `0` | `languageServers[]` (launch fields as in [Process start](../contract/v1/README.md#process-start)), including [`workspaceConfiguration`](../contract/v1/README.md#workspace-configuration), [`indexingExclusions`](../contract/v1/README.md#indexing-exclusions) and the [session fields for a plugin's own server](../contract/v1/README.md#plugin-owned-sessions) | ✅ | ✅¹ | [Languages](domains/languages.md), [Language servers](../contract/v1/README.md#language-servers) |
| `languageServers` `1` | Extends `0` with `languageServers[].executesProjectCode`: a server that declares `false` starts in an untrusted workspace; absent means `true`, so it starts only after trust | ✅ | Declared with companion host integration | [Workspace trust](../contract/v1/README.md#workspace-trust), [Language servers](../contract/v1/README.md#language-servers) |
| `executionProviders` `0` | `executionProviders[]`: run and discover tests through the declared commands | ✅ | Not declared | [Languages](domains/languages.md), [Execution providers](../contract/v1/README.md#execution-providers) |
| `settings` `0` | `settings[]`, `settingActions[]`, and [`settingRegions[]`](../contract/v1/README.md#settings-regions) (search keywords and plugin views on settings pages), with [placement, scope, effect, and page buttons](../contract/v1/README.md#placement-scope-effect-and-page-buttons) | ✅ | ✅¹ | [Plugin settings](domains/settings.md), [Plugin settings](../contract/v1/README.md#plugin-settings) |
| `sourceSettings` `0` | Native source forms, compiler pages, private staging and explicit Save | ✅ | ✅ | [Source-backed settings editors](../contract/v1/README.md#source-backed-settings-editors) |
| `sourceSettings` `1` | Adds to `0`: the `sidebar` module-list layout with sources nested by `parent`, field `section`s shown as tabs or subheadings, and ordered typed `entryList`s with an add menu, file and folder pickers, offered choices and per-entry attribute columns | ✅ | ✅ | [Entry lists](../contract/v1/README.md#source-backed-settings-editors) |
| `ui` `0` | [`ui`](../contract/v1/README.md#host-owned-workbench-ui): text, [web](../contract/v1/README.md#web-content), and [plugin view](../contract/v1/README.md#plugin-views) tool windows, plugin views in settings regions, commands, and [backend-only commands](../contract/v1/README.md#backend-only-commands) without a tool window; the Core command `plugins.ui.applyResult` checks view function results, shaped as in [`plugin-ui.schema.json`](../contract/v1/plugin-ui.schema.json) | ✅ | ✅¹ | [UI](domains/ui.md) |
| `buildSystems` `0` | [`buildSystems[]`](../contract/v1/README.md#build-systems) without `provider`: detection, options, project model, tasks, run entries, tests, diagnostics, dependencies, sync, and [declarative preparation](../contract/v1/README.md#declarative-project-preparation) | ✅ | ✅¹ | [Declarative build systems](domains/build-systems.md) |
| `buildSystems` `1` | Adds [command test discovery](../contract/v1/README.md#test-discovery) using the declared build tool and the existing test selectors | ✅ | Pending host declaration | [Declarative build systems](domains/build-systems.md) |
| `buildSystems` `2` | Allows build provider application runs to declare `debug.configurationType`, including source entrypoints | ✅ | Pending host integration | [Build providers](domains/build-providers.md) |
| `buildProviders` `0` | `buildSystems[].provider`: [build providers](../contract/v1/README.md#build-providers), in their own process or a shared language server; they speak `litheBuild`, which covers task execution, test execution and discovery, run preparation, native debug preparation, native configuration, inline test reports, semantic test selectors, typed run options, and registry connection debugging | ✅ | ✅¹ | [Build providers](domains/build-providers.md) |
| `buildProviders` `1` | Adds to `0`: run declarations with `entrypoints: true` (entrypoint runs, without a target); the provider answers `lithe/build/runEntrypoints` with the runnable entrypoints of one source file, which the host saves as run configurations and starts | ✅ | ✅ | [Run entrypoints](../contract/v1/README.md#run-entrypoints-buildproviders-1) |
| `buildModelInputs` `0` | `buildSystems[].modelSharing` and `modelInputs`: [optional read-only model inputs](../contract/v1/README.md#optional-read-only-model-inputs) shared between enabled workspace plugins | ✅ | Not declared | [Build providers](domains/build-providers.md) |
| `runConfigurationTypes` `0` | `buildSystems[].runConfigurationTypes`: run configuration types a plugin declares (such as Go Build and Go Test); the host draws the editor from the declared fields and Core expands a saved configuration into a command line with `build.runConfigurationPlan`; `buildSystems[].run[]` may also specify `configurationType` and `values` so discovered targets materialize generated configurations of a declared type; every run configuration shares the Allow multiple instances switch | ✅ | ✅¹ | [Run configuration types](../contract/v1/README.md#run-configuration-types) |
| `beforeLaunchTasks` `0` | `buildSystems[].beforeLaunchTasks`: before-launch tasks a plugin declares (such as Run Go Command), listed in the Add New Task menu of a run configuration's Before Launch list; the host draws the task's form from the declared fields, Core checks the values with `runConfig.checkBeforeLaunchTask` and expands the command line with `build.beforeLaunchTaskPlan` in the working directory of the configuration whose list names the step | ✅ | ✅ | [Before-launch tasks](../contract/v1/README.md#before-launch-tasks) |
| `vcsProviders` `0` | [`vcsProviders[]`](../contract/v1/README.md#vcs-providers); they speak `litheVcs` | ✅ | ✅¹ | [VCS providers](domains/vcs.md) |
| `debugAdapters` `0` | [`debugAdapters[]`](../contract/v1/README.md#debug-adapters): standalone adapters, adapters inside a language server, [remote attach](../contract/v1/README.md#remote-attach), arguments and environment, [`features` and `defaults`](../contract/v1/README.md#adapter-features-and-defaults) | ✅ | ✅ | [Debug adapters](domains/debug-adapters.md) |
| `managedRuntimes` `0` | Pinned archives, plugin-owned qualification, version-independent cache and install preflight; permission `runtimes.install` | ✅ | ✅ | [Managed runtimes](../contract/v1/README.md#managed-runtimes) |
| `managedRuntimes` `1` | Extends `0` with up to 8 optional HTTPS `mirrors` URLs per platform artifact without changing `cacheKey` | ✅ | Declared with companion host integration | [Managed runtimes](../contract/v1/README.md#managed-runtimes) |
| `commandInstallers` `0` | [`commandInstallers[]`](../contract/v1/README.md#command-installers): install a bare command a `systemCommand` launch or an agent's tool lacks (agent tools are an addition within 0) with a tool the plugin already requires, into a directory Lithe manages (`managed`) or the tool's default location (`toolDefault`), only after the user confirms | ✅ | ✅ | [Toolchains](domains/toolchains.md#installing-missing-commands) |
| `commandInstallers` `1` | Extends `0` with [download installers](../contract/v1/README.md#download-installers): `download` pins an upstream version and an HTTPS archive per platform (SHA-256, `zip`/`tar.gz`, optional mirrors and `stripPrefix`); the host downloads, checks and extracts it into a directory Lithe manages, only after the user confirms the version and URL; an installer without an archive for the platform is not offered | ✅ | Declared with companion host integration | [Toolchains](domains/toolchains.md#installing-missing-commands) |
| `outputLinkMatchers` `0` | [`outputLinkMatchers[]`](../contract/v1/README.md#output-link-matchers): plugin-declared patterns that turn Run and Test console output into links; Core does the matching, and the `resolve` function is called only on click | ✅ | ✅ | [Languages](domains/languages.md) |
| `projectGenerators` `0` | [`projectGenerators[]`](../contract/v1/README.md#project-generators): entries of the New Project window, including [`tool` fields](../contract/v1/README.md#tool-fields) | ✅ | ✅ | [Project generators](domains/project-generators.md) |
| `backend` `0` | [`backend`](../contract/v1/README.md#plugin-backend): the plugin's own long-lived process, started with or without a page, serving the host services its permissions grant and speaking `litheFunctions` | ✅ | ✅¹ | [Plugin backend and plugin functions](domains/backend.md) |
| `agents` `0` | [`agents[]`](../contract/v1/README.md#agents): native sessions of agent CLIs the user installed (the backend translates the CLI's own protocol and Core starts the process), terminal forms, update commands, and session records; permissions `agents.run`, `agents.native`, `agents.sessions.read`, `agents.usage.read`, activation event `onAgent:<id>`; `acp` is validated but not run. The agent library's `configuration` declaration and the `agents.configuration` permission were added within 0: a Core that does not know them refuses a manifest that declares them with `plugin.manifest.invalid` and answers no `agentLibrary.*` command. Prompt attachments, the `attachments` of `agents.prompt`, and `native.imageTypes` were also added within 0: a Core that does not know them refuses a manifest that declares `imageTypes` the same way, and refuses an `agents.prompt` with `attachments`. `configuration.providers` (models and model providers) and the filter and sort parameters of `agentLibrary.read` were also added within 0: a Core that does not know them refuses a manifest that declares `providers` with `plugin.manifest.invalid`, refuses an `agentLibrary.read` with filters with `agents.invalidPayload`, and answers no `agentProviders.*` command; `configuration.providers.listKeptBy`, the `key`, `clearKey` and `model` of a change, the snapshot's `keySet` and `model`, and `agentProviders.restore` belong to the same addition; the backups before library changes, `backup` in `agentLibrary.read`, and `agentProviders.restore` for an agent without `providers` were added after it: an older Core backs up only what `agentProviders.apply` changes, gives no such `backup`, and refuses such a restore with `agentProviders.notDeclared`; writing only Lithe's block of the instruction file, the sets' `on` and `agents`, the `instructions` a `save` answers, the `import` of `agentLibrary.apply` and the `unfollowed` of a restore were added after that; `terminal.resumeArguments`, `threads` from `scan`, `agentSessions.resume`, `export` and `subagents`, `resumable` and the group `category` of the list, and `snippets` of the search are additions within 0 as well: an older Core rejects a manifest that declares `resumeArguments` with `plugin.manifest.invalid`, never asks `scan` for `threads`, and answers none of the three commands; the models a plugin lists in the `providers` snapshot (`models`, `efforts`, `speeds`, `effort`, `speed`, `modelMenu`, `targets.modelMenu`), the operations `setEffort`, `setSpeed` and `setModelMenu` with the `effort` and `speed` of `setModel`, and the commands `agentProviders.showModels`, `agentProviders.readModelSettings` and `agentProviders.applyModelSettings` were added after that; `configuration.mcpServers`, the environment variables and headers (write-only values), note, switch, `pausedAgents`, tools left out, timeouts and icon of a library MCP server, the values, switch, tools left out and timeouts `configuration.read` reports, the declared fields of a server `edit` receives, the server `import` of `agentLibrary.apply`, `agentLibrary.parseServers`, and the `directory`, `stateDetails`, `found` and `mcpServerSupport` of `agentLibrary.read` were added after that; an agent's `latestVersion` (the backend function that looks up the newest CLI version, an `agentLatestVersion` program of the install review), `install` (the install page), `checksLatestVersion` and `install` in `agents.catalog`, and the command `agents.cliVersions` were added after that; the `agentPlans.*` commands (capturing, renaming, deleting, previewing and applying plans, and telling the plan in use) were added after that; `editsHeaders`, `probe` and `probes` of `configuration.providers`, the snapshot's provider `presets` and a provider's `headers`, the `headers` of `addProvider` and `updateProvider`, and the commands `agentProviders.fetchModels` and `agentProviders.testConnection` were added after that; an agent's `usage` declaration, the `account`, `purpose`, `cancelled` and `toolUses` of `scan` calls, the `dataDirectory` of `agentSessions.configure`, account and purpose grouping and filters, `sessions` and `messages` in `agentSessions.stats`, `context`, `generation` and `size` in `agentSessions.calls`, and the `agentUsage.*` commands were added after that; the library skill commands `agentLibrary.createSkill`, `agentLibrary.readSkill`, `agentLibrary.writeSkill`, `agentLibrary.checkSkillSources` and `agentLibrary.reinstallSkill`, the source `agentLibrary.importSkill {directory}` records (`sources.json`, and `source` of a skill in `agentLibrary.read`) and the backups of skills were added after that; the `name`, `description` and portable events of a library hook, `configuration.hooks`, `portableHookEvents`, `hookSupport` and an agent hook's `portable` in `agentLibrary.read`, removing a hook by `id` with `agentLibrary.apply`, and the reasons `agentLibrary.hooksNotDeclared` and `agentLibrary.unsupportedMatcher` were added last and ask nothing new of plugins | ✅ | Pending host integration | [Agents](domains/agents.md) |
| `toolDefinitions` `0` | `toolDefinitions[]`: [tool identities, layouts, discovery, and four-layer candidates](../contract/v1/toolchains/README.md) | ✅ | ✅¹ | [Toolchains](domains/toolchains.md) |
| `toolDefinitions` `1` | Adds to `0`: a definition's `category` (its group in the settings page's Toolchains list) and `audience` (`plugin` for a runtime a plugin runs for itself, shown in its own last group); display placement only | ✅ | Not declared | [Settings list](../contract/v1/toolchains/README.md#settings-list) |
| `toolchainProviders` `0` | `toolchainProviders[]`: [provider declarations and permission-bound answer validation](../contract/v1/toolchains/README.md); they speak `litheToolchains` | ✅ | ✅ | [Toolchains](domains/toolchains.md) |
| `toolchainProviders` `1` | Distinct permission and authority error numbers `-32082` and `-32083`, with unchanged stable string codes; version 0 retains the legacy numbers | ✅ | Not declared | [Toolchains](domains/toolchains.md) |
| `pluginFunctions` `0` | The manifest's top-level [`pluginFunctions`](../contract/v1/README.md#cross-plugin-calls): the functions the plugin exports (`exports`) and the functions of other plugins it calls (`calls`); grants no manifest permission, and Core relays the calls | ✅ | ✅¹ | [Plugin backend and plugin functions](domains/backend.md) |
| `keymapImportProviders` `0` | `keymapImportProviders[]`: [independent shortcut import providers](../contract/v1/README.md#shortcut-import-providers-core-foundation); they speak `litheKeymapImport` | ✅ | Not declared | [Shortcut import](domains/keymap-import.md) |

¹ The desktop client declares this capability, but some of its parts have no surface yet: the missing part has no button, menu, or window, and the plugin installs and does not fail because of it. The notes above `Declared()` in the desktop source are authoritative for what is not presented ([`pluginhost.go`](https://github.com/1lck/Lithe-IDEA/blob/main/desktop/internal/pluginhost/pluginhost.go)):

- For language servers: a plugin's `foldingRange` provider is not routed; diagnostics, completion, hover, signature help, code actions, inlay hints, definition, references, rename, formatting, document symbols, document links, and semantic tokens are presented, and `{kind: "tool"}` launches resolve through the workspace toolchain.
- Command lookup for `systemCommand` launches reads `PATH` and the plugin's installed command directories only; a launch that depends on a project toolchain or a user override must use a `tool` launch.
- For build providers: model inputs, native configuration, inline test reports, and runtime debugging; for build systems: instance options and task preparations.
- Run configuration types a plugin declares run but cannot be debugged.
- `ui` commands that belong to no tool window.
- For VCS providers: annotation, file history, file operations, metadata watching, authentication, history entry diffs, status in the project tree and the editor gutter, and `lithe/vcs/execution` console output.
- Backend host services: builds containing both API-06–08 Core and desktop changes provide local disk `workspace/readDirectory`, `stat`, `readFile`, `watch`, `findFiles`, and `findText` once a window attaches. Remote workspaces are refused and older builds do not provide these methods. `preview/openHTML` is not registered, so a plugin that asks for one of those permissions is refused. `workspace/getHostPaths` is not registered either, so `supports` is false for it; it shares `workspace.metadata` with `listContexts`, so a plugin that declares that permission is not refused for it, see [remote workspaces](../guides/plugin-backend-remote-workspaces.md). At runtime, the reply of `lithe/host/getCapabilities` is authoritative; see the [API catalog](api-catalog.md).

### Process protocol versions

These protocols are negotiated when a process starts and never appear in the manifest. The host offers `{ "versions": [0] }` under `capabilities.experimental.<protocol>` in `initialize`; the backend answers `{ "version": 0 }`. An answer with a version the host did not offer, or a malformed answer, leaves the whole protocol disabled. A protocol's version is the version of the capability that owns it.

| Version | Content | Core | Lithe desktop | See |
| --- | --- | --- | --- | --- |
| `litheFunctions` `0` (`backend`) | Plugin functions: register, withdraw, invoke, results, progress, cancellation; the `lithe/host/*` host services (credentials, workspace contexts and capability discovery, host notifications, public document, file, and window methods, plugin-owned native terminals, independent editor actions, editor language-feature providers, run and debug sessions, language server methods, content providers, and the Core-answered agent native sessions `agents/write`, `agents/report`, `agents/usage`, and the `agents/did*` notifications); cross-plugin calls `functions/providers` and `functions/invoke`. Offered to plugin-owned sessions | ✅ | ✅¹ | [Plugin functions](../contract/v1/README.md#plugin-functions) |
| `litheBuild` `0` (`buildProviders`) | `lithe/build/*`: model and dependencies, task execution, test execution and discovery, run preparation, native debug preparation, read-only model inputs, native configuration, inline test reports, semantic test selectors, typed run options, registry connection debugging. Offered to build providers | ✅ | ✅¹ | [Build providers](../contract/v1/README.md#build-providers) |
| `litheBuild` `1` (`buildProviders`) | Adds `lithe/build/runEntrypoints` to `0`: the run entrypoints of a source file | ✅ | ✅ | [Run entrypoints](../contract/v1/README.md#run-entrypoints-buildproviders-1) |
| `litheVcs` `0` (`vcsProviders`) | VCS provider capabilities and requests (`lithe/vcs/*`). Offered to VCS providers | ✅ | ✅¹ | [VCS providers](../contract/v1/README.md#vcs-providers) |
| `litheToolchains` `0`, `1` (`toolchainProviders`) | `toolchains/query`; the backend selects a subset of its declared providers. Offered to plugin sessions that declare toolchain providers | ✅ | Version `0` | [Provider backend negotiation](../contract/v1/toolchains/README.md#provider-backend-negotiation) |
| `litheKeymapImport` `0` (`keymapImportProviders`) | The backend selects a subset of its declared providers; `lithe/keymap/import`. Offered to plugin sessions with declared `keymapImportProviders` | ✅ | Not declared | [Shortcut import](../contract/v1/README.md#shortcut-import-providers-core-foundation) |
| `litheLogging` `0` (`pluginAPIVersion`) | Structured diagnostic notification `lithe/log`; the official SDKs require the host to offer it and refuse to initialize otherwise. Offered to every plugin-owned process | ✅ | ✅ | [Structured diagnostics](../contract/v1/README.md#structured-plugin-diagnostics) |

- The host services of `litheFunctions` are not told apart by a version: a backend calls `lithe/host/getCapabilities` to learn which methods the host has registered right now, bound by its permissions. A new host method, notification, or optional field needs no new version; see [Extending the host services](../contract/v1/README.md#extending-the-host-services).
- Parts of `litheBuild` that the host does not present are handled as in footnote¹ above: a backend may implement them, and the host never calls them.
- A plugin-private function needs no manifest field, so adding or removing one changes no version.

### Document format versions

| Version | Content | Core | Lithe desktop | See |
| --- | --- | --- | --- | --- |
| Marketplace index `schemaVersion` `0` | The index file of a marketplace source | ✅ | ✅ | [`plugin-index.schema.json`](../contract/v1/plugin-index.schema.json), [Marketplace](domains/marketplace.md) |
| `version` `0` of the build model `litheBuildModel`, dependency tree `litheDependencies`, test results `litheTestResults`, and test discovery `litheTestDiscovery` | Canonical build documents | ✅ | ✅¹ | [Model and outputs](../contract/v1/README.md#model-and-outputs), [Test discovery](../contract/v1/README.md#test-discovery) |
| `version` `0` of the native build configuration `litheBuildConfiguration` and `litheConfigurationEdit` | Source-backed native configuration documents | ✅ | Not presented yet¹ | [Optional native configuration](../contract/v1/README.md#optional-native-configuration) |
| `version` `0` of the `modelInputs` snapshot | Read-only model inputs shared with other workspace plugins | ✅ | Not declared (`buildModelInputs`) | [Optional read-only model inputs](../contract/v1/README.md#optional-read-only-model-inputs) |
| `version` `0` of the `plugins.editorActions.decode` request | The request version of a Core command; required, and Core accepts only `0` | ✅ | Not presented yet¹ | [Independent editor actions](../contract/v1/README.md#independent-editor-actions) |
| Plugin web bridge `window.lithe.version` `0` | The bridge version package web content sees (`bridgeVersion`) | ✅ | ✅ | [Web content](../contract/v1/README.md#web-content) |
| `backend.version` in a launch plan | Taken from the manifest's `requires.backend`, that is `0` | ✅ | ✅ | [Plugin backend](../contract/v1/README.md#plugin-backend) |

The `version` of an exported or called plugin function (1 to 1000) is not a contract version: the plugin that exports the function owns it.

### Official SDKs

Node.js SDK 0.5.0, Java SDK 0.5.0, Rust SDK 0.4.0, and the unreleased Go SDK speak the version `0` protocols; the Node.js and Java SDK sources on `main` also speak `litheBuild` `1` (`lithe/build/runEntrypoints`), and the Rust SDK source on `main` adds `litheBuild` `0` and `1`; each answers the newest version the host offers, which the next SDK release ships; which protocols each SDK wraps is in the contract's [Official backend SDK](../contract/v1/README.md#official-backend-sdk) and in the [Node.js](../sdk/node/README.md), [Java](../sdk/java/README.md), [Rust](../sdk/rust/README.md), and [Go](../sdk/go/README.md) READMEs. Node.js and Rust use the [Lithe-core-rust Releases](https://github.com/Lithe-IDEA/Lithe-core-rust/releases) page; Java uses [sources from a pinned Core commit](../sdk/java/README.md#getting-the-sdk); the Go SDK is not on Releases and is fetched with `go get` by module tag `shared/plugins/sdk/go/v<version>`. New plugins should prefer the Rust or Go SDK; see the [plugin overview](../README.md) for why.
