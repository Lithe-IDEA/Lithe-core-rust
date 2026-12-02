# Agent / Agents

[中文](#中文) · [English](#english)

## 中文

插件可以把用户自己安装、自己登录的 Agent 命令行工具接进 Lithe。插件只声明这个 CLI 是哪个工具、可以用哪几种形式运行、会话文件放在哪里；Core 启动和回收 CLI 进程，插件后端只在 CLI 自己的协议和 Lithe 的会话事件之间翻译。插件拿不到 CLI 的凭据，启动结果不能带环境变量；只有用户的操作能开始会话、发送提示、回答权限请求和修改会话设置。

| 项目 | 内容 |
| --- | --- |
| 清单字段 | `agents[]`：`{id, displayName, icon?, tool, native?, acp?, terminal?, update?, sessionSources?, configuration?}`，每个插件最多 8 个 |
| 能力版本 | `agents` 0；有 Agent 声明 `native`、`sessionSources` 或带 `read`、`providers` 的 `configuration` 时还需要 `backend` 0。`configuration`、`agents.configuration`、`native.imageTypes`、提示附件、`configuration.providers` 和 `agentLibrary.read` 的筛选排序参数是 `agents` 0 内的补充，不认识它们的 Core 拒绝这样的清单、带 `attachments` 的 `agents.prompt` 和带筛选参数的 `agentLibrary.read`，也不回答 `agentProviders.*`。见[版本对照](../capabilities-and-versions.md#能力版本requires) |
| API 编号 | API-45 |
| 权限 | `agents.run`（有 Agent 就必须声明）；`agents.native`（有 `native`）；`agents.sessions.read`（有 `sessionSources`）；`agents.configuration`（有 `configuration`）；`agents.usage.read`（读用量汇总，需要后端，没有 Agent 的插件也可以声明）。多声明或少声明都会被拒绝 |
| 激活事件 | 声明了 `native`、`sessionSources` 或带 `read`、`providers` 的 `configuration` 的 Agent 必须有 `onAgent:<id>`，其他 Agent 不能有 |
| 后端启动 | 只有终端形式的 Agent 不需要后端 |
| 官方 SDK | [Rust](../../sdk/rust/README.md#native-agent-sessions)、[Go](../../sdk/go/README.md#native-agent-sessions)、[Node.js](../../sdk/node/README.md#native-agent-sessions)、[Java](../../sdk/java/README.md#native-agent-sessions) 的 `main` 源码都有原生会话接口（`onAgentSessions`，Rust 是 `on_agent_sessions`）和 `agents` 宿主服务（`write`、`report`、`usage`），随各 SDK 的下一次发布提供；已发布的 SDK 版本没有。`configuration` 的 `read`、`edit` 和 `providers` 的 `read`、`edit` 都是普通插件函数，任何 SDK 版本都能注册，见各 SDK 的 Agent configuration functions 一节 |
| 安装审查 | 每种运行形式列成一条 `agent` 程序，每个会话来源列成一条 `agentSessions` 程序，声明了 `configuration` 的 Agent 列成一条 `agentConfiguration` 程序，用户安装前看到 CLI 会被怎样运行、哪些目录和文件会被读取或修改 |
| Lithe 桌面端 | 接入中，尚未声明 `agents` |

### 运行形式

| 形式 | 谁做什么 |
| --- | --- |
| `native` | Core 调用后端函数拿到命令行（只能是 `{executable: {kind: "tool", tool}, arguments}`，不能带环境变量），自己启动 CLI；CLI 的标准输出经 `lithe/host/agents/didOutput` 交给后端，后端用 `lithe/host/agents/report` 报告会话事件，用 `lithe/host/agents/write` 写 CLI 的标准输入；后端报告的 `configOptions`（模型、推理等级、模式）由用户在宿主里切换，经 `lithe/host/agents/didSetConfigOption` 交回后端；提示可以带用户选择、粘贴或拖入的文件、文件夹和图片：Core 像 ACP 客户端一样只传路径、不限大小，按文件开头字节把 Agent 在 `native.imageTypes` 里声明的类型当作图片，其余都当作文件链接，经 `lithe/host/agents/didPrompt` 的 `attachments` 交给后端；后端把图片按 CLI 自己的格式传给它，把文件链接以 `[@名称](file:///…)` 写进提示正文 |
| `terminal` | 宿主在终端里用声明的参数运行 CLI，用的是 CLI 自己的交互界面 |
| `acp` | 版本 0 只校验、列入审查和目录，不运行 Agent Client Protocol 客户端；只提供 ACP 的 Agent 应同时声明 `terminal` |
| `update` | 用户确认命令行后，用声明的参数运行 CLI 的自更新命令 |

工具一律来自插件的 `requiresTools`：宿主发现并探测版本，会话运行的始终是用户装好的那份 CLI，插件不能指定路径。会话只在可信的本地工作区运行，远程工作区按 API-40 拒绝。

### 进行中的输入、队列和问答

Core 区分三种输入：默认 `send` 在空闲且队列为空时开始新轮，`queue` 排到下一轮，`steer` 携带 `expectedTurn` 补充当前轮。插件先根据 CLI 的真实能力报告 `interactionCapabilities`；没有报告的能力默认关闭。立即补充必须等 CLI 确认后报告 `inputResolved`，拒绝时由 Core 把原输入交回宿主草稿，不把一次普通写入当作接收成功。

队列是 Core 内存中的 FIFO，最多 8 条、正文与附件元数据合计 4 MiB。成功结束自动推进，失败或停止保留并暂停；用户用 `agents.updateQueue` 移除或继续。`agents.cancel` 先进入 stopping，等真实 `turnEnded`，停止与完成竞争时仍保持队列暂停。宿主直接显示 Core 的 `interactionState`，不在界面维护第二套可用性规则。

支持提问的插件用 `questionRequested` 报告普通文本问题及不透明选项 ID，最多 8 批、每批 8 题、每题 16 选项。`agents.respondQuestion` 校验单选、多选、允许的文字及取消操作，然后通过 `didAnswerQuestion` 发给插件。四语 SDK 在处理器真正交付后报告 `questionAnswered`，失败保留请求和用户草稿供重试；插件不要重复确认。秘密输入不得转成普通文本提问。

本次扩展仍是 API-45 / `agents` 0 / `litheFunctions` 0。首个支持这些交互的 Core revision 和桌面版本尚未发布；旧 Core 严格拒绝新字段和事件，插件不能仅凭能力版本 0 推断支持。字段、失败分类与日志归属见[正式契约](../../contract/v1/README.md#native-sessions)。四语 SDK 读取[同一组通知用例](../../contract/v1/fixtures/agents/native-session.json)，Core 和宿主读取[同一组应用交互用例](../../../../rust/fixtures/agents/turn-interaction-v1.json)。

### 会话记录与用量

- 用户逐个 Agent 同意后，Core 才读取 `sessionSources` 声明的目录：只读匹配 `include` 的普通文件，不跟随符号链接；后端的 `scan` 函数把新增的行变成记录，`read` 函数把记录的范围变成标题或消息。
- Core 缓存记录，负责列表、全文搜索和统计；缓存不存正文，可以删除重建。
- `lithe/host/agents/usage` 按小时、天、Agent 或模型汇总用户已开启记录的 Agent 的用量，并带上最近的额度窗口。它只给数字和模型名，不含对话正文、标题、会话 ID 或工作目录，适合做跨 Agent 的统计和额度面板。
- `agentSessions.calls` 按时间倒序分页列出 `scan` 报告的每一次调用，带所属 Agent 和调用本身（模型、令牌数等），以及 Core 算出的费用、缓存命中率和速度，供用量页的请求列表和详情使用；不含正文。
- 连续浏览正文用 `agentSessions.page`，按返回的字节边界向前或向后读取。恢复会话前先同步并固定 `readBytes`，历史与新的会话事件分别保存，避免把旧提示误当成新轮次。Core 向普通 `read` 函数传 `messageIDs: true` 时，插件可返回稳定的消息 `id` 来识别同一消息的镜像；省略或为 `false` 时不得返回 `id`，保证旧 Core 仍接受原来的结果。没有稳定标识的格式省略 `id`，不按文本去重。四语 SDK 的普通 JSON 函数处理器直接支持这个可选参数。参见 [读取样例](../../contract/v1/fixtures/agents/record-read.json)。

### 资源库：指令、技能、MCP 服务器与 Hooks

宿主的 Agent 资源库把指令、技能、MCP 服务器和 Hooks 存一份，用户按 Agent 开关后，Core 写进每个 CLI 自己的配置。插件只声明 `configuration`：

- `instructions`、`skills`：CLI 读取的用户指令文件和用户技能目录。Core 自己读写它们：跟随资源库的 Agent，指令文件整份写成当前启用的那一套指令加上该 Agent 的附加文字；技能以符号链接放进技能目录，资源库外的技能只显示、不改。
- `files` 和 `read`、`edit`：保存 MCP 服务器和 Hooks 的 CLI 配置文件。只有后端认识它们的格式：`read` 报告文件里有哪些服务器和 Hooks（环境变量和请求头只给名称），`edit` 只改 Core 给的暂存副本，并保留文件里其他内容；Core 校验后用原子替换写回，文件在此期间被改动就拒绝。
- CLI 自己装的内容（比如 CLI 插件带来的 MCP 服务器、Hooks 和技能）标为 `origin: "agent"`，宿主只显示、不改。
- 宿主按插件声明的 `displayName` 和 `icon` 显示每个 Agent，不按名字特殊处理。

所有改动都只能由用户的操作发起；Core 只读写声明的路径；插件没有获得 `agents.configuration` 授权时，它的 Agent 以 `mayConfigure: false` 列出，Core 什么都不读、不改。命令见 Rust Core API 的 `agentLibrary.*`。

`agentLibrary.read` 可以带可选参数 `query`（名称、描述等文字，忽略大小写）、`agent` 加 `presence`（`present` 或 `missing`，两者一起给）和 `sort`（`name` 或 `agentCount`）。不带参数时结果和以前完全一样；带了参数，资源库本身仍完整返回（`save` 要整份替换），另加 `matches`，按顺序列出留下的 MCP 服务器名、Hook `id` 和技能名。

### 模型与模型供应商

`configuration` 里再声明 `providers: {read, edit?, operations?, listKeptBy?}`，宿主就能显示 CLI 当前用的模型、可用的模型供应商、配置档和登录账号标签，并让用户修改。它和 MCP 服务器、Hooks 共用 `files`、`agents.configuration` 授权和暂存副本流程：

- `read` 报告 `litheAgentProviders` 快照，每个值带来源层（`user`、`profile`、`default`、`environment`）和来源文件或变量名；`edit` 只改 Core 给的暂存副本，Core 再读一遍副本确认改动生效后原子替换。
- `operations` 列出 `edit` 支持的操作（`addProvider`、`updateProvider`、`removeProvider`、`setProviderEnabled`、`setModel`、`setProvider`、`setProfile`）；没列出的操作 Core 在调用插件前就以 `agentProviders.unsupportedOperation` 拒绝。
- **密钥只写不读**：`addProvider`、`updateProvider` 可以带 `key`（1–1024 字节，不含控制字符和换行，否则 `agentProviders.invalidKey`），`updateProvider` 可以带 `clearKey: true`，两者同时给是 `agentProviders.invalidChange`，都不给就保留原来的密钥。Core 只在内存里把密钥交给插件的 `edit`，任何回答、日志、事件和错误都不带它；读取只回答 `keySet` 表示有没有密钥。密钥的环境变量名 `keyVariable`、请求头和查询参数只给名字，快照里没有能放值的字段，多一个字段整份拒绝。CLI 把端点写在设置文件的环境变量块里时，插件把它报成该供应商的 `baseUrl`，块里其他变量只把名字放进 `environmentNames`。
- 端点只能是不带用户名、密码、查询和片段的 `http`/`https` 地址；名称、列表都有上限。
- 插件不得读取 CLI 的凭据文件（如 `auth.json`、`.credentials.json`）和系统钥匙串，账号标签只来自不含凭据的设置或 CLI 命令。
- 被环境变量覆盖的当前模型、供应商或配置档改文件不会生效，Core 以 `agentProviders.overridden` 拒绝；CLI 内置的供应商只显示，不能改或删。
- **由 Lithe 保存供应商列表**：配置里只能放一个自定义端点的 CLI，插件声明 `listKeptBy: "lithe"`。Core 把用户保存的供应商 `{id, name, baseUrl, protocol?, model?}` 和“插件是否存了密钥”记在资源库目录的 `saved-providers.json`（仅所有者可读写，不含密钥）；密钥由插件用 `lithe/host/credentials/set|get|delete`（`credentials.store` 权限）存在自己的命名空间。读取时正在用的自定义供应商按 `baseUrl` 对上已保存的供应商，没在用的已保存供应商以 `origin: "lithe"` 追加。重复的 ID 是 `agentProviders.providerExists`，重复的端点是 `agentProviders.endpointExists`，删正在用的供应商是 `agentProviders.activeProvider`。Core 先存列表再调用插件，插件失败就把列表恢复原样。
- **备份与恢复**：`apply` 替换文件前，Core 把它备份到资源库目录的 `backups/` 下（目录 `0700`、文件 `0600`），保留 Lithe 第一次修改前的原样和最近 20 份历史；备份不成功就不改文件（`agentProviders.backupFailed`）。备份是原配置的逐字节副本，可能含密钥，只存在本机 Lithe 数据目录，不进日志、不发给插件或宿主。`agentProviders.restore {agent, discardLaterChanges?}` 只接受用户发起的请求，把文件放回原样；没有备份是 `agentProviders.noBackup`，Lithe 最后一次写入后文件又被改过、且没给 `discardLaterChanges: true` 是 `agentProviders.changedSinceApply`，写不回去是 `agentProviders.restoreFailed`。读取在有备份时带 `backup: {savedAtMs, modifiedSince}`。

命令是 `agentProviders.read {agent?}`、`agentProviders.apply {agent, change}` 和 `agentProviders.restore {agent, discardLaterChanges?}`，字段、拒绝码和完整示例见[契约](../../contract/v1/README.md#models-and-providers)。

### 契约章节

| 章节 | 内容 |
| --- | --- |
| [Agents](../../contract/v1/README.md#agents) | 总览和清单示例 |
| [Agent declarations](../../contract/v1/README.md#agent-declarations) | 字段、限制、安装审查列出的程序 |
| [Agent permissions and activation](../../contract/v1/README.md#agent-permissions-and-activation) | 五个权限、`onAgent:<id>`、拒绝码 |
| [Host commands](../../contract/v1/README.md#host-commands) | 宿主调用的 `agents.*` 命令和事件队列 |
| [Native sessions](../../contract/v1/README.md#native-sessions) | 启动流程、通知、宿主方法、会话事件 |
| [Session records](../../contract/v1/README.md#session-records) | 会话来源、`scan` 与 `read` 函数、汇总和拒绝码 |
| [Agent configuration](../../contract/v1/README.md#agent-configuration) | `configuration` 声明、资源库的存储、命令和筛选、`read` 与 `edit` 函数、限制和拒绝码 |
| [Models and providers](../../contract/v1/README.md#models-and-providers) | `configuration.providers`、`agentProviders.*` 命令、快照与修改、隐私规则和拒绝码 |
| [Privacy and logging](../../contract/v1/README.md#privacy-and-logging) | 日志只记 ID 和元数据，不读凭据文件 |
| [Limits of version 0](../../contract/v1/README.md#limits-of-version-0) | 不运行 ACP 客户端，只在可信本地工作区运行 |
| [Rust Core API：Commands](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/rust/contracts/rust-core-api.md#commands) | `agents.*`、`agentSessions.*`、`agentLibrary.*` 与 `agentProviders.*` 命令（Rust Core API 文档） |

### 示例与用例

| 文件 | 内容 |
| --- | --- |
| [`agents/agents.plugin.json`](../../contract/v1/fixtures/agents/agents.plugin.json) | 一个带原生会话、终端形式、更新命令、一个会话来源和一份资源库配置声明的 Agent |
| [`agents/terminal-agent.plugin.json`](../../contract/v1/fixtures/agents/terminal-agent.plugin.json) | 只有终端形式、不需要后端的 Agent |
| [`manifest/invalid-manifests.json`](../../contract/v1/fixtures/manifest/invalid-manifests.json) | 以这两个清单为基础的拒绝用例 |
| [`agents/native-session.json`](../../contract/v1/fixtures/agents/native-session.json) | 原生会话通知和每个会话的处理器依次收到的调用、启动或提示失败时报告的 `turnEnded`、`agents` 宿主方法的请求；四个 SDK 的测试都用它 |

---

## English

A plugin can connect an agent command-line tool that the user installed and signed in to themselves. The plugin declares only which tool the CLI is, the forms it can run in, and where it keeps its session files. Core starts and reaps the CLI process; the plugin backend only translates between the CLI's own protocol and Lithe's session events. The plugin never gets the CLI's credentials, and a launch answer cannot carry environment variables. Only the user's actions start a session, send a prompt, answer a permission request, or change a session setting.

| Item | Value |
| --- | --- |
| Manifest field | `agents[]`: `{id, displayName, icon?, tool, native?, acp?, terminal?, update?, sessionSources?, configuration?}`, at most 8 per plugin |
| Capability versions | `agents` 0, and also `backend` 0 when an agent declares `native`, `sessionSources` or a `configuration` with `read` or `providers`. `configuration`, `agents.configuration`, `native.imageTypes`, prompt attachments, `configuration.providers` and the filter and sort parameters of `agentLibrary.read` were added within `agents` 0; a Core that does not know them refuses such a manifest, an `agents.prompt` with `attachments` and an `agentLibrary.read` with filters, and answers no `agentProviders.*` command. See [versions](../capabilities-and-versions.md#capability-versions-requires) |
| API IDs | API-45 |
| Permissions | `agents.run` (required whenever there are agents); `agents.native` (with `native`); `agents.sessions.read` (with `sessionSources`); `agents.configuration` (with `configuration`); `agents.usage.read` (reads usage totals, needs a backend, and may be declared by a plugin without agents). Declaring one too many or one too few is refused |
| Activation events | An agent that declares `native`, `sessionSources` or a `configuration` with `read` or `providers` needs `onAgent:<id>`; other agents may not have one |
| Backend launch | A terminal-only agent needs no backend |
| Official SDKs | The [Rust](../../sdk/rust/README.md#native-agent-sessions), [Go](../../sdk/go/README.md#native-agent-sessions), [Node.js](../../sdk/node/README.md#native-agent-sessions), and [Java](../../sdk/java/README.md#native-agent-sessions) SDK sources on `main` have the native session interface (`onAgentSessions`, `on_agent_sessions` in Rust) and the `agents` host service (`write`, `report`, `usage`), shipping in each SDK's next release; released SDK versions do not. The `read` and `edit` of `configuration` and of `providers` are ordinary plugin functions any SDK version registers; see each SDK's Agent configuration functions section |
| Install review | Each form is an `agent` program, each session source an `agentSessions` program, and each agent that declares `configuration` an `agentConfiguration` program, so the user sees how the CLI will run and which directories and files will be read or changed before installing |
| Lithe desktop | Integration in progress; does not declare `agents` yet |

### Forms

| Form | Who does what |
| --- | --- |
| `native` | Core calls a backend function for the command line (only `{executable: {kind: "tool", tool}, arguments}`, no environment variables) and starts the CLI itself. The CLI's standard output reaches the backend through `lithe/host/agents/didOutput`; the backend reports session events with `lithe/host/agents/report` and writes the CLI's standard input with `lithe/host/agents/write`. The user switches the `configOptions` the backend reports (model, reasoning level, mode) in the host, and the choice reaches the backend through `lithe/host/agents/didSetConfigOption`. A prompt can carry the files, folders and images the user picked, pasted or dropped: like an ACP client, Core hands paths, not bytes, with no size limit, describes a file of a type the agent declares in `native.imageTypes` as an image and every other attachment as a file link, and hands them to the backend in the `attachments` of `lithe/host/agents/didPrompt`; the backend passes images to the CLI in its own form and names file links in the prompt text as `[@name](file:///…)` |
| `terminal` | The host runs the CLI with the declared arguments in a terminal: the CLI's own interactive interface |
| `acp` | Version 0 validates it and lists it in the review and the catalog, but runs no Agent Client Protocol client; an agent that offers only ACP should also declare `terminal` |
| `update` | After the user confirms the command line, runs the CLI's self-update command with the declared arguments |

The tool always comes from the plugin's `requiresTools`: the host discovers it and probes its version, so a session always runs the CLI the user installed and the plugin cannot name a path. Sessions run only in trusted local workspaces; remote workspaces are refused as API-40 describes.

### Running input, queue and questions

Core distinguishes default `send` (a new turn only when idle with no queued input),
`queue` (a later turn), and `steer` (the current turn, guarded by `expectedTurn`).
The plugin reports only real CLI support through `interactionCapabilities`,
whose absent flags default to false. It reports `inputResolved` only after
the CLI accepts or rejects steering; refusal returns the retained content
to the host draft.

Core's in-memory FIFO holds eight inputs and 4 MiB of text plus attachment
metadata. Completed turns advance it; failure and stop pause and retain it.
The user removes or resumes entries with `agents.updateQueue`. Cancel marks
stopping until a real `turnEnded`; a racing completion cannot resume the
queue. Hosts render Core's `interactionState` action flags.

Plugins supporting questions report `questionRequested` with opaque IDs:
eight pending batches, eight questions per batch, sixteen options per question.
Core validates choices, allowed text and cancellation before
`didAnswerQuestion`. SDKs report `questionAnswered` after handler delivery;
failure retains the question and draft for retry. Handlers must not duplicate
that report. Secret input must never become an ordinary text question.

This extends API-45 / `agents` 0 / `litheFunctions` 0 without new versions.
The first supporting Core revision and desktop release are not published.
Older Core strictly rejects the new fields and events; capability 0 alone
does not establish support. See the [contract](../../contract/v1/README.md#native-sessions),
the [four-SDK notification fixture](../../contract/v1/fixtures/agents/native-session.json),
and the [shared Core/desktop fixture](../../../../rust/fixtures/agents/turn-interaction-v1.json).

### Session records and usage

- Core reads the directories `sessionSources` declares only after the user consents for that agent. It reads only regular files that match `include` and does not follow symbolic links. The backend's `scan` function turns new lines into records, and its `read` function turns recorded ranges into titles or messages.
- Core caches the records and answers lists, full-text search, and statistics. The cache stores no message text and can be deleted and rebuilt.
- `lithe/host/agents/usage` sums the usage of the agents whose records the user enabled, by hour, day, agent, or model, with the latest quota windows. It carries only numbers and model names, never conversation text, titles, session IDs, or working directories, so it suits cross-agent statistics and quota panels.
- `agentSessions.calls` pages through every call `scan` reported, most recent first, with its agent and the call itself (model, tokens and so on), plus the cost, cache hit rate and speed Core derives, for the request list and details of a usage page. It carries no message text.

### The library: instructions, skills, MCP servers and hooks

The host's agent library keeps one copy of instructions, skills, MCP servers and hooks; once the user turns them on per agent, Core writes them into each CLI's own configuration. The plugin only declares `configuration`:

- `instructions` and `skills`: the user instruction file and the user skills directory the CLI reads. Core reads and writes them itself: for an agent that follows the library it writes the whole instruction file as the active instruction set followed by that agent's extra text, and it puts skills into the skills directory as symbolic links. Skills outside the library are shown and never changed.
- `files` with `read` and `edit`: the CLI configuration files that hold MCP servers and hooks. Only the backend knows their format. `read` reports the servers and hooks a file holds (names only for environment variables and headers), and `edit` changes only the staged copy Core gives it and keeps everything else in the file. Core checks the copy and replaces the file atomically, refusing when the file changed meanwhile.
- What the CLI installed itself, such as the MCP servers, hooks and skills a CLI plugin brings, has `origin: "agent"`; the host shows it and never changes it.
- The host shows each agent by the `displayName` and `icon` its plugin declares and never special-cases agents by name.

Every change comes only from a user action. Core reads and writes only the declared paths. An agent whose plugin is not granted `agents.configuration` is listed with `mayConfigure: false`, and Core reads and changes nothing of it. The commands are the `agentLibrary.*` commands of the Rust Core API.

`agentLibrary.read` takes optional `query` (text in a name, description and so on, ignoring case), `agent` with `presence` (`present` or `missing`, given together) and `sort` (`name` or `agentCount`). Without them the answer is exactly as before; with them the library still comes whole, since `save` replaces all of it, and `matches` lists the kept MCP server names, hook `id`s and skill names in order.

### Models and model providers

An agent whose `configuration` also declares `providers: {read, edit?, operations?, listKeptBy?}` lets the host show the model the CLI uses, its model providers, profiles and signed-in account label, and lets the user change them. It shares `files`, the `agents.configuration` grant and the staged-copy flow with MCP servers and hooks:

- `read` reports a `litheAgentProviders` snapshot, each value with its layer (`user`, `profile`, `default`, `environment`) and its source file or variable name; `edit` changes only the staged copy Core gives it, and Core reads the copy back to see the change before replacing the file atomically.
- `operations` lists what `edit` does (`addProvider`, `updateProvider`, `removeProvider`, `setProviderEnabled`, `setModel`, `setProvider`, `setProfile`); Core refuses any other with `agentProviders.unsupportedOperation` before calling the plugin.
- **Keys are write-only**: `addProvider` and `updateProvider` may carry a `key` (1–1024 bytes without control characters or line breaks, else `agentProviders.invalidKey`), and `updateProvider` may carry `clearKey: true`; both together are `agentProviders.invalidChange`, and neither keeps the key. Core hands the key in memory to the plugin's `edit` only; no answer, log, event or error carries it, and a read answers only `keySet`, whether there is one. The key's environment variable `keyVariable`, headers and query parameters are names only; the snapshot has no field that could hold a value, and an extra field refuses the whole answer. When the CLI keeps an endpoint in its settings' environment block, the plugin reports it as that provider's `baseUrl` and every other variable of the block by name only, in `environmentNames`.
- An endpoint is an `http` or `https` URL without a user, password, query or fragment; names and lists have upper limits.
- Plugins never read the CLI's credential files (such as `auth.json` or `.credentials.json`) or the system keychain; the account label comes only from settings or CLI commands that carry no credentials.
- A current model, provider or profile an environment variable sets would not change by editing the file, so Core refuses it with `agentProviders.overridden`; providers built into the CLI are shown, never changed or removed.
- **Providers Lithe keeps**: a plugin for a CLI whose configuration holds one custom endpoint declares `listKeptBy: "lithe"`. Core keeps the providers the user saved, `{id, name, baseUrl, protocol?, model?}` and whether the plugin stored a key, in `saved-providers.json` in the library directory (owner-only, never a key); the plugin keeps each key in its own namespace with `lithe/host/credentials/set|get|delete` (the `credentials.store` permission). A read matches the custom provider in use to a saved one by `baseUrl` and appends the saved providers not in use with `origin: "lithe"`. A taken ID is `agentProviders.providerExists`, a taken endpoint `agentProviders.endpointExists`, and removing the provider in use `agentProviders.activeProvider`. Core saves the list before calling the plugin and puts it back when the plugin fails.
- **Backups and restore**: before `apply` replaces a file, Core backs it up under `backups/` in the library directory (directories `0700`, files `0600`), keeping the file as it was before Lithe's first change and the newest 20 earlier contents; when it cannot, the file is not changed (`agentProviders.backupFailed`). A backup is a byte-for-byte copy of the configuration and may hold keys; it stays in the local Lithe data directory and never goes into a log, a plugin or the host. `agentProviders.restore {agent, discardLaterChanges?}` accepts only a request the user started and puts the files back; no backup is `agentProviders.noBackup`, a file changed after Lithe's last write without `discardLaterChanges: true` is `agentProviders.changedSinceApply`, and a restore that cannot be written is `agentProviders.restoreFailed`. A read carries `backup: {savedAtMs, modifiedSince}` while a backup exists.

The commands are `agentProviders.read {agent?}`, `agentProviders.apply {agent, change}` and `agentProviders.restore {agent, discardLaterChanges?}`; fields, refusal codes and a full example are in the [contract](../../contract/v1/README.md#models-and-providers).

### Contract sections

| Section | Content |
| --- | --- |
| [Agents](../../contract/v1/README.md#agents) | Overview and manifest example |
| [Agent declarations](../../contract/v1/README.md#agent-declarations) | Fields, limits, and the programs the install review lists |
| [Agent permissions and activation](../../contract/v1/README.md#agent-permissions-and-activation) | The five permissions, `onAgent:<id>`, and refusal codes |
| [Host commands](../../contract/v1/README.md#host-commands) | The `agents.*` commands the host calls and the event queue |
| [Native sessions](../../contract/v1/README.md#native-sessions) | Launch flow, notifications, host methods, session events |
| [Session records](../../contract/v1/README.md#session-records) | Session sources, the `scan` and `read` functions, totals, and refusal codes |
| [Agent configuration](../../contract/v1/README.md#agent-configuration) | The `configuration` declaration, the library's storage, commands and filters, the `read` and `edit` functions, limits, and refusal codes |
| [Models and providers](../../contract/v1/README.md#models-and-providers) | `configuration.providers`, the `agentProviders.*` commands, snapshots and changes, privacy rules, and refusal codes |
| [Privacy and logging](../../contract/v1/README.md#privacy-and-logging) | Logs carry only IDs and metadata; no credential file is read |
| [Limits of version 0](../../contract/v1/README.md#limits-of-version-0) | No ACP client; trusted local workspaces only |
| [Rust Core API: Commands](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/rust/contracts/rust-core-api.md#commands) | The `agents.*`, `agentSessions.*`, `agentLibrary.*`, and `agentProviders.*` commands (Rust Core API document) |

### Examples and cases

| File | Content |
| --- | --- |
| [`agents/agents.plugin.json`](../../contract/v1/fixtures/agents/agents.plugin.json) | An agent with a native session, a terminal form, an update command, one session source, and a library configuration declaration |
| [`agents/terminal-agent.plugin.json`](../../contract/v1/fixtures/agents/terminal-agent.plugin.json) | A terminal-only agent without a backend |
| [`manifest/invalid-manifests.json`](../../contract/v1/fixtures/manifest/invalid-manifests.json) | Rejection cases built on these two manifests |
| [`agents/native-session.json`](../../contract/v1/fixtures/agents/native-session.json) | Native-session notifications with the calls each session's handler receives, the `turnEnded` reports of failed starts and prompts, and the `agents` host method requests; all four SDKs test against it |

### 停止竞争和事件恢复

停止中的当前轮次仍可能报告问题。Core 校验问题的结构、限额、能力和轮次，随后抑制它；同一批的结束事件继续生效。插件可以撤回该问题，不能因为用户已停止就反复重报整个结束批次。畸形或其他轮次的事件仍使整批报告失败，四语 SDK 的报告类型和调用接口均不变。

桌面宿主的事件重放同时受 8192 条和 16 MiB 限额约束，每个活动会话只保留最新交互快照。被拒绝的补充通过独立 `recoveries` 返回，宿主恢复后在下次 `agents.waitEvents` 用 `acknowledge` 确认序列；仅推进游标不代表恢复成功。预留恢复容量耗尽时，新的补充会在交付前返回 `agents.interactionBusy`。详情见[原生会话契约](../../contract/v1/README.md#native-sessions)。
