# Agent / Agents

[中文](#中文) · [English](#english)

## 中文

插件可以把用户自己安装、自己登录的 Agent 命令行工具接进 Lithe。插件只声明这个 CLI 是哪个工具、可以用哪几种形式运行、会话文件放在哪里；Core 启动和回收 CLI 进程，插件后端只在 CLI 自己的协议和 Lithe 的会话事件之间翻译。插件拿不到 CLI 的凭据，启动结果不能带环境变量；只有用户的操作能开始会话、发送提示、回答权限请求和修改会话设置。

| 项目 | 内容 |
| --- | --- |
| 清单字段 | `agents[]`：`{id, displayName, icon?, tool, native?, acp?, terminal?, update?, latestVersion?, install?, sessionSources?, configuration?, usage?}`，每个插件最多 8 个 |
| 能力版本 | `agents` 0；有 Agent 声明 `native`、`sessionSources`、`latestVersion`、带 `read`、`providers` 的 `configuration` 或带函数的 `usage` 时还需要 `backend` 0。`latestVersion`、`install`、`agents.catalog` 的 `checksLatestVersion` 与 `install`、`agents.cliVersions` 是 `agents` 0 内的补充。`usage` 声明、调用的 `account`、`purpose`、`cancelled`、`toolUses`、`agentUsage.*` 命令和用量统计的新参数也是 `agents` 0 内的补充。`configuration`、`agents.configuration`、`native.imageTypes`、提示附件、`configuration.providers` 和 `agentLibrary.read` 的筛选排序参数是 `agents` 0 内的补充，不认识它们的 Core 拒绝这样的清单、带 `attachments` 的 `agents.prompt` 和带筛选参数的 `agentLibrary.read`，也不回答 `agentProviders.*`。见[版本对照](../capabilities-and-versions.md#能力版本requires) |
| API 编号 | API-45 |
| 权限 | `agents.run`（有 Agent 就必须声明）；`agents.native`（有 `native`）；`agents.sessions.read`（有 `sessionSources`）；`agents.configuration`（有 `configuration`）；`agents.usage.read`（读用量汇总，需要后端，没有 Agent 的插件也可以声明）。多声明或少声明都会被拒绝 |
| 激活事件 | 声明了 `native`、`sessionSources`、`latestVersion`、带 `read`、`providers` 的 `configuration` 或带 `rateLimits`、`exchangeRates` 的 `usage` 的 Agent 必须有 `onAgent:<id>`，其他 Agent 不能有 |
| 后端启动 | 只有终端形式、且不声明 `latestVersion` 的 Agent 不需要后端 |
| 官方 SDK | [Rust](../../sdk/rust/README.md#native-agent-sessions)、[Go](../../sdk/go/README.md#native-agent-sessions)、[Node.js](../../sdk/node/README.md#native-agent-sessions)、[Java](../../sdk/java/README.md#native-agent-sessions) 的 `main` 源码都有原生会话接口（`onAgentSessions`，Rust 是 `on_agent_sessions`）和 `agents` 宿主服务（`write`、`report`、`usage`），随各 SDK 的下一次发布提供；已发布的 SDK 版本没有。`configuration` 的 `read`、`edit`，`providers` 的 `read`、`edit` 和 `latestVersion` 都是普通插件函数，任何 SDK 版本都能注册，见各 SDK 的 Agent configuration functions 一节；`usage` 的 `rateLimits`、`exchangeRates` 同样是普通插件函数 |
| 安装审查 | 每种运行形式列成一条 `agent` 程序，声明了 `latestVersion` 的 Agent 列成一条 `agentLatestVersion` 程序（这个函数会联网），每个会话来源列成一条 `agentSessions` 程序，声明了 `configuration` 的 Agent 列成一条 `agentConfiguration` 程序，用户安装前看到 CLI 会被怎样运行、哪些目录和文件会被读取或修改 |
| Lithe 桌面端 | 接入中，尚未声明 `agents` |

### 运行形式

| 形式 | 谁做什么 |
| --- | --- |
| `native` | Core 调用后端函数拿到命令行（只能是 `{executable: {kind: "tool", tool}, arguments}`，不能带环境变量），自己启动 CLI；CLI 的标准输出经 `lithe/host/agents/didOutput` 交给后端，后端用 `lithe/host/agents/report` 报告会话事件，用 `lithe/host/agents/write` 写 CLI 的标准输入；后端报告的 `configOptions`（模型、推理等级、模式）由用户在宿主里切换，经 `lithe/host/agents/didSetConfigOption` 交回后端；提示可以带用户选择、粘贴或拖入的文件、文件夹和图片：Core 像 ACP 客户端一样只传路径、不限大小，按文件开头字节把 Agent 在 `native.imageTypes` 里声明的类型当作图片，其余都当作文件链接，经 `lithe/host/agents/didPrompt` 的 `attachments` 交给后端；后端把图片按 CLI 自己的格式传给它，把文件链接以 `[@名称](file:///…)` 写进提示正文 |
| `terminal` | 宿主在终端里用声明的参数运行 CLI，用的是 CLI 自己的交互界面；可选的 `resumeArguments` 声明怎样继续一条已记录的会话（参数里的 `${sessionID}` 换成会话 ID） |
| `acp` | 版本 0 只校验、列入审查和目录，不运行 Agent Client Protocol 客户端；只提供 ACP 的 Agent 应同时声明 `terminal` |
| `update` | 用户确认命令行后，用声明的参数运行 CLI 的自更新命令 |

工具一律来自插件的 `requiresTools`：宿主发现并探测版本，会话运行的始终是用户装好的那份 CLI，插件不能指定路径。会话只在可信的本地工作区运行，远程工作区按 API-40 拒绝。

### CLI 版本、全部更新与安装

插件确认当前 CLI 与所选模型存在版本不兼容时，可以在失败的 `turnEnded` 前发送
`notice`，用 `level: "warning"` 和 `code: "agents.cliUpdateRequired"`。
先在 `session` 事件中报告实际版本和模型。`text` 提供可独立阅读的诊断，供任何支持
会话通知的宿主展示。仅凭模型访问被拒绝时，沿用普通回合失败，因为账号或工作区的授权
也可能导致这一结果。宿主可在用户确认后运行插件已声明的更新命令，再用新版 CLI 读取模型列表。

宿主的 Agent 页显示每个 CLI 装的版本、有没有新版本，以及没装的 CLI 怎样安装。三方各做自己知道的事：宿主的工具解析找到 CLI（`toolPath`）并探测版本；插件的 `latestVersion` 函数到 CLI 发布的地方查最新版本；Core 决定什么时候问插件，校验并保存回答，比较版本，列出更新命令。Core 自己不运行命令，也不联网。

- **声明**：`latestVersion: {function}` 是后端函数，所以需要 `backend` 和 `onAgent:<id>`。`install: {url}` 是说明怎样安装的页面（`https`、有主机名、不带用户名密码和片段，最长 2048 字节）；安装命令用插件已有的 [`commandInstallers`](../../contract/v1/README.md#command-installers)，不另写命令行。
- **目录**：`agents.catalog` 的每个条目带 `checksLatestVersion`；声明了 `install`、或插件有命令安装器提供该 Agent 的工具时，再带 `install: {installers, url?}`，`installers` 是这些安装器的 ID。宿主照[安装步骤](../../contract/v1/README.md#installation-steps)用 `plugins.commandInstallers.plan` 展开用户选的那个，给用户看过并确认后运行，然后重新解析工具；`url` 在浏览器打开。
- **查询**：`agents.cliVersions {agents: [{agent, installedVersion?, toolPath?}], check?}`，`installedVersion` 和 `toolPath` 都来自宿主的工具解析，没找到 CLI 就不带。`check` 默认 `cached`，只读 Core 保存的回答、不问插件；`ifStale` 只问回答缺失或已满 6 小时的 Agent，上次查询失败不到 15 分钟的除外，宿主在用户打开 Agent 页时发一次，并可让用户关掉；`now` 每个都问，只接受用户发起的请求。Core 不在后台、也不定时检查。
- **回答**：每个 Agent 带 `latest {version, checkedAtMs, stale, publishedAtMs?, releaseNotesUrl?}`、`comparison`（`older`、`same`、`newer`、`different`）、`updateAvailable`、声明的 `update` 和失败时的 `checkFailed {code, atMs}`；`updates` 列出所有比最新版本旧、声明了 `update`、插件有 `agents.run` 的 Agent 和它们的更新命令，“全部更新”就用它：宿主给用户看过整张清单、确认后在终端里逐个运行，Core 不运行。
- **比较**：两个版本都按语义化版本读（可带 `v`，1–4 段数字，缺的段算 0，可带 `-` 预发布和 `+` 构建，构建忽略），按 Semantic Versioning 2.0.0 第 11 节比较；有一个读不出来就只比文字是否相同，回答 `same` 或 `different`，`different` 不算有更新。
- **缓存**：回答只存在内存里，随 Core 进程结束；每个 Agent 一份，只对问到它时的插件版本、函数和 `toolPath` 有效，换了插件版本或另一处安装就重新问；`agents.configure` 时丢掉已不存在或不再声明 `latestVersion` 的 Agent 的回答。不写磁盘。同一个 Agent 同时只查一次，后来的请求等它（最多 35 秒）并用它的结果。
- **函数**：Core 传 `{agentID, installedVersion?, toolPath?, timeoutMilliseconds: 20000, maximumResponseBytes: 1048576}`，等 30 秒。插件在时限内、按 CLI 自己会用的代理和证书查询，`toolPath` 告诉它 CLI 是怎么装的、从哪里更新。回答 `{format: "litheAgentLatestVersion", version: 0, latest, publishedAtMs?, releaseNotesUrl?}`，多一个字段也不收。
- **拒绝码**：整个请求被拒绝时是 `agents.invalidPayload`、`agents.userActionRequired`、`agents.invalidVersionQuery` 或 `agents.unknownAgent`；单个 Agent 查询失败不算拒绝，`checkFailed.code` 是 `agents.runNotGranted`、`agents.backendUnavailable`、`agents.latestVersionFailed` 或 `agents.invalidLatestVersion`，上次成功的回答保留。
- **日志**：`agent.versions.check_finished`、`agent.versions.check_failed`、`agent.versions.read_finished`（调试级）和 `agent.versions.read_failed`，只记插件和 Agent 的 ID、查询方式、比较结果、数量、耗时和代码，不记版本号、路径和网址。

规则全文见[契约的 CLI versions and installation](../../contract/v1/README.md#cli-versions-and-installation)，比较和回答的用例见 `fixtures/agents/cli-versions.json`。

### 进行中的输入、队列和问答

Core 区分三种输入：默认 `send` 在空闲且队列为空时开始新轮，`queue` 排到下一轮，`steer` 携带 `expectedTurn` 补充当前轮。插件先根据 CLI 的真实能力报告 `interactionCapabilities`；没有报告的能力默认关闭。立即补充必须等 CLI 确认后报告 `inputResolved`，拒绝时由 Core 把原输入交回宿主草稿，不把一次普通写入当作接收成功。

队列是 Core 内存中的 FIFO，最多 8 条、正文、附件元数据与非空引用的序列化内容合计 4 MiB。成功结束自动推进，失败或停止保留并暂停；用户用 `agents.updateQueue` 移除、调整顺序（`move`）、把一条排队输入立即补充给当前轮（`steer`，需带 `expectedTurn`，被拒时仍留在队列），或继续暂停的队列。`agents.cancel` 先进入 stopping，等真实 `turnEnded`，停止与完成竞争时仍保持队列暂停。宿主直接显示 Core 的 `interactionState`，不在界面维护第二套可用性规则。

支持提问的插件用 `questionRequested` 报告普通文本问题及不透明选项 ID，最多 8 批、每批 8 题、每题 16 选项。`agents.respondQuestion` 校验单选、多选、允许的文字及取消操作，然后通过 `didAnswerQuestion` 发给插件。四语 SDK 在处理器真正交付后报告 `questionAnswered`，失败保留请求和用户草稿供重试；插件不要重复确认。秘密输入不得转成普通文本提问。

本次扩展仍是 API-45 / `agents` 0 / `litheFunctions` 0。插件不能仅凭能力版本 0 推断宿主支持这些交互。字段、失败分类与日志归属见[正式契约](../../contract/v1/README.md#native-sessions)。四语 SDK 读取[同一组通知用例](../../contract/v1/fixtures/agents/native-session.json)，Core 和宿主读取[同一组应用交互用例](../../../../rust/fixtures/agents/turn-interaction-v1.json)。

### 输入触发、候选和引用

宿主在 `didStart` 带 `composerItems: true` 时，插件才可通过 `agents/report` 报告不带 `turn` 的 `composerItems`：每次整份替换，最多 512 项，空列表清除。项的 `kind` 为 `command`、`skill` 或 `mcp`，`id` 在同类中唯一，`source` 是最多 64 字节的不透明显示标签，不是固定枚举。省略能力标志表示旧宿主不支持，不能单凭 `agents` 0 推断。

桌面调用 Core 的 `agents.composerAnalyze {text, cursor}` 检测词首的 `/`、`$` 或 `¥`、`@`，分别得到 `command`、`resource`、`file`；词首只能在正文开头或空白后。`cursor`、替换区间和匹配高亮均为 UTF-8 字节偏移。`agents.composerSuggest {text, cursor, session?, agent?, limit?}` 在 Core 内匹配并排序，默认及最多返回 50 项。CLI 已报告的列表具有权威性，空列表也不回退；会话未开始或尚未报告时，按所选 Agent 回退到资源库中该 Agent 已启用的命令、技能和 MCP。命令插入 `/<name> `，技能及 MCP 始终插入 `$<name> `，`¥` 只作触发符。文件候选由宿主提供，触发检测仍由 Core 完成。

`agents.prompt` 可带最多 64 个 `{kind, id, name}` 引用，Core 校验后按最终正文的完整空白分隔 token 保留、按 `(kind, id)` 去重并保持顺序，非空时转发到 `didPrompt.references`；队列、补充和草稿恢复都保留它。宿主也可调用纯规则 `agents.composerReconcile {text, references}`。四语 SDK 提供候选报告和引用回调，默认仍调用已有提示处理器。无效报告复用 `plugin.host.invalidParams` / `plugin.host.limitExceeded`，整批不生效；Core 的输入错误码、字节限制、降级和隐私规则见[契约](../../contract/v1/README.md#composer-items-and-prompt-references)。失败复用现有统一日志，记录操作和稳定错误码，不记录草稿、候选或引用的 ID、名称；每次按键成功不写日志。本补充保持 API-45、`agents` 0、`pluginAPIVersion: 0`、`schemaVersion: 0`。

### 会话记录与用量

每个会话来源可声明 `parserVersion`。调整扫描结果的字段或含义时递增，单纯提升性能时保持原值。下次同步时，Core 按新版本重读该来源的文件。请在支持此字段的宿主发布后再发布含该字段的插件。

- 用户逐个 Agent 同意后，Core 才读取 `sessionSources` 声明的目录：只读匹配 `include` 的普通文件，不跟随符号链接；后端的 `scan` 函数把新增的行变成记录，`read` 函数把记录的范围变成标题或消息。
- Core 缓存记录，负责列表、全文搜索和统计；缓存不存正文，可以删除重建。
- `lithe/host/agents/usage` 按小时、天、Agent 或模型汇总用户已开启记录的 Agent 的用量，并带上最近的额度窗口。它只给数字和模型名，不含对话正文、标题、会话 ID 或工作目录，适合做跨 Agent 的统计和额度面板。
- `agentSessions.calls` 按时间倒序分页列出 `scan` 报告的每一次调用，带所属 Agent 和调用本身（模型、令牌数等），以及 Core 算出的费用、缓存命中率和速度，供用量页的请求列表和详情使用；不含正文。
- 请求摘要与定位：Core 向 `scan` 传 `promptRanges: true` 时，插件可以给每次调用报告 `promptRange`，即开启这一轮的用户提示在同一文件里的字节范围（只指用户输入的内容，不指工具结果或 Agent 追加的上下文；同一轮的调用可以共用一个范围，范围必须在调用的 `range.end` 之前结束）。Core 只存范围、不存正文。宿主给 `agentSessions.calls` 传 `previews: true` 时，Core 按搜索片段同样的上限通过 `read` 读出这段提示，给行带上 `promptPreview`（合成一行、最多 120 个字符，截断处加 `…`），读不到就不带，不报错。每行还带文件的 `readBytes` 和 `generation`，宿主用 `agentSessions.page` 以 `call.range.end` 向前、或以 `call.promptRange.start` 向后翻页，就能在会话里定位到这次调用。参见 [记录扫描样例](../../contract/v1/fixtures/agents/record-scan.json)。每行还带 `generation`、`size`，和 `call.range` 一起交给 `agentSessions.page` 就能定位到这次调用的消息；带 `context {tokens, window?, share?}` 说明这次调用的上下文占了多少：`tokens` 是提示的令牌数（输入、缓存读取和缓存写入），`window` 取自 Core 本次运行最近读到的插件模型列表里该模型的 `contextWindow`，没有就只给 `tokens`。按调用顺序画出来就是一个会话的上下文曲线。
- 插件可以在调用上报告 `account`（发起调用的账号或组织）、`purpose`（调用的用途，比如主对话、子代理、生成标题）、`cancelled`（中途取消，取消不算失败）和 `toolUses`（响应要求的工具调用次数）。`account` 和 `purpose` 是插件自己的叫法，Core 原样分组、筛选，不解释取值。`agentSessions.stats` 和 `agentSessions.calls` 可以按 `accounts`、`purposes`、`cancelled` 筛选，也可以用 `cwds` 按工作目录整段精确筛选（`/work/atlas` 不会连带 `/work/atlas-2` 或子目录，空字符串代表没记录目录的会话），统计还可以按 `account`、`purpose` 分组或拆分；汇总多了 `cancelledCalls` 和 `toolUses`，取消的调用不计入速度和首字时间。按 `cwd` 分组时，每个目录带上和会话列表相同的 `category`，宿主可以用同一规则按项目归类。带 `overview` 的统计再加 `overview.speeds: true`，同一次读取就给出模型速度排名 `speeds`，规则和不带 `overview` 时相同。
- `agentSessions.stats` 带 `sessions: {top?}` 时给出按会话的统计：会话数，以及每个会话的调用数、令牌数、费用和时长的平均值、p50、p90、p99 和最大值（最近秩法，每个分位数都是某个真实会话的值），和最贵的至多 50 个会话；带 `messages: true` 并按小时或天分组时给出每个时间段的消息数（插件报告的可搜索片段，复制的文件和子代理文件不重复计算）。按天分组、范围一年就能画 53 周的热力图。
- 在终端继续一条会话：插件在 `terminal.resumeArguments` 里声明恢复参数（如 `["--resume", "${sessionID}"]`），列表里的会话带 `resumable`。宿主调用 `agentSessions.resume` 拿到参数、工作目录和按 POSIX shell 或 PowerShell 转义好的可复制命令行，再用已有的终端形式运行；需要 `agents.run`。Core 只接受由字母、数字和 `.`、`_`、`:`、`-` 组成、不以 `-` 开头的会话 ID，会话文件里的 ID 不会变成 CLI 选项或 shell 语法。
- 归档：`agentSessions.archive {agent, sessionID, archived}` 给一条会话加上或去掉归档标记。标记是 Lithe 自己的，存在 `dataDirectory` 的 `archived-sessions.json`（仅所有者可读写），不改 Agent 的会话文件；只接受用户发起的请求。`agentSessions.list` 的 `archived` 取 `include`（默认）、`hide` 或 `only`，分页和计数一起按它筛选，已归档的会话带 `archived: true`。`agentSessions.forget` 同时清掉该 Agent 的归档标记。
- `agentSessions.search` 在限制命中数前按 `list` 的 `archived` 规则筛选。归档标记序列化后超过 16 MiB 时拒绝保存，保留原文件。
- `agentSessions.files {agent, sessionID}` 只接受用户请求，返回 `trashable` 与最多 256 个文件的 `path`、`otherSessions`、`size`（字节）、`modifiedMs`（Unix 毫秒）、`generation`。计数排除直接子会话，但任何共用、链接、截断、内容或来源变化都会阻止操作。宿主在提示前和确认后均须得到 `trashable: true`，比对文件列表和原生身份后再移到废纸篓。Core 不移动文件。
- `agentSessions.export` 把一条会话导出为 Markdown：用户消息、回复、每次工具调用一行和时间，不含思考和工具输出；`maxBytes` 限制大小，`keep` 选择保留开头还是结尾。标题、表头和省略提示等文字全部由宿主在必填的 `labels` 里按界面语言传入，Core 不带默认文字。换一个 Agent 继续时，宿主导出（保留结尾），用 `agents.start` 启动另一个 Agent，再用第一条 `agents.prompt` 把内容发过去。
- 子代理明细：插件的 `scan` 在请求带 `threads: true` 时报告 `threads`（子代理的线程 ID、上级线程、类型、开始时间和任务所在的范围），调用用 `threadID` 指明所属线程。`agentSessions.subagents` 把两者合起来，给出每个子代理的调用和用量；插件什么都不报告时返回空列表。Core 不认识任何 Agent 的子代理格式。
- 列表的 `counts` 给每个目录分组标出 `category`：磁盘或共享的根目录（`root`）、临时目录（`temporary`，macOS、Linux、Windows 的临时目录规则都适用）、主目录下以 `.` 开头的隐藏文件夹（`hidden`），供宿主把它们归到“其他文件夹”。
- `agentSessions.search` 带 `snippets: true` 时，每个命中带 `snippet`（第一个命中词前 36 个字符到后 120 个字符，截断处加 `…`）和 `snippetMatches`（片段内命中词的 UTF-8 字节区间，多词、不分大小写、重叠合并），匹配规则与搜索索引一致；超过读取上限的命中不带片段，不报错。
- 以上操作对 Agent 的会话文件都只读：Core 不删除、不移动、不改写它们。
- 连续浏览正文用 `agentSessions.page`，按返回的字节边界向前或向后读取。恢复会话前先同步并固定 `readBytes`，历史与新的会话事件分别保存，避免把旧提示误当成新轮次。Core 向普通 `read` 函数传 `messageIDs: true` 时，插件可返回稳定的消息 `id` 来识别同一消息的镜像；省略或为 `false` 时不得返回 `id`，保证旧 Core 仍接受原来的结果。没有稳定标识的格式省略 `id`，不按文本去重。四语 SDK 的普通 JSON 函数处理器直接支持这个可选参数。参见 [读取样例](../../contract/v1/fixtures/agents/record-read.json)。

### 用量功能：额度刷新、自定义价格、货币汇率和额度提醒

Agent 的 `usage` 声明插件实现了哪些用量功能：`rateLimits`（用户要求时读取当前额度的后端函数）、`exchangeRates`（给出美元汇率的后端函数）、`customPrices`（用户可以给这个 Agent 的模型设价格）、`rateLimitAlerts`（用户可以给额度窗口设提醒）。没声明的功能，`agentUsage.*` 命令以 `agentUsage.notDeclared` 拒绝，宿主据此显示“该插件不支持这项功能”；目录里的 `usage` 只说每项是否支持，不给函数 ID。

- Core 定义形状、检查插件的回答、保存用户的设置；插件实现功能。Core 不为这些功能联网，插件怎么拿到额度和汇率是插件自己的事。
- `agentUsage.refreshRateLimits` 调用插件的 `rateLimits` 函数，回答形状和会话事件里的 `rateLimits` 相同，Core 把它存为这个 Agent 最新的额度快照。
- `agentUsage.setPrice` 保存用户给某个模型设的价格（美元/百万令牌），这个 Agent 的调用先用它，再用价格表；没有价格表时也生效。
- `agentUsage.refreshExchangeRates` 向插件要若干货币对美元的汇率，`agentUsage.setCurrency` 选择显示的货币。费用始终以美元给出，选了货币时统计结果带 `currency {code, perUSD, atMs}`，由宿主换算显示。
- `agentUsage.setAlert` 给一个额度窗口设至多 4 个百分比阈值。额度快照的窗口带 `alert {thresholds, reached?}`；新的快照达到更高阈值时 Core 记 `agent.usage.alert_hit` 日志，怎么提醒用户由宿主决定。
- 额度历史：Core 保存的每个额度快照都按窗口记一个点，同一周期内至少间隔 5 分钟，新周期必定开新点，保留 35 天、每个窗口最多 4000 个点。`agentUsage.rateLimitHistory` 按窗口和时间范围查询。
- 设置和历史是用户数据，存在宿主在 `agentSessions.configure` 里给的 `dataDirectory`（平台应用数据目录，不是缓存目录）里的 `usage-settings.json` 和 `rate-limit-history.json`，仅所有者可读写。读不出的设置文件改名为 `usage-settings.unreadable.json` 保留。`agentSessions.forget` 删除该 Agent 的额度历史，价格和提醒保留。
- 改设置和向插件要数据只接受用户发起的请求（`agentUsage.userActionRequired`）。命令、字段和拒绝码见[契约的 Usage features](../../contract/v1/README.md#usage-features)。

### 资源库：指令、技能、MCP 服务器与 Hooks

宿主的 Agent 资源库把指令、技能、MCP 服务器、Hooks、子代理、斜杠命令、规则和环境变量存一份，用户按 Agent 开关后，Core 写进每个 CLI 自己的配置。插件只声明 `configuration`：

- `instructions`、`skills`：CLI 读取的用户指令文件和用户技能目录。Core 自己读写它们：指令文件里 Core 只写自己的一块（见下面的“指令文件”），块外的文字都是用户的、逐字节保留；技能以符号链接放进技能目录，资源库外的技能只显示、不改。
- `files` 和 `read`、`edit`：保存 MCP 服务器、Hooks 和环境变量的 CLI 配置文件。只有后端认识它们的格式：`read` 报告文件里有哪些服务器、Hooks 和环境变量，`edit` 只改 Core 给的暂存副本，并保留文件里其他内容；Core 校验后用原子替换写回，文件在此期间被改动就拒绝。`edit` 回答没有改动（或副本和文件一样）时不写文件，但 Core 会用文件的新副本再读一遍，确认文件里确实已经是要求的状态，否则是 `agentLibrary.editNotApplied`，插件忽略改动不能当成“已经是这样”。
- `mcpServers`：CLI 的 MCP 服务器能保存什么。`transports` 是 CLI 支持的连接方式（`stdio`、`http`、`sse`，不写就是全部）；`fields` 是 CLI 能保存的额外字段：`environment`（环境变量）、`headers`（请求头）、`enabled`（开关）、`disabledTools`（禁用的工具）、`startupTimeout`、`callTimeout`（启动和单次调用超时），不写就是一个都不保存。Core 只往 Agent 里写它声明的字段，见下面的“MCP 服务器”。
- `hooks`（`agents` 0 内的补充）：CLI 对通用 Hook 事件和匹配器的叫法。`events` 把 CLI 支持的每个通用事件映射成 `{event, matchers?}`：`event` 是 CLI 自己的事件名，`matchers` 把该事件能收窄到的匹配器映射成 CLI 自己的匹配器。没声明的事件或匹配器就是 CLI 不跑或收窄不了。不同的通用事件不能用同一个 CLI 事件名，同一事件里的不同匹配器也不能用同一个 CLI 匹配器，这样读回来才能唯一对上。需要 `read`。见下面的“Hooks”。
- `subagents`、`commands`、`rules`（`agents` 0 内的补充）：CLI 放用户子代理、斜杠命令、规则的目录，每项一个文件。`{roots, extension, fields?}`：`extension` 是文件名 `.` 之后的部分（小写字母、数字，可用单个 `.` 连成几段，如 `md`、`toml`、`agent.md`，不带开头的 `.`），`fields` 是 CLI 能保存的该类字段（子代理 `model`、`effort`、`tools`、`skills`、`mcpServers`；命令 `argumentHint`、`model`；规则 `paths`），不写就是一个都不保存。需要 `read`。见下面的“子代理、斜杠命令与规则”。
- CLI 自己装的内容（比如 CLI 插件带来的 MCP 服务器、Hooks、技能、子代理和命令）标为 `origin: "agent"`，宿主只显示、不改。
- 宿主按插件声明的 `displayName` 和 `icon` 显示每个 Agent，不按名字特殊处理。

所有改动都只能由用户的操作发起；Core 只读写声明的路径；插件没有获得 `agents.configuration` 授权时，它的 Agent 以 `mayConfigure: false` 列出，Core 什么都不读、不改。Core 替换指令文件或配置文件之前都先备份，见下面的“修改前备份与恢复”。命令见 Rust Core API 的 `agentLibrary.*`。

`agentLibrary.read` 可以带可选参数 `query`（名称、备注、描述等文字，忽略大小写）、`agent` 加 `presence`（`present` 或 `missing`，两者一起给）和 `sort`（`name` 或 `agentCount`）。不带参数时结果和以前完全一样；带了参数，资源库本身仍完整返回（`save` 要整份替换），另加 `matches`，按顺序列出留下的 MCP 服务器名、Hook `id`、技能名、子代理/命令/规则名和环境变量名。`read` 还回答资源库目录 `directory`、每一项按 Agent 的状态原因 `stateDetails`，以及 Agent 里有、资源库里没有的条目分组 `found`（见下面的“只在 Agent 里的条目”）。

### MCP 服务器

资源库的服务器除了名称、连接方式、命令、参数和 URL，还可以有环境变量 `environment` 或请求头 `headers`（`{name, value?}`）、备注 `note`、开关 `enabled`、`pausedAgents`（关掉时被拿掉的 Agent，打开时再放回）、禁用的工具 `disabledTools`、启动和单次调用超时（秒），以及图标 `icon`（`{type, data}`，PNG、JPEG、GIF 或 WebP，Base64 解码后不超过 32 KiB，Core 不联网取图标）。备注、图标和 `pausedAgents` 只留在资源库里。

- **值只写不读**：环境变量和请求头的值存在 `library.json`（只有所有者可读写）。`read` 只给 `{name, valueSet}`；`save` 里不带 `value` 的变量沿用资源库里同名服务器同名变量的值，改名的服务器用 `renamedFrom` 给出原名。`put` 时把值交给插件的 `edit`，插件的 `read` 也报告值，这样 Core 才能判断 Agent 里是不是资源库的那一份，也能把值一起导入。除了 `parseServers` 的回答，任何回答、拒绝和日志都不带值。
- **按声明写入**：Agent 不支持的连接方式不写（`agentLibrary.transportUnsupported`）；带环境变量或请求头的服务器只写进能保存它们的 Agent（`agentLibrary.fieldUnsupported`），且每个都要有值（`agentLibrary.valueMissing`）；关掉的服务器只以 `enabled: false` 写进能保存开关的 Agent，别的 Agent 不写（`agentLibrary.serverOff`），由宿主 `remove` 并记进 `pausedAgents`；禁用的工具和超时只写给能保存的 Agent，否则略过，并在 `stateDetails` 的 `unsupportedFields` 里列出。
- **状态**：`on` 是 Agent 里同名服务器就是 `put` 会写的那一份（只比较 Agent 能保存的字段）；`conflict` 是同名但不同；`unsupported` 是 Agent 没有、也放不进去（`reason` 给出原因）；其余是 `off`。
- **从 Agent 导入**：`apply` 的 `{category: "mcpServers", op: "import", name, revision}` 把 Agent 的服务器连同值一起放进资源库，不改 Agent 的文件；资源库已有同名是 `agentLibrary.serverExists`，满了是 `agentLibrary.libraryFull`。
- **粘贴解析**：`agentLibrary.parseServers {text}` 把用户粘贴的 JSON（可带注释和末尾逗号，也可以只是一个 `"名称": {…}` 成员）解析成 `save` 用的服务器，不保存。支持 `mcpServers`、`servers`、`context_servers`、`mcp` 下的服务器表、单个服务器对象、服务器数组和名称到服务器的对象；语法错误给出行和列（按字符计），条目问题给出 JSON 指针和原因。
- **检查服务器**：`agentLibrary.checkServer {server, environment?, stderr?}` 按 Agent 连接的方式检查资源库里的一个服务器：MCP `initialize`、`notifications/initialized`，再读 `tools/list` 的各页，别的都不调用。用资源库里的值和超时（没写是 30 秒，最多 120 秒）；有变量没有值是 `agentLibrary.valueMissing`；同一服务器同时只检查一次、总共最多四个（`agentLibrary.checkBusy`）。`stdio` 服务器只在本机、在用户主目录里启动，环境是 Core 继承的环境、宿主给的 `environment`（比如登录 shell 的 `PATH`）、服务器自己的变量依次覆盖；检查结束一定结束它的整个进程树，失败和超时也一样。`http`、`sse` 服务器只检查回环地址（`localhost`、`127.0.0.0/8`、`::1`），别的地址回答 `unsupported`、`reason: "remoteAddress"`，回环上的 `https` 回答 `reason: "secureConnection"`，都不发请求。回答给出结果类别 `result`（`ok`、`startFailed`、`exited`、`unreachable`、`timedOut`、`handshakeFailed`、`protocolError`、`unsupported`）、停在哪一步 `step`、退出码、HTTP 状态或 JSON-RPC 错误码、`serverInfo`，以及工具列表 `tools`（最多 500 个，资源库 `disabledTools` 里有的标 `disabled: true`）；宿主据此改 `disabledTools`，仍用 `agentLibrary.save` 保存。标准错误可能带机密，只在 `stderr: true` 时回传摘要：去掉检查传入的每个变量值、只留最后 8 行、最多 2 KiB，日志永远不记。
- **服务器进程**：`agentLibrary.serverProcesses {agentTools?}` 用各系统自己的接口（不运行 `ps`、`kill` 等程序）列出本机命令行启动了资源库 `stdio` 服务器的进程：命令行按词比较，以服务器的参数结尾、前面有服务器程序的文件名（Windows 忽略大小写和 `PATHEXT` 扩展名），同一进程树只列最上面一个；Core 自己和正在检查的进程不列。每个给出 `processID`、`startKey`、启动时间、服务器名、子孙进程数、父进程，能判断时给出启动它的 Agent（正在运行的会话，或运行宿主在 `agentTools` 里给出的工具路径的进程）。`agentLibrary.endServerProcess {processID, startKey}` 在用户确认后结束这个进程和它启动的所有进程（macOS、Linux 先 `SIGTERM`，两秒后 `SIGKILL`；Windows 直接结束），最多等五秒；进程已不在是 `agentLibrary.processGone`，不是列表里的服务器进程是 `agentLibrary.notServerProcess`。这三个命令都只接受用户发起的请求，日志只记服务器在资源库里的序号、结果类别和计数。

### Hooks

资源库的 Hook 是 `{id, name?, description?, event, matcher?, command, timeoutSeconds?}`。名称 `name` 和描述 `description`（最多 1024 个字符）只留在资源库里，不交给插件，也不写进 Agent。`event` 有两种写法：

- **通用事件**：各 CLI 都有、只是叫法不同的时机。Core 只认下面五个，以及各自能收窄到的匹配器；插件在 `configuration.hooks` 里声明自己 CLI 的叫法（`read` 里 Agent 条目的 `hookSupport`），Core 写入时换成 CLI 的事件名和匹配器，读回时再换回来。

  | 事件 | 时机 | 匹配器 |
  | --- | --- | --- |
  | `turn-end` | Agent 答完一轮 | 无 |
  | `after-tool` | 工具调用结束后 | `shell`（执行命令的工具）、`edit`（改文件的工具） |
  | `before-tool` | 工具调用开始前 | `shell`、`edit` |
  | `prompt-submit` | 用户发出提示、Agent 读到之前 | 无 |
  | `session-start` | 会话开始 | `startup`（新会话）、`resume`（恢复的会话）、`clear`（清空对话后）、`compact`（压缩上下文后）、`fork`（分叉出的会话） |

- **CLI 自己的事件**：比如 `PreToolUse`，配 CLI 自己的匹配器，原样写进 `read` 的 `hookEvents` 列出了该事件（或什么都没列）的 Agent。

通用事件名都带 `-`，CLI 的事件名只有字母、数字和 `_`，两种写法不会混淆。通用 Hook 不带匹配器时对所有工具或所有启动方式都运行。`read` 另外回答 `portableHookEvents`（通用事件和各自的匹配器，供宿主列出选项）；Agent 条目里的 Hook 能按插件声明对上某个通用事件和匹配器时带 `portable: {event, matcher?}`，`found` 也按通用事件归组，同一个 Hook 在两个叫法不同的 CLI 里只算一组。

Hook 放不进某个 Agent 时，`put` 被拒绝，`stateDetails` 的 `reason` 给出下表里第一个成立的原因；已经是 `on` 的没有原因：

| 原因 | 什么时候 |
| --- | --- |
| `agentLibrary.noTarget` | 插件的 `read` 没给 Hooks 指定文件 |
| `agentLibrary.hooksNotDeclared` | Hook 用的是通用事件，插件没有声明 `configuration.hooks` |
| `agentLibrary.unsupportedEvent` | 插件没声明这个通用事件，或要写入的事件不在 `read` 列出的 `hookEvents` 里（列表为空表示都支持） |
| `agentLibrary.unsupportedMatcher` | Hook 用了插件没为该事件声明的匹配器；不收窄就写进去会在用户不想要的地方运行，所以不写 |

`apply` 的 `{category: "hooks", op: "remove", id}` 按资源库 Hook 写入这个 Agent 时的样子移除；`{category: "hooks", op: "remove", hook}` 按 Agent 条目里的样子移除；两者只能给一个，否则是 `agentLibrary.invalidChange`。插件的 `read` 和 `edit` 始终只用 CLI 自己的事件名和匹配器。详见[契约的 Hooks](../../contract/v1/README.md#hooks)。

### 子代理、斜杠命令与规则

子代理、斜杠命令和规则在资源库里各是一份文档 `{name, description?, body, fields?}`，写进 Agent 时是插件声明的目录里的一个文件，格式是 CLI 自己的。Core 不认识任何 CLI 的格式：它自己列目录，插件的 `read` 说出每个文件里是什么，`edit` 把一份文档写进某个文件的暂存副本。

| 类别 | `description` | `fields` |
| --- | --- | --- |
| `subagents` | 必填，CLI 靠它挑选子代理 | `model`、`effort`（文字）；`tools`、`skills`、`mcpServers`（列表） |
| `commands` | 可选 | `argumentHint`、`model`（文字） |
| `rules` | 没有 | `paths`（列表） |

- `name` 是 1–64 字节的小写字母、数字、`-` 和 `_`，以字母或数字开头和结尾，不是 `con` 这类 Windows 设备名，在类别内唯一；Agent 里还没有同名文档时，它决定文件名 `<name>.<extension>`。`description` 最多 8192 个字符，`body`（子代理的提示词、命令的内容、规则）最多 128 KiB，都不能为空白或含 NUL。字段的文字和列表项是 1–512 个字符、首尾无空白和控制字符，列表 1–64 项且不重复；Core 只检查这些，值原样交给插件，含义由 CLI 决定。
- **按声明写入**：插件没声明该类别的目录，或目录解析不出来，就不写（`agentLibrary.noTarget`）。`tools` 和 `paths` 会收窄文档的作用范围（子代理能用的工具、规则适用的文件），CLI 不保存它们时不写，否则文档会做比用户要求更多的事（`agentLibrary.fieldUnsupported`）；其他 CLI 不保存的字段写入时去掉，列在 `unsupportedFields` 里。Agent 自己已有同名文档时替换它所在的文件；没有时写 `<name>.<extension>`，这个文件必须还不存在，否则是 `agentLibrary.fileTaken`（那里有插件读不成同名文档的东西）。
- **状态靠写入记录**：Core 每写入一份，就在 `state.json` 里按 Agent 记下文件、写入字节的 SHA-256 和交给 `edit` 的文档的 SHA-256。文件之后被改过（手改或 CLI 改），或资源库的文档之后改了，就对不上，即使内容又改回一样。`on`：Core 写入的就是资源库现在这份，文件还是那些字节；`conflict`：Agent 有同名文档但不是这份，`put` 替换不了时给出原因；`unsupported`：Agent 没有、`put` 也会被拒（`agentLibrary.noTarget`、`agentLibrary.fieldUnsupported` 或 `agentLibrary.fileTaken`）；`off`：Agent 没有、`put` 能写。目录读不了的 Agent 在该类别没有状态。
- **写入与删除**：`put` 先把文件（或空内容）拷到 `staging/`，让 `edit` 改副本，再用 `content: true` 让 `read` 读副本，必须读回同一份文档：名称、描述、正文（各自去掉首尾空白后比较）以及 Agent 保存的每个字段（列表不论顺序），否则是 `agentLibrary.editNotApplied`；然后像服务器一样备份、原子替换并记录。文件已经是这份时回答 `changed: false`，读回确认后补上记录。`remove` 删除用户自己的、存有这个名字的文件，删前逐个备份，链接只删链接本身；文件在 Core 列目录之后变了是 `agentLibrary.fileChanged`，Agent 自己的文件里没有是 `agentLibrary.notInAgent`；CLI 自己装的从不删除。
- **从 Agent 导入**：`apply` 的 `{category, op: "import", name, revision}` 用 `content: true` 读出 Agent 自己文件里的整份文档放进资源库，并把这个文件记为资源库那份，二者都不变时就是 `on`；不改 Agent 的文件。资源库已有同类同名是 `agentLibrary.itemExists`，满了（每类 256）是 `agentLibrary.libraryFull`，文档不合资源库规则（比如名字不合规、子代理没有描述）是 `agentLibrary.invalidLibrary`。
- Core 自己列目录：UTF-8 文件名以 `.<extension>` 结尾且前面至少一个字符、不以 `.` 开头、无控制字符、不超过 255 字节，是普通文件或指向普通文件的链接；最多 256 个，按名称取前面的。目录不存在就是空的。Core 最多读一个文档文件的 1 MiB（比对记录或备份），更大的文件不会是 `on`，删除时是 `agentLibrary.fileTooLarge`。

详见[契约的 Subagents, commands and rules](../../contract/v1/README.md#subagents-commands-and-rules)。

### 环境变量

资源库的 `environment` 存用户要交给各 CLI 启动的进程的环境变量，例如设置文件里的一块变量。插件的 `read` 用 `targets.environment` 指出存放它们的声明文件并报告它们，`edit` 在该文件的暂存副本里写入或删除一个，流程和 MCP 服务器一样。

- 资源库变量是 `{name, value?, note?}`：`name` 是 1–128 个 ASCII 字母、数字和 `_`，不以数字开头；`value` 最多 32 KiB、不含 NUL；`note` 是用户自己的备注（最多 1024 个字符），不写进 Agent。最多 256 个。
- **值只写不读**：值存在 `library.json`（只有所有者可读写）。`read` 里资源库变量是 `{name, valueSet, note?}`，Agent 的变量是 `{name, valueSet, origin, provider?, inLibrary}`，都不带值；`save` 里不带 `value` 的变量沿用资源库同名变量的值，改名的用 `renamedFrom` 给出原名。`put` 把值交给插件的 `edit`，插件的 `read` 也报告值，Core 才能判断 Agent 里是不是资源库那份、才能导入。任何回答、拒绝和日志都不带值，日志也不带变量名。
- **状态**：`on` 是 Agent 有这个变量且值和资源库一样；`conflict` 是同名但值不同，或插件没报告值，资源库没有值可写时原因是 `agentLibrary.valueMissing`；`unsupported` 是 Agent 没有、也写不进（插件没指定文件 `agentLibrary.noTarget`，或资源库没有值 `agentLibrary.valueMissing`）；否则 `off`。
- **从 Agent 导入**：`{category: "environment", op: "import", name, revision}` 按“报告了值且是用户自己的 → 报告了值 → 用户自己的 → 第一个”的顺序取一份，连值一起放进资源库；插件没报告值就不带值导入，用户补上后才能 `put`。资源库已有同名是 `agentLibrary.itemExists`。

详见[契约的 Environment variables](../../contract/v1/README.md#environment-variables)。

### 资源库里的技能

资源库的每个技能是 `skills/<name>/` 目录（不是链接），里面有 Core 能打开的普通文件 `SKILL.md`，用 YAML front matter 给出 `name` 和 `description`。Core 按 YAML 的规则读这两个值：不加引号的值遇到注释就结束（值开头的 `#`，或空格、制表符后面的 `#`）；单引号、双引号里的 `#` 是正文，引号后面可以跟注释；`|`、`>` 块里的每一行都是正文。技能名是 1–64 字节的 ASCII 字母、数字、`.`、`_`、`-`，不以 `.` 开头。`read` 最多列出 512 个技能，超出时取按名字排序的前 512 个，每次都一样；Agent 技能目录也是如此。

新建或拷入的技能另外不以 `.` 结尾、不是 `con` 这类 Windows 设备名。名字比较忽略大小写：和 `read` 列出的技能同名是 `agentLibrary.skillExists`；和 `skills/` 里其他东西同名是 `agentLibrary.skillNameTaken`，包括文件、链接、没有能打开的 `SKILL.md` 的目录，以及排在 512 个之外的技能，它们都不在 `read` 里，要用户到资源库目录（`read` 的 `directory`）删掉或改名；`read` 已经列出 512 个时是 `agentLibrary.libraryFull`。技能先在 `staging/` 里做好，再整个移进 `skills/`，不会盖掉任何已有的东西。以下命令（`agents` 0 内的补充）里，改动资源库的只接受用户发起的请求，都不联网：

- **新建**：`agentLibrary.createSkill {name, description, body?}` 写出带 `name`、`description` 的 front matter，后面是 `body`（不给就是标题 `# <name>`）。描述的换行和连续空白合成一个空格，1–1024 个字符，不含其他控制字符（`agentLibrary.invalidSkillDescription`）；文件不超过 64 KiB。回答 `{name, revision}`。
- **读写 `SKILL.md`**：`agentLibrary.readSkill {name}` 整份回答 `text` 和 `revision`（文件的 SHA-256），以及技能里其他普通文件的清单 `files`（`{path, size}`，最多 1024 个，超出时 `truncated: true`）；其他文件只列名字和大小，不读不写。`agentLibrary.writeSkill {name, revision, text}` 在文件仍是 `revision` 时整份替换（否则 `agentLibrary.revisionChanged`）：文本要以两行 `---` 之间的 front matter 开头（`agentLibrary.invalidSkillFile`），`name` 等于技能名或文件现在写的名字（`agentLibrary.skillNameMismatch`），`description` 合规（`agentLibrary.invalidSkillDescription`）。替换前先备份，备份不成功就不改（`agentLibrary.backupFailed`）；内容没变回答 `changed: false`，什么都不写。
- **从本机文件夹安装**：`agentLibrary.importSkill {directory}` 把用户选的文件夹拷进资源库。`SKILL.md` 要是普通文件、不是链接（`agentLibrary.notSkill`）；拷贝用不跟随链接的句柄读取，不会读到文件夹外面，文件夹里的链接和 `.git`、`.DS_Store` 都略过（计入 `skipped`），设备、套接字、管道等特殊文件整体拒绝（`agentLibrary.specialFile`），最多 1024 个文件、16 MiB、16 层（`agentLibrary.skillTooLarge`），保留可执行位。拷贝失败不留下任何东西。`sources.json`（仅所有者可读写）记下来源：路径、安装时间 `installedAtMs` 和拷入内容的摘要；`read` 的技能带 `source: {path, installedAtMs}`。从 Agent 导入的 `{agent, name}` 和新建的技能没有来源。
- **检查来源**：`agentLibrary.checkSkillSources {names?}` 对每个有来源的技能回答 `{name, path, installedAtMs, state, reason?, edited}`：`state` 为 `unchanged`、`changed` 或 `unavailable`（`reason` 是重新安装会给的拒绝码，如 `agentLibrary.sourceMissing`）；`edited` 表示资源库里的副本是否已和当初拷入的不同。它读来源文件夹的全部文件，只读不改。
- **从来源重新安装**：`agentLibrary.reinstallSkill {name, discardEdits?}` 按 `importSkill` 的规则重新拷一份，换掉资源库里的那份。没有来源是 `agentLibrary.noSource`；资源库的副本被改过时要 `discardEdits: true`，否则 `agentLibrary.skillEdited`；内容相同回答 `changed: false`。被换下的目录移到该技能的备份里，移不过去就什么都不改（`agentLibrary.backupFailed`），新副本放不进去就把原目录放回（`agentLibrary.writeFailed`）。链接进 Agent 的技能立刻读到新内容。
- **删除**：`agentLibrary.removeSkill {name}` 去掉已授权 Agent 里的链接，再删掉技能、它的来源记录和备份。

详见[契约的 Library skills](../../contract/v1/README.md#library-skills)。

### 只在 Agent 里的条目

`read` 的 `found` 把 Agent 里有、资源库里没有的条目按项归组，宿主不用自己再比：MCP 服务器按名称，Hooks 按事件、匹配器、命令和超时（能对上通用事件的按通用事件和匹配器），技能按名称（先是技能目录里的，再是 CLI 自己装的），子代理、命令、规则各自按名称（用户自己的文件按字节比较，CLI 自己装的按描述），环境变量按名称（按值区分写法）。每组列出各 Agent 的副本和它是第几种写法（`variant`），资源库有同名项时标出副本和资源库那份是否不同（`differsFromLibrary`），并说明能否导入、从哪个 Agent 导入（`importFrom`）或为什么不能（`reason`）。两个副本只差在值上也算两种写法，但组里不带值。

### 指令文件

资源库可以有多套指令（最多 64 套），每套有自己的开关 `on` 和 Agent 列表 `agents`（空表示所有 Agent）。一个 Agent 拿到的指令是：按 `sets` 顺序、开着且给它的每一套的文字，再加上该 Agent 的 `extra`，各段之间空一行，末尾一个换行。旧资源库用 `active` 指定唯一一套，Core 读取时把它换成“这一套开、其余关”，拼出来的指令逐字节不变；`read` 不再回答 `active`，`save` 带 `active` 以 `agentLibrary.invalidLibrary` 拒绝。

- **只写自己的块**：Core 在指令文件里只写 `<!-- lithe:begin (written by Lithe from the agent library) -->` 和 `<!-- lithe:end -->` 之间的内容。块外每一行都是用户的，逐字节保留，只把紧挨块的空行收成一行；新块放在用户文字之后；多出来的块和落单的标记行会被清掉；指令为空时去掉整块。资源库文字里的 `<!-- lithe:` 写成 `<!-- lithe :`，不会提前结束块。重复写入不会让文件变大。
- **状态**：`agentLibrary.read` 的 `instructions` 是 `{path, state, ownLines?}`，`state` 为 `absent`、`noBlock`、`current`、`stale`（资源库变了，或块不止一个）、`edited`（块里有不是 Lithe 写的内容）、`tooLarge`、`unreadable`（读不了或不是 UTF-8）；`ownLines` 是块外用户自己文字的行数。
- **保存后同步**：`save` 存下资源库后，Core 给每个跟随资源库（`enabled`）的 Agent 写块，回答 `instructions`：每个 Agent 一条 `{agent, result, reason?}`，`result` 为 `written`、`unchanged`、`skipped`（`edited` 的块不覆盖，或未授权、没有指令文件）或 `failed`（`reason` 是拒绝码）。一个 Agent 失败不影响别的，资源库照样保存。
- **覆盖被改的块**：`apply` 的 `{category: "instructions", op: "write", replace?}` 写单个 Agent；块被用户改过时要 `replace: true`，否则 `agentLibrary.otherInstructions`。
- **旧文件迁移**：旧 Core 整份写过、内容和记录的哈希一致的文件，下次写入时整份换成块；其余没有块的文件都当作用户文字，块直接追加在后面，不用确认。
- **并入资源库**：`apply` 的 `{category: "instructions", op: "import", id, name?, revision, replace?}` 把块外的用户文字移进资源库：带 `name` 是新建一套（只给这个 Agent；`id` 已存在是 `agentLibrary.setExists`），不带是追加到已有的那一套（不存在是 `agentLibrary.unknownItem`，已经包含同样文字就不重复）。Core 先备份文件，再让文件只剩块，然后保存资源库；资源库存不下就把文件放回。回答 `{changed, revision, instructions}`，`instructions` 同 `save`。
- **恢复后不再跟随**：`agentProviders.restore` 放回指令文件时，同时把该 Agent 的 `enabled` 关掉（回答 `unfollowed: true`），以免下次保存又把块写进恢复的文件。

详见[契约](../../contract/v1/README.md#instruction-files)。

### 模型与模型供应商

`configuration` 里再声明 `providers: {read, edit?, operations?, listKeptBy?, editsHeaders?, probe?, probes?}`，宿主就能显示 CLI 当前用的模型、可用的模型供应商、配置档和登录账号标签，并让用户修改。它和 MCP 服务器、Hooks 共用 `files`、`agents.configuration` 授权和暂存副本流程：

- `read` 报告 `litheAgentProviders` 快照，每个值带来源层（`user`、`profile`、`default`、`environment`）和来源文件或变量名；`edit` 只改 Core 给的暂存副本，Core 再读一遍副本确认改动生效后原子替换；`edit` 回答没有改动时，Core 同样确认文件里已经是要求的状态，否则是 `agentProviders.editNotApplied`。
- `operations` 列出 `edit` 支持的操作（`addProvider`、`updateProvider`、`removeProvider`、`setProviderEnabled`、`setModel`、`setEffort`、`setSpeed`、`setModelMenu`、`setProvider`、`setProfile`）；没列出的操作 Core 在调用插件前就以 `agentProviders.unsupportedOperation` 拒绝。
- **密钥只写不读**：`addProvider`、`updateProvider` 可以带 `key`（1–1024 字节，不含控制字符和换行，否则 `agentProviders.invalidKey`），`updateProvider` 可以带 `clearKey: true`，两者同时给是 `agentProviders.invalidChange`，都不给就保留原来的密钥。Core 只在内存里把密钥交给插件的 `edit`，任何回答、日志、事件和错误都不带它；读取只回答 `keySet` 表示有没有密钥。密钥的环境变量名 `keyVariable`、请求头和查询参数只给名字，快照里没有能放值的字段，多一个字段整份拒绝。CLI 把端点写在设置文件的环境变量块里时，插件把它报成该供应商的 `baseUrl`，块里其他变量只把名字放进 `environmentNames`。
- 端点只能是不带用户名、密码、查询和片段的 `http`/`https` 地址；名称、列表都有上限。
- 插件不得读取 CLI 的凭据文件（如 `auth.json`、`.credentials.json`）和系统钥匙串，账号标签只来自不含凭据的设置或 CLI 命令。
- 被环境变量覆盖的当前模型、供应商或配置档改文件不会生效，Core 以 `agentProviders.overridden` 拒绝；CLI 内置的供应商只显示，不能改或删。
- **由 Lithe 保存供应商列表**：配置里只能放一个自定义端点的 CLI，插件声明 `listKeptBy: "lithe"`。Core 把用户保存的供应商 `{id, name, baseUrl, protocol?, model?}` 和“插件是否存了密钥”记在资源库目录的 `saved-providers.json`（仅所有者可读写，不含密钥）；密钥由插件用 `lithe/host/credentials/set|get|delete`（`credentials.store` 权限）存在自己的命名空间。读取时正在用的自定义供应商按 `baseUrl` 对上已保存的供应商，没在用的已保存供应商以 `origin: "lithe"` 追加。重复的 ID 是 `agentProviders.providerExists`，重复的端点是 `agentProviders.endpointExists`，删正在用的供应商是 `agentProviders.activeProvider`。Core 先存列表再调用插件，插件失败就把列表恢复原样。
- **备份与恢复**：`apply` 替换文件前先备份，和资源库的改动共用同一份备份，见下面的“修改前备份与恢复”。
- **模型清单**（`agents` 0 内的补充）：插件可以在 `read` 的快照里列出这个 Agent 能用的模型 `models`（每项 `{id, name?, provider?, efforts?, defaultEffort?, speeds?, defaultSpeed?, contextWindow?, description?}`，最多 512 个），以及 CLI 提供的推理强度 `efforts`、速度档 `speeds`（如普通速度和快速模式，各最多 16 个）和正在用的 `effort`、`speed`。插件不列，就什么都没有：宿主和 Core 不内置任何模型名单。
  - **选择**：`setModel` 可以同时带 `effort`、`speed`（插件也声明了 `setEffort`、`setSpeed` 时），另有 `setEffort`、`setSpeed`，都写进 `targets.model` 那个文件。有清单时，Core 先检查值在清单里（`agentProviders.unknownModel`、`unknownEffort`、`unknownSpeed`），再按插件给的组合规则检查：模型列出的 `efforts`、`speeds` 才能用，换模型时保留下来的强度和速度也要新模型支持（来源层是 `default` 的跟着模型走，不检查；Core 能按下一条换成默认值的先换），否则 `agentProviders.unsupportedCombination`，都不调用插件。
  - **换模型时带上默认值**（`agents` 0 内的补充）：`setModel` 没带 `effort`（或 `speed`），而正在用的那个不在新模型列出的取值里时，Core 在同一次修改里换成新模型的 `defaultEffort`（或 `defaultSpeed`），插件的 `edit` 收到的就像宿主自己带了这个值，回答里多一项 `replaced: {effort?, speed?}`，每项 `{from, to}` 是原来的 ID 和写进去的默认值，宿主据此提示用户，不必自己推算。只在这几种情况都满足时替换：插件声明了 `setEffort`（或 `setSpeed`）；插件列出了新模型，它列了这一类取值并给了在其中的默认值；正在用的值既不来自 `default` 层（它本来就跟着模型走，Core 不写），也不来自 `environment` 层（环境变量会盖过写进文件的值，写了也没用，照旧拒绝）。修改里显式给了的强度或速度以请求为准，不替换；`applyModelSettings` 的 `settings` 里给了的也算显式，即使和正在用的相同。
  - **显示开关**：`agentProviders.showModels {agent, show?, hide?}`（只接受用户发起的请求）切换某些模型在 Lithe 选择器里是否显示。Core 把隐藏的模型按隐藏顺序记在资源库目录的 `models.json`（仅所有者可读写，不含机密），`read` 给每个列出的模型加 `shown`。默认全部显示，插件新加的模型也显示；插件去掉的模型不再列出，但它的隐藏记录保留，再出现时仍隐藏；每个 Agent 最多 1024 条记录，超出时先丢最早的、已不在清单里的。Core 用最近一次读到的清单检查开关，不必每次问插件。
  - **CLI 自己的模型菜单**：插件声明 `setModelMenu` 时，开关变化后 Core 把显示的模型（按插件的顺序）用 `{op: "setModelMenu", models}` 经暂存副本交给插件写进 `targets.modelMenu` 那个文件，重读的 `modelMenu` 必须正好是这些模型，插件写失败就把开关恢复原样；不声明时开关只影响 Lithe 自己的选择器。宿主不能直接发 `setModelMenu`（`agentProviders.invalidChange`）。
  - **整组读出与写回**：`agentProviders.readModelSettings {agent}` 回答 `{settings: {hidden, model?, effort?, speed?}}`，`agentProviders.applyModelSettings {agent, settings}`（只接受用户发起的请求）原样写回：先把要改的模型、强度、速度全部按 `apply` 的规则检查一遍，有一个不行就什么都不改，再依次修改、替换隐藏记录并让 CLI 菜单跟上。回答 `{changed, replaced?}`，`replaced` 同 `apply`。下面的“方案”应用模型时用的就是这一组。
- **供应商预设**（`agents` 0 内的补充）：插件可以在 `read` 的快照里列出 `presets`，即 CLI 能连、插件已经知道的供应商（每项 `{id, name, description?, kind?, baseUrl?, protocol?, model?, keyVariable?, keyOptional?, headerNames?, keysUrl?}`，最多 128 个，ID 不重复）。`kind` 是 `vendor`（模型厂商）、`relay`（转售多家模型的服务）或 `local`（本机上的服务）；没有 `baseUrl` 的预设由用户填自己的地址；`keysUrl` 是创建密钥的网页，只在用户点击时用浏览器打开；`listKeptBy: "lithe"` 时预设不能带 `keyVariable`。违反规则时整份快照按 `agentProviders.invalidSnapshot` 拒绝。插件不列就是空的，宿主和 Core 不内置任何供应商名单或地址。用户选中预设后，宿主照常发 `addProvider`（带用户确认过的字段、填写的密钥和请求头），Core 不记录供应商来自哪个预设。
- **请求头**（`agents` 0 内的补充）：插件报告供应商的请求头时，可以只给 `headerNames`，也可以给 `headers: [{name, valueSet?, variable?}]`（最多 64 个），同一个供应商只能给其中一种；`valueSet` 表示配置里有没有值，值本身从不报告。插件的 `edit` 能保存请求头时声明 `editsHeaders: true`（只能配 `listKeptBy: "cli"`，Lithe 不替自己保存的供应商存请求头的值）。这时 `addProvider`、`updateProvider` 可以带 `headers: [{name, value?}]`，表示改动后的完整列表：带 `value` 的用新值；不带的按名字（不区分 ASCII 大小写）保留原值，原来没有就是 `agentProviders.unknownHeader`；没列的删除；不带 `headers` 就全部保留。最多 64 个，名字不能重复，也不能是 HTTP 客户端自己设置的头（如 `Host`、`Content-Length`），值 1–8192 字节、不含控制字符，否则 `agentProviders.invalidHeaders`；没声明 `editsHeaders` 时带 `headers` 是 `agentProviders.unsupportedOperation`。请求头的值和密钥一样只写不读，只在内存里交给插件的 `edit` 和 `probe`。
- **联网探测**（`agents` 0 内的补充）：插件声明探测函数 `probe` 和它支持的 `probes`（`fetchModels`、`testConnection`）后，用户点击时宿主可以发 `agentProviders.fetchModels` 获取供应商提供的模型列表，或发 `agentProviders.testConnection` 用协议最小的请求测试端点、密钥和模型。请求由插件后端用自己的 HTTP 客户端发出，Core 不联网、不读密钥。Core 只检查请求来自用户（`agentLibrary.userActionRequired`）、插件声明了这项探测（`agentProviders.unsupportedProbe`）、字段和端点合法、供应商存在（`agentProviders.unknownProvider`、`agentProviders.noEndpoint`），再把补全后的供应商、用户填写的密钥和请求头、时间预算 `timeoutMilliseconds`（20 秒）和回答大小上限 `maximumResponseBytes`（模型列表 8 MiB、连接测试 64 KiB）交给插件，最多等 30 秒。插件只访问端点的同一来源、不跟随重定向，使用 CLI 会用的代理和证书。回答只有封闭的结果类别 `category`（`ok`、`unauthorized`、`notFound`、`rateLimited`、`requestRejected`、`serverError`、`redirected`、`invalidResponse`、`responseTooLarge`、`timeout`、`dnsFailed`、`connectFailed`、`tlsFailed`、`noKey`、`unsupported`）、HTTP 状态 `status`、服务端错误码 `code`、耗时 `durationMs` 和模型列表 `models`，没有放文字的字段，服务端的消息不会到宿主，宿主按类别显示自己的文案。连接失败是结果，不是拒绝；调用失败是 `agentProviders.probeFailed`，回答不合规是 `agentProviders.invalidProbeAnswer`。探测不保存任何东西，也没有后台轮询。

命令是 `agentProviders.read {agent?}`、`agentProviders.apply {agent, change}`、`agentProviders.restore {agent, discardLaterChanges?}`、`agentProviders.showModels {agent, show?, hide?}`、`agentProviders.readModelSettings {agent}`、`agentProviders.applyModelSettings {agent, settings}`、`agentProviders.fetchModels {agent, provider, key?, headers?}` 和 `agentProviders.testConnection {agent, provider, key?, headers?}`，字段、拒绝码和完整示例见[契约](../../contract/v1/README.md#models-and-providers)，模型清单的规则见[契约的 Listed models](../../contract/v1/README.md#listed-models)，预设、请求头和探测见契约的 [Provider presets](../../contract/v1/README.md#provider-presets)、[Request headers](../../contract/v1/README.md#request-headers) 和 [Probes](../../contract/v1/README.md#probes)，示例数据见 `fixtures/agents/model-catalog.json` 和 `fixtures/agents/provider-probes.json`。

### 方案

方案（`agents` 0 内的补充）把每个 Agent 的模型和它的资源库开关作为一组存下来，起个名字，之后一步切回去。方案是 Lithe 自己的数据，插件不声明、不读写；Agent 只要声明了 `configuration` 就能进方案，插件不需要任何改动。用户第一次保存之前没有任何方案。

- **存储**：资源库目录里的 `plans.json`（仅所有者可读写，跟资源库目录同生命周期），`revision` 是文件的 SHA-256（没有文件时为 `empty`）。`capture`、`update`、`delete` 只在文件仍是给出的 `revision` 时修改（`agentPlans.revisionChanged`）；读不成方案的文件是 `agentPlans.invalidPlansFile`，Core 不会自行改写；写入后会超过 Core 能读的 8 MiB 时不写（`agentLibrary.fileTooLarge`）。最多 64 个方案（`agentPlans.tooManyPlans`）；一个方案最多 256 个 Agent，每个 Agent 的服务器、Hooks、技能和隐藏模型不超过资源库与模型设置本身的上限，超过时不写（`agentPlans.planTooLarge`）。名字 1–128 个字符，首尾无空格、无控制字符（`agentPlans.invalidName`），且不重复（`agentPlans.nameExists`）；图标是宿主选的 1–64 个这样的字符，Core 不解释（`agentPlans.invalidIcon`）。合乎规则但看起来像密钥的名字或图标另有拒绝码（`agentPlans.secretLikeName`、`agentPlans.secretLikeIcon`）。
- **每个 Agent 存什么**：只存插件让 Lithe 改、且用户自己设过的：插件声明了 `setProfile`、`setProvider`、`setModel`、`setEffort`、`setSpeed` 的，存当前的配置档、供应商（`listKeptBy: "lithe"` 时是正在用的已保存供应商）、模型、强度、速度，但只存来源层是 `user` 或没有来源的值；插件列了模型的，存 Lithe 选择器的全部隐藏记录 `hiddenModels`；插件能改 MCP 服务器、Hooks 的，存每个资源库服务器和 Hook 对这个 Agent 是开（`true`）还是关（`false`）；声明了 `skills`、`instructions` 的，存每个资源库技能的开关和是否跟随资源库指令。资源库里各指令集的开关（`on` 和 `agents`）属于资源库，每个方案存一份。
- **空值的含义**：方案里没有的字段（或空表）表示应用时不动它；`hiddenModels: []` 是一个值，表示选择器一个都不隐藏。来自 `default` 或 `profile` 层的值跟着 CLI 默认或配置档走，不存：没有能“删掉设置”的操作，存了也放不回去。被环境变量覆盖的值不存，并在 `skipped` 里报 `agentProviders.overridden`。
- **不存密钥**：方案不存任何文字（指令集正文、Agent 额外文字、服务器和 Hook 的命令都不存）。每个要存的值先过共享的脱敏规则，会被改掉的（如 `sk-…`）不存，只按种类报 `agentPlans.secretLike`，不回显值；`plans.json` 合乎规则、却含这样的值（在 Lithe 之外改过，或脱敏规则后来变了）时照常读取：Core 在内存里把这些值当作没存，不用于预览、应用和 `current` 比较，方案的其余内容和其他方案照常可用。方案带 `withheld: [{agent?, item, key?, reason}]` 列出搁置了什么，`reason` 是 `agentPlans.secretLike`，`item` 是 `name`、`icon`、`agent`（Agent 键本身像密钥）或预览里除 `instructions` 外的项；像密钥的 `agent`、`key` 不写出。宿主据此提示用户重新保存这个方案。`hiddenModels` 里有一个这样的 ID 时整份搁置（少一个就会让那个模型显示出来），指令集的 `agents` 里有一个这样的 Agent 键时整个开关搁置（少一个可能变成给所有 Agent）；名称被搁置时改用方案的 `id`（在名称间唯一），因为方案必须有名字。`list`、`preview`、`apply`、`current` 不写 `plans.json`；下一次 `capture`、`update`、`delete` 写回时不再写入这些值，`withheld` 记录保留：重新保存到这个方案时只留 `name`、`icon` 两条，`update` 去掉这两条。
- **冲突与删除**：Agent 自己有同名但不同的服务器或技能（`conflict`）时，保存时不存、应用时不覆盖也不删除，报 `agentPlans.ownItem`；保存之后从资源库删掉的项应用时跳过，报 `agentLibrary.unknownItem`；保存之后才加进资源库的项不在方案里，应用时不碰。没安装或没授权的 Agent 跳过（`agentLibrary.unknownAgent`、`agentLibrary.notGranted`）。
- **预览与应用**：`agentPlans.preview {plan}` 按 Agent 分组回答每一项从什么改成什么（`changes`）、哪些会跳过及原因（`skipped`），以及资源库指令集的改动和一个 `token`；`agentPlans.apply {plan, token}`（只接受用户发起的请求）重新读取比较，和预览不一致就什么都不改，以 `agentPlans.stateChanged` 拒绝。一致时按 Agent 依次经已有命令修改：`setProfile`、`setProvider`，模型、强度、速度作为一组（同 `applyModelSettings`，先全部检查再改），隐藏记录，然后 MCP 服务器、Hooks、技能（同 `agentLibrary.apply`，经插件改暂存副本并先备份），最后一次保存资源库的跟随与指令集开关并同步指令文件。一项失败不影响其他项，回答逐个 Agent 给 `applied`、`partial`、`failed`、`unchanged` 或 `skipped`，逐项给 `changed`、`unchanged`、`failed`（带拒绝码）或 `skipped`。
- **当前方案**：`agentPlans.current` 回答哪些方案与现在一致（`inUse`：至少比较了 Agent 的一项、没有要改的、方案里的 Agent 都读到了，没安装或没授权的 Agent 不算），以及读取失败的 Agent（`unread`）。

命令是 `agentPlans.list`、`agentPlans.capture {revision, name, icon?}` 或 `{revision, plan}`、`agentPlans.update {revision, plan, name, icon?}`、`agentPlans.delete {revision, plan}`、`agentPlans.preview {plan}`、`agentPlans.apply {plan, token}` 和 `agentPlans.current`，字段、拒绝码和示例见[契约](../../contract/v1/README.md#plans)，文件样例和取值见 `rust/fixtures/agents/plans-v1.json`。

### 修改前备份与恢复

Core 替换 Agent 的任何一个文件之前，都先把它备份到资源库目录的 `backups/` 下（目录 `0700`、文件 `0600`），不管是哪条命令改的：`agentProviders.apply` 改的声明文件、`agentLibrary.apply` 为 MCP 服务器、Hooks 改的声明文件、`agentPlans.apply` 经同样的修改和环境变量改的声明文件、`agentLibrary.apply` 写入或删除的子代理、命令、规则文件（恢复时放回被删的文件，删掉 `put` 新建的文件）、`agentLibrary.apply` 的写入和并入、`agentLibrary.save` 之后的同步改动的指令文件（包括用户确认 `replace: true` 覆盖被改过的块的那一次）。技能的符号链接不覆盖、不删除 Agent 自己的内容，不备份，恢复时也不动。备份不成功就不改文件，命令按自己的领域拒绝：`agentLibrary.*` 命令是 `agentLibrary.backupFailed`，`agentProviders.*` 命令是 `agentProviders.backupFailed`。资源库技能的 `SKILL.md` 被 `agentLibrary.writeSkill` 替换前也按同样的方式备份（一份基线加最近 20 份），`agentLibrary.reinstallSkill` 换下的目录放在同一处的 `replaced/`；它们没有恢复命令，删除技能时一起删掉。

- **一个文件一份基线**：基线是“自上次恢复以来 Lithe 第一次修改前的原样”（或“原来不存在”），无论资源库还是供应商先改到这个文件，都只存这一次，之后的修改不会替换它；例如 CLI 把 MCP 服务器和模型供应商放在同一个文件里时也是如此。另外保留 Lithe 最后一次写入内容的 SHA-256 和最近 20 份历史。备份是逐字节副本，可能含密钥，只存在本机 Lithe 数据目录，不进日志、不发给插件或宿主。
- **状态**：有备份时，`agentLibrary.read` 的每个 Agent 和 `agentProviders.read`（只列声明了 `providers` 的 Agent）都带同一个 `backup: {savedAtMs, modifiedSince}`：最早基线的保存时间，以及备份过的文件现在是否和 Lithe 最后写入的不一样（文件不见了或读不出也算改过）。
- **恢复**：`agentProviders.restore {agent, discardLaterChanges?}` 只接受用户发起的请求，接受任何声明了 `configuration` 且已授权的 Agent，不要求声明 `providers`。它把备份过的每个文件放回基线，原来不存在的就删掉；没有备份是 `agentProviders.noBackup`，Lithe 最后一次写入后文件又被改过、且没给 `discardLaterChanges: true` 是 `agentProviders.changedSinceApply`（都不写任何文件），写不回去是 `agentProviders.restoreFailed`。
- **恢复后状态与磁盘一致**：放回指令文件之前，Core 先忘掉“最后写入块的内容哈希”，并把该 Agent 的 `enabled` 关掉，回答 `{restored: true, unfollowed}`；`unfollowed` 表示这次恢复是否让 Agent 不再跟随资源库（没放回指令文件、原本就不跟随，或 `library.json` 读不了时为 `false`）。恢复后 `instructions.state` 只按文件实际内容显示；用户重新打开跟随后，块追加在恢复的文字之后，恢复的文件里不是 Lithe 写的块算 `edited`。MCP 服务器和 Hooks 的状态按恢复后的文件读取。资源库的其他内容、Lithe 保存的供应商列表和插件保存的密钥都不变。
- 资源库改动的备份、`agentLibrary.read` 的 `backup` 和不声明 `providers` 的 Agent 的恢复是 `agents` 0 内的补充。详见[契约](../../contract/v1/README.md#backups-and-restore)。

### 契约章节

| 章节 | 内容 |
| --- | --- |
| [Agents](../../contract/v1/README.md#agents) | 总览和清单示例 |
| [Agent declarations](../../contract/v1/README.md#agent-declarations) | 字段、限制、安装审查列出的程序 |
| [Agent permissions and activation](../../contract/v1/README.md#agent-permissions-and-activation) | 五个权限、`onAgent:<id>`、拒绝码 |
| [Host commands](../../contract/v1/README.md#host-commands) | 宿主调用的 `agents.*` 命令和事件队列 |
| [CLI versions and installation](../../contract/v1/README.md#cli-versions-and-installation) | `latestVersion` 函数、`agents.cliVersions`、版本比较、缓存、全部更新、安装区与拒绝码 |
| [Native sessions](../../contract/v1/README.md#native-sessions) | 启动流程、通知、宿主方法、会话事件 |
| [Composer items and prompt references](../../contract/v1/README.md#composer-items-and-prompt-references) | 候选报告、输入触发、冷启动回退、匹配、引用和错误码 |
| [Session records](../../contract/v1/README.md#session-records) | 会话来源、`scan` 与 `read` 函数、汇总和拒绝码 |
| [Usage features](../../contract/v1/README.md#usage-features) | `usage` 声明、`agentUsage.*` 命令、插件的额度和汇率函数、设置与额度历史的存放和拒绝码 |
| [Agent configuration](../../contract/v1/README.md#agent-configuration) | `configuration` 声明、资源库的存储、命令和筛选、`read` 与 `edit` 函数、限制和拒绝码 |
| [MCP servers](../../contract/v1/README.md#mcp-servers) | 服务器的额外字段、值的只写规则、按声明写入、状态和从 Agent 导入 |
| [Library skills](../../contract/v1/README.md#library-skills) | 技能的新建、`SKILL.md` 读写、从文件夹安装、来源检查与重新安装、删除和拒绝码 |
| [Subagents, commands and rules](../../contract/v1/README.md#subagents-commands-and-rules) | 子代理、斜杠命令、规则的文档、按声明写入、写入记录与状态、删除和导入 |
| [Environment variables](../../contract/v1/README.md#environment-variables) | 环境变量的值只写不读、状态和从 Agent 导入 |
| [Found items](../../contract/v1/README.md#found-items) | 只在 Agent 里的条目怎么分组、比较和导入 |
| [Pasted servers](../../contract/v1/README.md#pasted-servers) | `agentLibrary.parseServers` 支持的写法和问题原因 |
| [Instruction files](../../contract/v1/README.md#instruction-files) | 指令文件里 Lithe 的块、状态、保存后同步、并入资源库和已有数据的迁移 |
| [Models and providers](../../contract/v1/README.md#models-and-providers) | `configuration.providers`、`agentProviders.*` 命令、快照与修改、隐私规则和拒绝码 |
| [Plans](../../contract/v1/README.md#plans) | `agentPlans.*` 命令、方案文件、每个 Agent 存什么、预览、应用与拒绝码 |
| [Backups and restore](../../contract/v1/README.md#backups-and-restore) | 资源库和供应商修改前的备份、`backup` 状态、`agentProviders.restore` 与拒绝码 |
| [Privacy and logging](../../contract/v1/README.md#privacy-and-logging) | 日志只记 ID 和元数据，不读凭据文件 |
| [Limits of version 0](../../contract/v1/README.md#limits-of-version-0) | 不运行 ACP 客户端，只在可信本地工作区运行 |
| [Rust Core API：Commands](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/rust/contracts/rust-core-api.md#commands) | `agents.*`、`agentSessions.*`、`agentUsage.*`、`agentLibrary.*`、`agentProviders.*` 与 `agentPlans.*` 命令（Rust Core API 文档） |

### 示例与用例

| 文件 | 内容 |
| --- | --- |
| [`agents/agents.plugin.json`](../../contract/v1/fixtures/agents/agents.plugin.json) | 一个带原生会话、终端形式、更新命令、最新版本函数、安装页、一个会话来源、一份资源库配置声明和全部用量功能的 Agent |
| [`agents/terminal-agent.plugin.json`](../../contract/v1/fixtures/agents/terminal-agent.plugin.json) | 只有终端形式、不需要后端的 Agent |
| [`manifest/invalid-manifests.json`](../../contract/v1/fixtures/manifest/invalid-manifests.json) | 以这两个清单为基础的拒绝用例 |
| [`agents/cli-versions.json`](../../contract/v1/fixtures/agents/cli-versions.json) | `agents.cliVersions` 怎样比较装的版本和最新版本，以及 `latestVersion` 函数的回答哪些收、哪些拒 |
| [`agents/native-session.json`](../../contract/v1/fixtures/agents/native-session.json) | 原生会话通知和每个会话的处理器依次收到的调用、启动或提示失败时报告的 `turnEnded`、`agents` 宿主方法的请求；四个 SDK 的测试都用它 |
| [`agent-composer.schema.json`](../../contract/v1/agent-composer.schema.json) / [`composer-v1.json`](../../../../rust/fixtures/agents/composer-v1.json) | 候选与引用 schema，以及 Core 触发、UTF-8 字节位置、替换和引用核对用例 |
| [`folder-categories-v1.json`](../../../../rust/fixtures/agents/folder-categories-v1.json) | 会话目录分组 `category` 的用例：macOS、Linux 和 Windows 三种路径形式的根目录、临时目录和隐藏文件夹 |

---

## English

A plugin can connect an agent command-line tool that the user installed and signed in to themselves. The plugin declares only which tool the CLI is, the forms it can run in, and where it keeps its session files. Core starts and reaps the CLI process; the plugin backend only translates between the CLI's own protocol and Lithe's session events. The plugin never gets the CLI's credentials, and a launch answer cannot carry environment variables. Only the user's actions start a session, send a prompt, answer a permission request, or change a session setting.

| Item | Value |
| --- | --- |
| Manifest field | `agents[]`: `{id, displayName, icon?, tool, native?, acp?, terminal?, update?, latestVersion?, install?, sessionSources?, configuration?, usage?}`, at most 8 per plugin |
| Capability versions | `agents` 0, and also `backend` 0 when an agent declares `native`, `sessionSources`, `latestVersion`, a `configuration` with `read` or `providers`. `latestVersion`, `install`, `checksLatestVersion` and `install` in `agents.catalog`, and `agents.cliVersions` were added within `agents` 0, or a `usage` with a function. The `usage` declaration, the `account`, `purpose`, `cancelled` and `toolUses` of calls, the `agentUsage.*` commands and the new statistics parameters were also added within `agents` 0. `configuration`, `agents.configuration`, `native.imageTypes`, prompt attachments, `configuration.providers` and the filter and sort parameters of `agentLibrary.read` were added within `agents` 0; a Core that does not know them refuses such a manifest, an `agents.prompt` with `attachments` and an `agentLibrary.read` with filters, and answers no `agentProviders.*` command. See [versions](../capabilities-and-versions.md#capability-versions-requires) |
| API IDs | API-45 |
| Permissions | `agents.run` (required whenever there are agents); `agents.native` (with `native`); `agents.sessions.read` (with `sessionSources`); `agents.configuration` (with `configuration`); `agents.usage.read` (reads usage totals, needs a backend, and may be declared by a plugin without agents). Declaring one too many or one too few is refused |
| Activation events | An agent that declares `native`, `sessionSources`, `latestVersion`, a `configuration` with `read` or `providers`, or a `usage` with `rateLimits` or `exchangeRates` needs `onAgent:<id>`; other agents may not have one |
| Backend launch | A terminal-only agent that declares no `latestVersion` needs no backend |
| Official SDKs | The [Rust](../../sdk/rust/README.md#native-agent-sessions), [Go](../../sdk/go/README.md#native-agent-sessions), [Node.js](../../sdk/node/README.md#native-agent-sessions), and [Java](../../sdk/java/README.md#native-agent-sessions) SDK sources on `main` have the native session interface (`onAgentSessions`, `on_agent_sessions` in Rust) and the `agents` host service (`write`, `report`, `usage`), shipping in each SDK's next release; released SDK versions do not. The `read` and `edit` of `configuration` and of `providers`, and `latestVersion`, are ordinary plugin functions any SDK version registers; see each SDK's Agent configuration functions section. So are the `rateLimits` and `exchangeRates` of `usage` |
| Install review | Each form is an `agent` program, each agent that declares `latestVersion` an `agentLatestVersion` program (the function reaches the network), each session source an `agentSessions` program, and each agent that declares `configuration` an `agentConfiguration` program, so the user sees how the CLI will run and which directories and files will be read or changed before installing |
| Lithe desktop | Integration in progress; does not declare `agents` yet |

### Forms

| Form | Who does what |
| --- | --- |
| `native` | Core calls a backend function for the command line (only `{executable: {kind: "tool", tool}, arguments}`, no environment variables) and starts the CLI itself. The CLI's standard output reaches the backend through `lithe/host/agents/didOutput`; the backend reports session events with `lithe/host/agents/report` and writes the CLI's standard input with `lithe/host/agents/write`. The user switches the `configOptions` the backend reports (model, reasoning level, mode) in the host, and the choice reaches the backend through `lithe/host/agents/didSetConfigOption`. A prompt can carry the files, folders and images the user picked, pasted or dropped: like an ACP client, Core hands paths, not bytes, with no size limit, describes a file of a type the agent declares in `native.imageTypes` as an image and every other attachment as a file link, and hands them to the backend in the `attachments` of `lithe/host/agents/didPrompt`; the backend passes images to the CLI in its own form and names file links in the prompt text as `[@name](file:///…)` |
| `terminal` | The host runs the CLI with the declared arguments in a terminal: the CLI's own interactive interface. The optional `resumeArguments` declare how to continue a recorded session (`${sessionID}` in them becomes the session's ID) |
| `acp` | Version 0 validates it and lists it in the review and the catalog, but runs no Agent Client Protocol client; an agent that offers only ACP should also declare `terminal` |
| `update` | After the user confirms the command line, runs the CLI's self-update command with the declared arguments |

The tool always comes from the plugin's `requiresTools`: the host discovers it and probes its version, so a session always runs the CLI the user installed and the plugin cannot name a path. Sessions run only in trusted local workspaces; remote workspaces are refused as API-40 describes.

### CLI versions, update all, and installation

When an agent confirms that the running CLI is too old for the selected model,
it can report a `warning` notice with code `agents.cliUpdateRequired` before the
failed `turnEnded` event. Report the actual version and model in a `session`
event first. The notice text provides a standalone diagnostic in any host.
Treat a generic model-access refusal as a normal turn failure because account
and workspace permissions can also cause it. The host can run the declared
update after the user confirms and then read the new CLI's model list.

The host's agents page shows the version of each installed CLI, whether a newer one is published, and how to install a CLI that is missing. Each side does what it knows: the host's tool resolution finds the CLI (`toolPath`) and probes its version; the plugin's `latestVersion` function looks up the newest version where the CLI is published; Core decides when the plugin is asked, checks and keeps the answer, compares the versions and lists the update commands. Core runs no command and reaches no network itself.

- **Declaration**: `latestVersion: {function}` is a backend function, so it needs `backend` and `onAgent:<id>`. `install: {url}` is the page that explains the installation (`https`, with a host, without user, password or fragment, at most 2048 bytes); the commands that install the CLI are the plugin's existing [`commandInstallers`](../../contract/v1/README.md#command-installers), not a new command line.
- **Catalog**: each `agents.catalog` entry carries `checksLatestVersion`, and `install: {installers, url?}` when the agent declares `install` or a command installer of its plugin provides its tool; `installers` are those installers' IDs. The host expands the one the user picks with `plugins.commandInstallers.plan`, as the [installation steps](../../contract/v1/README.md#installation-steps) describe, runs it after the user saw and confirmed it, and resolves the tool again; `url` opens in the browser.
- **Query**: `agents.cliVersions {agents: [{agent, installedVersion?, toolPath?}], check?}`; `installedVersion` and `toolPath` come from the host's tool resolution and are left out for a CLI it did not find. `check` defaults to `cached`, which reads what Core keeps and asks no plugin; `ifStale` asks only for agents whose answer is missing or six hours old, not within 15 minutes of a failed check, and the host sends it when the user opens its agents page and may let the user turn it off; `now` asks for every agent and is accepted only from a request the user started. Core never checks in the background or on a timer.
- **Answer**: each agent carries `latest {version, checkedAtMs, stale, publishedAtMs?, releaseNotesUrl?}`, `comparison` (`older`, `same`, `newer`, `different`), `updateAvailable`, the declared `update`, and `checkFailed {code, atMs}` after a failure. `updates` lists every agent that is older than the newest version, declares `update` and whose plugin holds `agents.run`, with its update command: this is "update all". The host shows the whole list and, once the user confirms, runs each in its terminal one after another; Core runs none.
- **Comparison**: both versions are read as semantic versions (an optional `v`, 1–4 numbers with missing ones as 0, an optional `-` pre-release and `+` build, the build ignored) and compared by Semantic Versioning 2.0.0, section 11. When either does not read, only textual equality is decided: `same` or `different`, and `different` is never an update.
- **Cache**: answers live in memory and end with the Core process; one per agent, valid only for the plugin version, the function and the `toolPath` they were asked for, so another plugin build or installation is asked again; `agents.configure` drops the answers of agents that are gone or no longer declare `latestVersion`. Nothing is written to disk. One check of an agent runs at a time, and a later request waits for it (at most 35 seconds) and uses its answer.
- **Function**: Core passes `{agentID, installedVersion?, toolPath?, timeoutMilliseconds: 20000, maximumResponseBytes: 1048576}` and waits 30 seconds. The plugin asks within the budget, with the proxy and certificates the CLI itself would use; `toolPath` tells it how the CLI was installed and where it updates from. It answers `{format: "litheAgentLatestVersion", version: 0, latest, publishedAtMs?, releaseNotesUrl?}`; one more field breaks the answer.
- **Codes**: a refused request is `agents.invalidPayload`, `agents.userActionRequired`, `agents.invalidVersionQuery` or `agents.unknownAgent`. A failed check of one agent is not a refusal: its `checkFailed.code` is `agents.runNotGranted`, `agents.backendUnavailable`, `agents.latestVersionFailed` or `agents.invalidLatestVersion`, and the last good answer stays.
- **Logs**: `agent.versions.check_finished`, `agent.versions.check_failed`, `agent.versions.read_finished` (debug) and `agent.versions.read_failed` carry plugin and agent IDs, the check, the comparison, counts, durations and codes; never a version, a path or a URL.

The full rules are in the contract's [CLI versions and installation](../../contract/v1/README.md#cli-versions-and-installation), and the comparison and answer cases in `fixtures/agents/cli-versions.json`.

### Running input, queue and questions

Core distinguishes default `send` (a new turn only when idle with no queued input),
`queue` (a later turn), and `steer` (the current turn, guarded by `expectedTurn`).
The plugin reports only real CLI support through `interactionCapabilities`,
whose absent flags default to false. It reports `inputResolved` only after
the CLI accepts or rejects steering; refusal returns the retained content
to the host draft.

Core's in-memory FIFO holds eight inputs and 4 MiB of text, attachment
metadata and serialized nonempty references. Completed turns advance it; failure and stop pause and retain it.
The user removes, moves (`move`) or promotes an entry to steer the active turn (`steer` with `expectedTurn`; a refusal leaves it queued), or resumes the queue, with `agents.updateQueue`. Cancel marks
stopping until a real `turnEnded`; a racing completion cannot resume the
queue. Hosts render Core's `interactionState` action flags.

Plugins supporting questions report `questionRequested` with opaque IDs:
eight pending batches, eight questions per batch, sixteen options per question.
Core validates choices, allowed text and cancellation before
`didAnswerQuestion`. SDKs report `questionAnswered` after handler delivery;
failure retains the question and draft for retry. Handlers must not duplicate
that report. Secret input must never become an ordinary text question.

This extends API-45 / `agents` 0 / `litheFunctions` 0 without new versions.
Capability 0 alone does not establish that a host supports these
interactions. See the [contract](../../contract/v1/README.md#native-sessions),
the [four-SDK notification fixture](../../contract/v1/fixtures/agents/native-session.json),
and the [shared Core/desktop fixture](../../../../rust/fixtures/agents/turn-interaction-v1.json).

### Composer triggers, candidates and references

Only after `didStart.composerItems: true` may a plugin send an unturned `composerItems` event through `agents/report`. Each event replaces the entire list, with at most 512 items; an empty list clears it. Item `kind` is `command`, `skill` or `mcp`, IDs are unique per kind, and `source` is an opaque display label of at most 64 bytes, not an enum. A missing capability flag means unsupported; `agents` 0 alone does not establish support.

The desktop calls Core's `agents.composerAnalyze {text, cursor}` to detect `/`, `$` or `¥`, and `@` at a token's start, only at the start of text or after whitespace, returning `command`, `resource` or `file`. Cursor, replacement ranges and match spans use UTF-8 byte offsets. `agents.composerSuggest {text, cursor, session?, agent?, limit?}` matches and ranks in Core, returning at most 50 items (also the default). A CLI-reported list is authoritative, including an empty list. Before a session or its first report, Core can use the selected agent's enabled commands, skills and MCP servers from the library. Commands insert `/<name> `; skills and MCP always insert `$<name> `, even after `¥`. The host supplies file candidates; Core still detects their trigger.

`agents.prompt` may carry at most 64 `{kind, id, name}` references. Core validates them, keeps only complete whitespace-delimited tokens present in the final text, deduplicates `(kind, id)` in selection order, and forwards nonempty `didPrompt.references`. Queueing, steering and draft recovery retain them. A host can also call the pure `agents.composerReconcile {text, references}` rule. All four SDKs expose candidate reports and reference callbacks whose defaults call existing prompt handlers. Invalid reports reuse `plugin.host.invalidParams` / `plugin.host.limitExceeded` and apply nothing in the batch. See the [contract](../../contract/v1/README.md#composer-items-and-prompt-references) for Core error codes, byte limits, fallback and privacy. Existing unified failure logs keep operation and stable error codes, never draft text or item/reference IDs or names; successful keystroke calls are not logged. This addition keeps API-45, `agents` 0, `pluginAPIVersion: 0` and `schemaVersion: 0`.

### Session records and usage

Each session source may declare `parserVersion`. Increment it for changes to the fields or meaning of scan results. Keep it for performance-only changes. Core re-reads that source's files on the next sync. Release a supporting host before publishing a plugin with this manifest field.

- Core reads the directories `sessionSources` declares only after the user consents for that agent. It reads only regular files that match `include` and does not follow symbolic links. The backend's `scan` function turns new lines into records, and its `read` function turns recorded ranges into titles or messages.
- Core caches the records and answers lists, full-text search, and statistics. The cache stores no message text and can be deleted and rebuilt.
- `lithe/host/agents/usage` sums the usage of the agents whose records the user enabled, by hour, day, agent, or model, with the latest quota windows. It carries only numbers and model names, never conversation text, titles, session IDs, or working directories, so it suits cross-agent statistics and quota panels.
- `agentSessions.calls` pages through every call `scan` reported, most recent first, with its agent and the call itself (model, tokens and so on), plus the cost, cache hit rate and speed Core derives, for the request list and details of a usage page. It carries no message text.
- Request previews and locating: when Core passes `promptRanges: true`, the plugin's `scan` may give each call `promptRange`, the bytes of the same file that hold the user's prompt that started its turn (only what the user typed, never tool results or context the agent added; the calls of a turn may share one range, which ends at or before the call's `range.end`). Core keeps the range, never the text. With `previews: true`, `agentSessions.calls` reads that prompt through `read` under the same bounds as search snippets and gives the row `promptPreview` (on one line, at most 120 characters, `…` where cut); a prompt it cannot read gives none and nothing fails. Each row also carries its file's `readBytes` and `generation`, so the host pages to the call with `agentSessions.page`, before `call.range.end` or after `call.promptRange.start`. See the [record scan fixture](../../contract/v1/fixtures/agents/record-scan.json). Each row also gives `generation` and `size`, which with `call.range` are what `agentSessions.page` takes to open the call's messages, and `context {tokens, window?, share?}`, how full the call's context was: `tokens` is the prompt (input, cache reads and cache writes), and `window` the model's `contextWindow` from the plugin's model list Core last read in this run; without one only `tokens` is given. In call order, the rows draw a session's context curve.
- A plugin may report on a call its `account` (the login or organization that made it), `purpose` (what it was for, such as the main conversation, a subagent or a title), `cancelled` (stopped before it finished, which is not a failure) and `toolUses` (the tool calls the response asked for). `account` and `purpose` are the plugin's own names; Core groups and filters by them as they are and never interprets them. `agentSessions.stats` and `agentSessions.calls` filter by `accounts`, `purposes` and `cancelled`, and by whole working directories with `cwds` (`/work/atlas` keeps neither `/work/atlas-2` nor a subdirectory; the empty string stands for sessions that record none), and statistics group or split by `account` and `purpose`; summaries add `cancelledCalls` and `toolUses`, and cancelled calls stay out of speeds and first-token times. Grouped by `cwd`, each directory carries the same `category` as the session list, so a host groups projects by one rule. An `overview` read with `overview.speeds: true` also answers `speeds`, the models ranked by the same rule as without `overview`, in the same read.
- `agentSessions.stats` with `sessions: {top?}` gives figures per session: the session count, the mean, p50, p90, p99 and maximum of each session's calls, tokens, cost and duration (nearest rank, so each quantile is a real session's value), and at most 50 of the costliest sessions; with `messages: true` and hour or day grouping it gives the messages per bucket (the searchable spans the plugin reported, a copied file or a subagent's file counted once). Grouped by day over a year, that draws a 53-week heatmap.
- To continue a session in the terminal, a plugin declares `terminal.resumeArguments` (for example `["--resume", "${sessionID}"]`), and listed sessions carry `resumable`. The host calls `agentSessions.resume` for the arguments, the working directory and a command line to copy, quoted for a POSIX shell or PowerShell, then runs them through its existing terminal form; it needs `agents.run`. Core accepts only session IDs of letters, digits, `.`, `_`, `:` and `-` that do not start with `-`, so an ID from a session file never becomes a CLI option or shell syntax.
- Archive: `agentSessions.archive {agent, sessionID, archived}` sets or clears a session's archive mark. The mark is Lithe's own, kept in `archived-sessions.json` in the `dataDirectory` (owner-only), and never changes the agent's session files; only a request the user started is accepted. `agentSessions.list` takes `archived`: `include` (the default), `hide` or `only`, which filters the page and its counts alike, and an archived session carries `archived: true`. `agentSessions.forget` also clears the agent's archive marks.
- `agentSessions.search` applies the same `archived` filter as `list` before limiting hits. Archive saves exceeding 16 MiB preserve the previous file.
- User-only `agentSessions.files {agent, sessionID}` returns `trashable` and up to 256 files with `path`, `otherSessions`, `size` (bytes), `modifiedMs` (Unix milliseconds) and `generation`. Counts exclude direct children. Any sharing, links, truncation or changed content or sources block approval. Hosts require `trashable: true` before and after confirmation and compare the file list and native identities. Core never moves files.
- `agentSessions.export` exports a session as Markdown: the user's messages, the replies, one line per tool call and their times, without thoughts or tool output. `maxBytes` bounds it and `keep` keeps the start or the end. The host passes every word it shows, such as headings, header names and the omission line, in the required `labels`, in the interface language; Core has no default text. To continue with another agent, a host exports (keeping the end), starts the other agent with `agents.start` and sends the text in its first `agents.prompt`.
- Subagents: when the request has `threads: true`, the plugin's `scan` reports `threads` (each subagent's thread ID, parent thread, kind, start and the range of its task), and calls name their thread in `threadID`. `agentSessions.subagents` joins the two and gives each subagent's calls and usage; a plugin that reports neither gives an empty list. Core knows no agent's subagent format.
- With `counts`, each directory group of the list carries `category`: the root of a disk or share (`root`), a temporary directory (`temporary`, by the rules of macOS, Linux and Windows alike) or a hidden folder starting with `.` below a home (`hidden`), so the host can fold them under "other folders".
- With `snippets: true`, each hit of `agentSessions.search` carries `snippet` (36 characters before the first match to 120 after it, with `…` where cut) and `snippetMatches` (UTF-8 byte ranges of the matched words in the snippet, every word, ignoring case, overlaps merged), matched by the search index's own rules; a hit beyond the read bound has no snippet and nothing fails.
- All of these only read the agent's session files: Core never deletes, moves or rewrites them.

### Usage features: rate-limit refresh, custom prices, currency and rate-limit alerts

An agent's `usage` declares the usage features its plugin implements: `rateLimits` (a backend function that reads the current rate limits when the user asks), `exchangeRates` (a backend function that gives exchange rates from US dollars), `customPrices` (the user may set prices for the agent's models) and `rateLimitAlerts` (the user may set alerts on its rate-limit windows). A feature left out is refused by the `agentUsage.*` commands with `agentUsage.notDeclared`, which the host shows as "this plugin does not support this feature"; the catalog's `usage` says only whether each is supported, without function IDs.

- Core defines the shapes, checks the plugin's answers and keeps the user's settings; the plugin implements the feature. Core makes no network request for any of them: how a plugin learns rate limits and exchange rates is its own business.
- `agentUsage.refreshRateLimits` calls the plugin's `rateLimits` function, whose answer is shaped like the `rateLimits` session event, and Core keeps it as the agent's latest snapshot.
- `agentUsage.setPrice` keeps the price the user set for a model, in US dollars per million tokens; the agent's calls use it before the price table, and without a table too.
- `agentUsage.refreshExchangeRates` asks the plugin for the rates of some currencies per US dollar, and `agentUsage.setCurrency` chooses the currency shown. Costs are always given in US dollars; with a currency chosen, statistics also give `currency {code, perUSD, atMs}`, and the host converts what it shows.
- `agentUsage.setAlert` sets up to four percentage thresholds on a rate-limit window. Windows of the rate-limit snapshots carry `alert {thresholds, reached?}`; when a new snapshot reaches a higher threshold Core logs `agent.usage.alert_hit`, and the host decides how to tell the user.
- Rate-limit history: every snapshot Core keeps adds a point per window, at least five minutes apart within a cycle, a new cycle always starting one, kept for 35 days and at most 4000 points per window. `agentUsage.rateLimitHistory` reads them by window and range.
- The settings and history are user data: `usage-settings.json` and `rate-limit-history.json`, owner-only, in the `dataDirectory` the host gives `agentSessions.configure` (the platform's application data, not the cache directory). A settings file that cannot be read is kept as `usage-settings.unreadable.json`. `agentSessions.forget` removes the agent's rate-limit history and keeps its prices and alerts.
- Changing a setting and asking a plugin for data run only for a request the user started (`agentUsage.userActionRequired`). Commands, fields and refusal codes are in the contract's [Usage features](../../contract/v1/README.md#usage-features).

### The library: instructions, skills, MCP servers and hooks

The host's agent library keeps one copy of instructions, skills, MCP servers, hooks, subagents, slash commands, rules and environment variables; once the user turns them on per agent, Core writes them into each CLI's own configuration. The plugin only declares `configuration`:

- `instructions` and `skills`: the user instruction file and the user skills directory the CLI reads. Core reads and writes them itself: in the instruction file it writes only its own block (see "Instruction files" below), and every line outside it is the user's and kept byte for byte; it puts skills into the skills directory as symbolic links. Skills outside the library are shown and never changed.
- `files` with `read` and `edit`: the CLI configuration files that hold MCP servers, hooks and environment variables. Only the backend knows their format. `read` reports the servers, hooks and variables a file holds, and `edit` changes only the staged copy Core gives it and keeps everything else in the file. Core checks the copy and replaces the file atomically, refusing when the file changed meanwhile. When `edit` reports no change (or leaves the copy as the file was), nothing is written, but Core reads a fresh copy of the file and the change must already be there (`agentLibrary.editNotApplied` otherwise), so a plugin that ignores a change cannot pass it off as already made.
- `mcpServers`: what the CLI's MCP servers can hold. `transports` lists the transports the CLI connects with (`stdio`, `http`, `sse`; absent is all), and `fields` the further fields it keeps: `environment` (environment variables), `headers`, `enabled` (the switch), `disabledTools`, `startupTimeout` and `callTimeout`; absent is none. Core writes into the agent only the fields it declares; see "MCP servers" below.
- `hooks` (added within `agents` 0): what the CLI calls the portable hook events and matchers. `events` maps each portable event the CLI runs to `{event, matchers?}`: `event` is the CLI's own event name, and `matchers` maps the matchers that narrow the event to the CLI's own matcher for each. An event or matcher left out is one the CLI does not run or cannot narrow to. No two portable events take the same CLI event name, and no two matchers of an event the same CLI matcher, so each reads back as exactly one. Needs `read`. See "Hooks" below.
- `subagents`, `commands` and `rules` (added within `agents` 0): the directories of the CLI's user subagents, slash commands and rules, one file each. `{roots, extension, fields?}`: `extension` is what a file's name ends with after a `.`, without that `.` (lowercase letters and digits, in parts joined by single dots, such as `md`, `toml` or `agent.md`), and `fields` the category's fields the CLI keeps (subagents `model`, `effort`, `tools`, `skills`, `mcpServers`; commands `argumentHint`, `model`; rules `paths`); absent is none. Needs `read`. See "Subagents, slash commands and rules" below.
- What the CLI installed itself, such as the MCP servers, hooks, skills, subagents and commands a CLI plugin brings, has `origin: "agent"`; the host shows it and never changes it.
- The host shows each agent by the `displayName` and `icon` its plugin declares and never special-cases agents by name.

Every change comes only from a user action. Core reads and writes only the declared paths. An agent whose plugin is not granted `agents.configuration` is listed with `mayConfigure: false`, and Core reads and changes nothing of it. Core backs up an instruction or configuration file before replacing it; see "Backups before a change, and restore" below. The commands are the `agentLibrary.*` commands of the Rust Core API.

`agentLibrary.read` takes optional `query` (text in a name, note, description and so on, ignoring case), `agent` with `presence` (`present` or `missing`, given together) and `sort` (`name` or `agentCount`). Without them the answer is exactly as before; with them the library still comes whole, since `save` replaces all of it, and `matches` lists the kept MCP server names, hook `id`s, skill names, subagent, command and rule names, and variable names in order. `read` also answers the library directory `directory`, why each item is in its state for each agent (`stateDetails`), and the groups of what agents hold outside the library (`found`; see "Items only in agents" below).

### MCP servers

Beyond its name, transport, command, arguments and URL, a library server may have environment variables `environment` or headers `headers` (`{name, value?}`), a note `note`, a switch `enabled`, `pausedAgents` (the agents it was taken out of when switched off, to put it back into when switched on), the tools agents leave out `disabledTools`, startup and per-call timeouts in seconds, and an icon `icon` (`{type, data}`: PNG, JPEG, GIF or WebP, at most 32 KiB decoded from Base64; Core fetches no icon). The note, the icon and `pausedAgents` stay in the library.

- **Values are write-only**: the values of variables and headers are kept in `library.json`, owner-only. `read` gives only `{name, valueSet}`; in a `save`, a variable without `value` keeps the value the library has for the same variable of the server of the same name, and a renamed server gives its old name as `renamedFrom`. A `put` hands the values to the plugin's `edit`, and the plugin's `read` reports them too, so Core can tell whether the agent holds the library's server and can import it with its values. No answer but that of `parseServers`, no refusal and no log carries a value.
- **Written as declared**: a server whose transport the agent does not take is not written (`agentLibrary.transportUnsupported`); one with variables or headers goes only to an agent that keeps them (`agentLibrary.fieldUnsupported`), and only when each has a value (`agentLibrary.valueMissing`); a switched-off server goes as `enabled: false` only to an agent that keeps the switch and to no other (`agentLibrary.serverOff`), which the host takes it out of with `remove` and notes in `pausedAgents`; tools left out and timeouts go only to an agent that keeps them, are left out otherwise, and are listed in `unsupportedFields` of `stateDetails`.
- **States**: `on` when the agent's server of that name is what a `put` writes (comparing only the fields the agent keeps); `conflict` when it differs; `unsupported` when the agent has none and cannot take it (`reason` says why); otherwise `off`.
- **Importing from an agent**: `apply` with `{category: "mcpServers", op: "import", name, revision}` takes the agent's server with its values into the library without changing the agent's files; a server of that name already in the library is `agentLibrary.serverExists`, a full library `agentLibrary.libraryFull`.
- **Pasted text**: `agentLibrary.parseServers {text}` reads the JSON the user pasted (comments and trailing commas allowed, or just one `"name": {…}` member) into servers in the shape `save` takes, and saves nothing. It reads the server maps under `mcpServers`, `servers`, `context_servers` and `mcp`, one server object, an array of servers, and an object of servers by name; a syntax error gives its line and column (in characters), and a problem with an entry its JSON pointer and reason.
- **Checking a server**: `agentLibrary.checkServer {server, environment?, stderr?}` checks one library server the way an agent connects to it: MCP `initialize`, `notifications/initialized`, then the pages of `tools/list`, and nothing else. It uses the library's values and timeouts (30 seconds when unset, at most 120); a variable without a value is `agentLibrary.valueMissing`, and one check runs per server and four at most together (`agentLibrary.checkBusy`). A `stdio` server starts only on this machine, in the user's home, with the environment Core inherited, the host's `environment` (such as the login shell's `PATH`) and the server's own variables on top of each other; the check always ends its whole process tree, also when it failed or timed out. An `http` or `sse` server is checked only at a loopback address (`localhost`, `127.0.0.0/8`, `::1`); another address answers `unsupported` with `reason: "remoteAddress"`, and `https` at a loopback address `reason: "secureConnection"`, without a request. The answer gives the category `result` (`ok`, `startFailed`, `exited`, `unreachable`, `timedOut`, `handshakeFailed`, `protocolError`, `unsupported`), the `step` it stopped at, an exit code, HTTP status or JSON-RPC error code, `serverInfo`, and the tools (`tools`, at most 500, each the library's `disabledTools` holds marked `disabled: true`); the host edits `disabledTools` from them and saves with `agentLibrary.save`. Standard error may hold secrets, so only `stderr: true` returns a summary: every value the check passed replaced, cut to the last 8 lines and 2 KiB, and never logged.
- **Server processes**: `agentLibrary.serverProcesses {agentTools?}` lists, through each system's own interfaces (no `ps`, `kill` or other program runs), the processes of this machine whose command line starts a library `stdio` server: compared word by word, it ends with the server's arguments and names the server's program by its file name before them (on Windows ignoring case and a `PATHEXT` extension), and only the topmost process of a tree is listed; running checks and Core's own process are not, but the processes Core's own process started are, since a host that runs Core in its own process starts the agents' CLIs. Each gives `processID`, `startKey`, its start time, the server names, the number of its descendants, its parent and, when it can be told, the agent that started it (a running session, or a process running a tool path the host sent in `agentTools`). `agentLibrary.endServerProcess {processID, startKey}` ends the process and everything it started once the user confirmed (macOS and Linux: `SIGTERM`, then `SIGKILL` after two seconds; Windows: terminated), waiting at most five seconds; a process no longer running is `agentLibrary.processGone`, one that is not a listed server process `agentLibrary.notServerProcess`. All three take only user requests, and their logs carry the server's index in the library, result categories and counts.

### Hooks

A library hook is `{id, name?, description?, event, matcher?, command, timeoutSeconds?}`. Its `name` and `description` (at most 1024 characters) stay in the library: no plugin is given them and no agent gets them. `event` is one of two kinds:

- **A portable event**: a moment every CLI has under a name of its own. Core knows only the five below and the matchers that narrow each; a plugin declares its CLI's names for them in `configuration.hooks` (`hookSupport` in the agent's entry of `read`). Core writes a hook under the CLI's event and matcher and reads the agent's hooks back the same way.

  | Event | When | Matchers |
  | --- | --- | --- |
  | `turn-end` | The agent has finished a turn | none |
  | `after-tool` | A tool call has finished | `shell` (the tool that runs commands), `edit` (the tools that change files) |
  | `before-tool` | A tool call is about to run | `shell`, `edit` |
  | `prompt-submit` | The user has sent a prompt, before the agent reads it | none |
  | `session-start` | A session starts | `startup` (a new session), `resume` (a resumed one), `clear` (after the conversation was cleared), `compact` (after its context was compacted), `fork` (a forked one) |

- **A CLI's own event**: such as `PreToolUse`, with the CLI's own matcher, written as it is into any agent whose `read` lists the event in `hookEvents`, or lists none.

A portable event holds a `-` and a CLI's event name only letters, digits and `_`, so the two never mix up. A portable hook without a matcher runs for every tool or every start. `read` also answers `portableHookEvents`, the portable events with their matchers for the host to offer; an agent's hook that is a declared portable event and matcher carries `portable: {event, matcher?}` in the agent's entry, and `found` groups it under them, so the same hook in two CLIs that name its event differently is one group.

When a hook cannot go into an agent, its `put` is refused and `reason` in `stateDetails` gives the first of these that applies; a hook already `on` has none:

| Reason | When |
| --- | --- |
| `agentLibrary.noTarget` | The plugin's `read` names no file for hooks |
| `agentLibrary.hooksNotDeclared` | The hook names a portable event and the plugin declares no `configuration.hooks` |
| `agentLibrary.unsupportedEvent` | The plugin does not declare the portable event, or the event the hook goes under is not in the `hookEvents` its `read` lists (an empty list allows every event) |
| `agentLibrary.unsupportedMatcher` | The hook narrows its event by a matcher the plugin does not declare for it; written without one it would run where the user said it must not, so it is not written |

`apply` with `{category: "hooks", op: "remove", id}` removes the hook a `put` of the library hook writes into the agent; with `{category: "hooks", op: "remove", hook}` it removes the hook as the agent's entry lists it; a change names one of the two, else it is `agentLibrary.invalidChange`. The plugin's `read` and `edit` only ever use the CLI's own event names and matchers. See [Hooks](../../contract/v1/README.md#hooks) in the contract.

### Subagents, slash commands and rules

A subagent, a slash command and a rule are each one library document, `{name, description?, body, fields?}`, that goes into an agent as one file in the CLI's own format, in the directory the plugin declares. Core reads no CLI's format: it lists the directory itself, the plugin's `read` says what each file holds, and its `edit` writes one document into a staged copy of one file.

| Category | `description` | `fields` |
| --- | --- | --- |
| `subagents` | required: a CLI picks a subagent by it | `model`, `effort` (text); `tools`, `skills`, `mcpServers` (lists) |
| `commands` | optional | `argumentHint`, `model` (text) |
| `rules` | none | `paths` (list) |

- `name` is 1–64 bytes of lowercase ASCII letters, digits, `-` and `_`, starting and ending with a letter or digit, not a Windows device name such as `con`, and unique in its category; when the agent holds no document of the name, it names the file `<name>.<extension>`. `description` is at most 8192 characters and `body` (the subagent's prompt, the command's text, the rule) at most 128 KiB, neither blank nor holding NUL. A field's text and each list entry are 1–512 characters without surrounding whitespace or control characters, and a list holds 1–64 distinct entries; Core checks only that and hands the values to the plugin as they are, for the CLI to give them meaning.
- **Written as declared**: an agent whose plugin declares no directory for the category, or whose directory does not resolve, takes none (`agentLibrary.noTarget`). `tools` and `paths` narrow what a document does (the tools a subagent may use, the files a rule applies to), so a document with one goes only into an agent that keeps it; without it the document would do more than the user said (`agentLibrary.fieldUnsupported`). Any other field the agent does not keep is left out and listed in `unsupportedFields`. The document replaces the agent's own document of the name in the file that holds it; without one it goes into `<name>.<extension>`, where nothing may be yet (`agentLibrary.fileTaken`: something is there that the plugin does not read as a document of the name).
- **States from what Core recorded**: each time Core writes a document it records in `state.json`, per agent, the file, the SHA-256 of the bytes written and that of the document `edit` received. A file changed since, by hand or by the CLI, or a library document changed since, no longer matches, even with the same text again. `on`: Core wrote the library's document as it is now and the file still holds those bytes; `conflict`: the agent holds a document of the name that is not that, with the reason when a `put` cannot replace it; `unsupported`: the agent holds none and a `put` is refused (`agentLibrary.noTarget`, `agentLibrary.fieldUnsupported` or `agentLibrary.fileTaken`); `off`: the agent holds none and a `put` would write it. An agent whose directory could not be listed has no state in the category.
- **Writing and removing**: `put` copies the file, or nothing, into `staging/`, lets `edit` change the copy, and has `read` read the copy with `content: true`, which must give the same document back: name, description and body (each compared without surrounding whitespace) and every field the agent keeps (a list in any order), else `agentLibrary.editNotApplied`. Core then backs up, replaces the file atomically as for a server, and records it. A file that already holds the document answers `changed: false` and is recorded once `read` gives the document back. `remove` removes the user's own files that hold a document of the name, each backed up first, a link and not what it leads to; a file changed since Core listed it is `agentLibrary.fileChanged`, an agent whose own files hold none `agentLibrary.notInAgent`; what the CLI installed is never removed.
- **Importing from an agent**: `apply` with `{category, op: "import", name, revision}` reads the whole document from the agent's own file with `content: true`, adds it to the library and records that file as the library's document, so it is `on` while neither changes; the agent's files stay as they are. A document of the category and name already in the library is `agentLibrary.itemExists`, a full category (256) `agentLibrary.libraryFull`, and a document the library cannot take (such as a name it does not allow, or a subagent without a description) `agentLibrary.invalidLibrary`.
- Core lists a directory itself: each entry whose UTF-8 name ends in `.<extension>` after at least one character, does not start with `.`, has no control character, is at most 255 bytes, and is a regular file or a link to one; at most 256, the first by name. A directory that does not exist lists none. Core reads at most 1 MiB of a document file, to compare it with its record or back it up; a larger file is never `on`, and removing it is `agentLibrary.fileTooLarge`.

See [Subagents, commands and rules](../../contract/v1/README.md#subagents-commands-and-rules) in the contract.

### Environment variables

The library's `environment` keeps the variables the user gives the processes each CLI starts, such as a settings file's block of variables. The plugin's `read` names the declared file that holds them in `targets.environment` and reports them, and its `edit` puts or removes one in a staged copy of that file, as for an MCP server.

- A library variable is `{name, value?, note?}`: `name` is 1–128 ASCII letters, digits and `_`, not starting with a digit; `value` at most 32 KiB without NUL; `note` the user's own (at most 1024 characters), never written into an agent. At most 256.
- **Values are write-only**: they are kept in `library.json`, owner-only. `read` gives a library variable as `{name, valueSet, note?}` and an agent's as `{name, valueSet, origin, provider?, inLibrary}`, never a value; in a `save`, a variable without `value` keeps the value of the library's variable of its name, and a renamed one gives its old name as `renamedFrom`. A `put` hands the value to the plugin's `edit`, and the plugin's `read` reports values, so Core can tell whether an agent holds the library's variable and can import one. No answer, refusal or log carries a value, and no log a variable's name.
- **States**: `on` when the agent holds the variable with the library's value; `conflict` when it holds the name with another value or one its plugin does not report, with `agentLibrary.valueMissing` when the library has no value to put there; `unsupported` when it holds none and cannot take it (no file for variables, `agentLibrary.noTarget`, or no value in the library, `agentLibrary.valueMissing`); otherwise `off`.
- **Importing from an agent**: `{category: "environment", op: "import", name, revision}` takes, with its value, the first copy whose value the plugin reported and that is the user's own, else the first with a reported value, else the first of the user's own, else the first; one without a reported value comes in without one, which the user gives before a `put`. A variable of the name already in the library is `agentLibrary.itemExists`.

See [Environment variables](../../contract/v1/README.md#environment-variables) in the contract.

### Library skills

Each library skill is a directory `skills/<name>/`, not a link, whose regular file `SKILL.md`, one Core can open, gives its `name` and `description` in YAML front matter. Core reads the two as YAML does: a plain value ends at a comment (a `#` that opens the value or follows a space or tab); a `#` between single or double quotes is text, and a comment may follow the closing quote; every line of a `|` or `>` block is text. A skill name is 1–64 bytes of ASCII letters, digits, `.`, `_` and `-`, not starting with `.`. `read` lists at most 512 skills, the first 512 by name, the same every time, and an agent's skills directory the same way.

A skill made or copied in also does not end with `.` and is no Windows device name such as `con`. Names are compared ignoring case: a skill `read` lists of the name is `agentLibrary.skillExists`; anything else of the name in `skills/` is `agentLibrary.skillNameTaken`, be it a file, a link, a directory without a `SKILL.md` Core can open, or a skill beyond the 512 listed, none of which `read` lists, so the user removes or renames it in the library directory (`directory` in `read`); a library that lists 512 is `agentLibrary.libraryFull`. A skill is made in `staging/` and moved into `skills/` whole, never over anything there. Of these commands (added within `agents` 0), those that change the library accept only a request the user started, and none uses the network:

- **Create**: `agentLibrary.createSkill {name, description, body?}` writes front matter with `name` and `description`, then `body`, or the heading `# <name>` without one. The description's line breaks and runs of whitespace become single spaces, and it has 1–1024 characters without other control characters (`agentLibrary.invalidSkillDescription`); the file is at most 64 KiB. It answers `{name, revision}`.
- **Read and write `SKILL.md`**: `agentLibrary.readSkill {name}` answers the file whole as `text` with its `revision` (its SHA-256), and the skill's other regular files as `files` (`{path, size}`, at most 1024, with `truncated: true` beyond); those are listed by name and size and never read or written. `agentLibrary.writeSkill {name, revision, text}` replaces the file whole while it is still at `revision` (else `agentLibrary.revisionChanged`): the text opens with front matter between two `---` lines (`agentLibrary.invalidSkillFile`), its `name` is the skill's or the one the file gives now (`agentLibrary.skillNameMismatch`), and its `description` is valid (`agentLibrary.invalidSkillDescription`). The file is backed up first and left as it is when that fails (`agentLibrary.backupFailed`); the same text answers `changed: false` and writes nothing.
- **Install from a folder on this machine**: `agentLibrary.importSkill {directory}` copies the folder the user chose into the library. Its `SKILL.md` is a regular file, not a link (`agentLibrary.notSkill`). The copy reads through handles that never follow a link, so it reads nothing outside the folder; it leaves out links, `.git` and `.DS_Store` (counted in `skipped`), refuses a device, socket, pipe or other special file (`agentLibrary.specialFile`), takes at most 1024 files, 16 MiB and 16 levels (`agentLibrary.skillTooLarge`), and keeps executable bits. A copy that fails leaves nothing behind. `sources.json` (owner-only) records the source: the path, the time `installedAtMs` and a digest of what was copied; skills in `read` carry `source: {path, installedAtMs}`. A skill imported from an agent with `{agent, name}` or made with `createSkill` has none.
- **Check the sources**: `agentLibrary.checkSkillSources {names?}` answers `{name, path, installedAtMs, state, reason?, edited}` for each skill with a source: `state` is `unchanged`, `changed` or `unavailable` (`reason` is the refusal a reinstall would give, such as `agentLibrary.sourceMissing`), and `edited` says whether the library's copy differs from what was copied. It reads every file of the source folders and changes nothing.
- **Reinstall from the source**: `agentLibrary.reinstallSkill {name, discardEdits?}` copies the folder again by the rules of `importSkill` and puts the copy in place of the library's. A skill without a source is `agentLibrary.noSource`; an edited library copy needs `discardEdits: true`, else `agentLibrary.skillEdited`; the same content answers `changed: false`. The replaced directory moves into the skill's backups, and nothing changes when it cannot (`agentLibrary.backupFailed`); when the copy cannot take its place the directory is put back (`agentLibrary.writeFailed`). Agents that link the skill read the new version at once.
- **Remove**: `agentLibrary.removeSkill {name}` removes the skill's links from the granted agents, then the skill, its source record and its backups.

See [Library skills](../../contract/v1/README.md#library-skills) in the contract.

### Items only in agents

`found` in `read` groups what agents hold outside the library, so the host compares nothing itself: MCP servers by name, hooks by event, matcher, command and timeout (under the portable event and matcher where a hook is one), skills by name (the skills directories first, then what the CLIs installed), subagents, commands and rules by name, each category apart (the user's own files compared by their bytes, what CLIs installed by description), environment variables by name, told apart by their values. Each group lists each agent's copy and which distinct copy it is (`variant`), marks, when the library has an item of the name, whether the copy differs from it (`differsFromLibrary`), and says whether the library can import it and from which agent (`importFrom`) or why not (`reason`). Two copies that differ only in a value are two variants, and no group carries a value.

### Instruction files

The library holds up to 64 instruction sets, each with its own switch `on` and agent list `agents` (empty is every agent). An agent's instructions are the text of each set that is on and gives it its text, in `sets` order, then the agent's `extra`, a blank line apart and ending with one line break. An older library named its one set in `active`; Core reads that set as on and every other as off, so the instructions are byte for byte the same. `read` never answers `active`, and a `save` with `active` is refused with `agentLibrary.invalidLibrary`.

- **Only its own block**: Core writes only between `<!-- lithe:begin (written by Lithe from the agent library) -->` and `<!-- lithe:end -->`. Every line outside is the user's and kept byte for byte; only the blank lines next to the block become one. A new block goes after the user's text, extra blocks and stray marker lines are removed, and empty instructions remove the block. A `<!-- lithe:` in the library's text is written `<!-- lithe :`, so it cannot end the block. Writing again never grows the file.
- **State**: `instructions` in `agentLibrary.read` is `{path, state, ownLines?}`, `state` being `absent`, `noBlock`, `current`, `stale` (the library changed, or there is more than one block), `edited` (a block holds text Lithe did not write), `tooLarge` or `unreadable` (cannot be read or is not UTF-8); `ownLines` counts the lines of the user's own text outside the block.
- **Sync after a save**: once the library is saved, Core writes the block of every agent that follows the library (`enabled`) and answers `instructions`, one `{agent, result, reason?}` per agent, `result` being `written`, `unchanged`, `skipped` (an `edited` block is never written over, or the agent is not granted or has no instruction file) or `failed` (`reason` is the refusal code). One agent's failure never affects the others, and the library stays saved.
- **Writing over an edited block**: `apply` with `{category: "instructions", op: "write", replace?}` writes one agent; a block the user edited needs `replace: true`, otherwise `agentLibrary.otherInstructions`.
- **Older files**: a file an older Core wrote whole, whose bytes match the digest it kept, becomes the block alone at the next write; any other file without a block is the user's text, and the block goes after it without asking.
- **Import**: `apply` with `{category: "instructions", op: "import", id, name?, revision, replace?}` moves the user's text outside the block into the library: with `name` into a new set for this agent alone (`agentLibrary.setExists` when `id` is taken), without it to the end of the existing set (`agentLibrary.unknownItem` when there is none; text the set holds already is not added twice). Core backs the file up, leaves only the block in it, then saves the library, and puts the file back when the library cannot be saved. It answers `{changed, revision, instructions}`, `instructions` as for `save`.
- **No longer following after a restore**: when `agentProviders.restore` puts the instruction file back, it also turns the agent's `enabled` off (answering `unfollowed: true`), so the next save does not write the block into the restored file again.

See the [contract](../../contract/v1/README.md#instruction-files).

### Models and model providers

An agent whose `configuration` also declares `providers: {read, edit?, operations?, listKeptBy?, editsHeaders?, probe?, probes?}` lets the host show the model the CLI uses, its model providers, profiles and signed-in account label, and lets the user change them. It shares `files`, the `agents.configuration` grant and the staged-copy flow with MCP servers and hooks:

- `read` reports a `litheAgentProviders` snapshot, each value with its layer (`user`, `profile`, `default`, `environment`) and its source file or variable name; `edit` changes only the staged copy Core gives it, and Core reads the copy back to see the change before replacing the file atomically; when `edit` reports no change, Core likewise sees that the file already holds it, else `agentProviders.editNotApplied`.
- `operations` lists what `edit` does (`addProvider`, `updateProvider`, `removeProvider`, `setProviderEnabled`, `setModel`, `setEffort`, `setSpeed`, `setModelMenu`, `setProvider`, `setProfile`); Core refuses any other with `agentProviders.unsupportedOperation` before calling the plugin.
- **Keys are write-only**: `addProvider` and `updateProvider` may carry a `key` (1–1024 bytes without control characters or line breaks, else `agentProviders.invalidKey`), and `updateProvider` may carry `clearKey: true`; both together are `agentProviders.invalidChange`, and neither keeps the key. Core hands the key in memory to the plugin's `edit` only; no answer, log, event or error carries it, and a read answers only `keySet`, whether there is one. The key's environment variable `keyVariable`, headers and query parameters are names only; the snapshot has no field that could hold a value, and an extra field refuses the whole answer. When the CLI keeps an endpoint in its settings' environment block, the plugin reports it as that provider's `baseUrl` and every other variable of the block by name only, in `environmentNames`.
- An endpoint is an `http` or `https` URL without a user, password, query or fragment; names and lists have upper limits.
- Plugins never read the CLI's credential files (such as `auth.json` or `.credentials.json`) or the system keychain; the account label comes only from settings or CLI commands that carry no credentials.
- A current model, provider or profile an environment variable sets would not change by editing the file, so Core refuses it with `agentProviders.overridden`; providers built into the CLI are shown, never changed or removed.
- **Providers Lithe keeps**: a plugin for a CLI whose configuration holds one custom endpoint declares `listKeptBy: "lithe"`. Core keeps the providers the user saved, `{id, name, baseUrl, protocol?, model?}` and whether the plugin stored a key, in `saved-providers.json` in the library directory (owner-only, never a key); the plugin keeps each key in its own namespace with `lithe/host/credentials/set|get|delete` (the `credentials.store` permission). A read matches the custom provider in use to a saved one by `baseUrl` and appends the saved providers not in use with `origin: "lithe"`. A taken ID is `agentProviders.providerExists`, a taken endpoint `agentProviders.endpointExists`, and removing the provider in use `agentProviders.activeProvider`. Core saves the list before calling the plugin and puts it back when the plugin fails.
- **Backups and restore**: `apply` backs a file up before replacing it, in the same backup the library's changes use; see "Backups before a change, and restore" below.
- **Listed models** (added within `agents` 0): the plugin may list the models the agent offers in the `read` snapshot, `models` (each `{id, name?, provider?, efforts?, defaultEffort?, speeds?, defaultSpeed?, contextWindow?, description?}`, at most 512), with the reasoning efforts `efforts` and speeds `speeds` the CLI offers (such as a normal speed and a fast mode, at most 16 each) and the `effort` and `speed` in use. Without a list from the plugin there is none: neither the host nor Core keeps model names of its own.
  - **Picking**: `setModel` may carry `effort` and `speed` (when the plugin also declares `setEffort` and `setSpeed`), beside `setEffort` and `setSpeed`; all go to the file `targets.model` names. With a list, Core checks that a value is listed (`agentProviders.unknownModel`, `unknownEffort`, `unknownSpeed`) and then the combination rules the plugin gives: only the `efforts` and `speeds` a model lists, and on a model change the effort and speed it keeps must suit the new model too (a value whose layer is `default` follows the model and is not checked; one Core can replace with the new model's default, as the next point says, is replaced first); otherwise `agentProviders.unsupportedCombination`, all before the plugin is called.
  - **Defaults carried on a model change** (added within `agents` 0): when a `setModel` leaves out `effort` (or `speed`) and the one in use is not among those the new model lists, Core puts the new model's `defaultEffort` (or `defaultSpeed`) in its place in the same change; the plugin's `edit` receives it as if the host had sent it, and the answer adds `replaced: {effort?, speed?}`, each `{from, to}`, the ID in use before and the default written, so the host can tell the user without working it out. Core replaces only when the plugin declares `setEffort` (or `setSpeed`), lists the new model with levels of that kind and a default among them, and the value in use comes from neither the `default` layer (which follows the model, so Core writes nothing) nor the `environment` layer (the variable would hide what the file holds, so the change is refused as before). An effort or speed the change gives is used as given and never replaced; for `applyModelSettings`, one the `settings` give counts as given even when it is the one in use.
  - **Show switches**: `agentProviders.showModels {agent, show?, hide?}` (user requests only) shows or hides models in Lithe's pickers. Core records the hidden models, in the order hidden, in `models.json` in the library directory (owner-only, no secrets), and `read` gives each listed model `shown`. Every model is shown by default, including one the plugin adds later; a model the plugin drops is no longer listed but keeps its record, and is hidden again when it comes back; an agent keeps at most 1024 records, dropping the oldest of models no longer listed first. Core checks a switch against the list it read last, without asking the plugin each time.
  - **The CLI's own model menu**: when the plugin declares `setModelMenu`, Core hands the shown models (in the plugin's order) to the plugin as `{op: "setModelMenu", models}` on a staged copy of the file `targets.modelMenu` names after a switch changes; the re-read `modelMenu` must be exactly those models, and when the plugin fails the switches go back. Without it the switches affect only Lithe's pickers. The host cannot send `setModelMenu` itself (`agentProviders.invalidChange`).
  - **Settings as one group**: `agentProviders.readModelSettings {agent}` answers `{settings: {hidden, model?, effort?, speed?}}`, and `agentProviders.applyModelSettings {agent, settings}` (user requests only) writes it back: it checks every model, effort and speed change by the rules of `apply` first, changes nothing when one is refused, then makes them, replaces the hidden records and has the CLI's menu follow. It answers `{changed, replaced?}`, `replaced` as for `apply`. Plans, below, apply the model through this group.
- **Provider presets** (added within `agents` 0): the plugin may list `presets` in the `read` snapshot, the providers its CLI can reach that the plugin knows (each `{id, name, description?, kind?, baseUrl?, protocol?, model?, keyVariable?, keyOptional?, headerNames?, keysUrl?}`, at most 128, IDs unique). `kind` is `vendor` (the models' own maker), `relay` (a service that resells the models of many makers) or `local` (a server on the user's machine); a preset without `baseUrl` is reached at an address the user gives; `keysUrl` is the page where the user makes a key, opened in the browser only on the user's click; with `listKeptBy: "lithe"` a preset names no `keyVariable`. A preset that breaks a rule refuses the whole snapshot as `agentProviders.invalidSnapshot`. Without a list from the plugin there is none: neither the host nor Core keeps provider lists or addresses of its own. When the user picks a preset, the host sends an ordinary `addProvider` (the fields the user confirmed, the key and the headers the user typed); Core records no link between a provider and a preset.
- **Request headers** (added within `agents` 0): the plugin reports a provider's request headers either as `headerNames`, names only, or as `headers: [{name, valueSet?, variable?}]` (at most 64), never both for one provider; `valueSet` is whether the configuration holds a value, and the value is never reported. A plugin whose `edit` saves headers declares `editsHeaders: true` (only with `listKeptBy: "cli"`: Lithe keeps no header values for a provider it saves). Then `addProvider` and `updateProvider` may carry `headers: [{name, value?}]`, the whole list after the change: a header with `value` takes it; one without keeps the value of that name (ASCII case ignored), `agentProviders.unknownHeader` when there is none; a header left out is removed; a change without `headers` keeps them all. At most 64 headers, names unique and none an HTTP client sets itself (such as `Host` or `Content-Length`), values 1–8192 bytes without control characters, else `agentProviders.invalidHeaders`; `headers` without `editsHeaders` is `agentProviders.unsupportedOperation`. Header values are write-only like keys, handed in memory to the plugin's `edit` and `probe` only.
- **Probes** (added within `agents` 0): once the plugin declares a `probe` function and the `probes` it answers (`fetchModels`, `testConnection`), the host may, on the user's click, send `agentProviders.fetchModels` to list the models a provider serves, or `agentProviders.testConnection` to test the endpoint, key and model with the smallest request of the protocol. The plugin's backend makes the request with its own HTTP client; Core does no networking and reads no key. Core checks that the request comes from the user (`agentLibrary.userActionRequired`), that the plugin declares the probe (`agentProviders.unsupportedProbe`), that the fields and endpoint are valid, and that the provider exists (`agentProviders.unknownProvider`, `agentProviders.noEndpoint`); then it gives the plugin the provider with what the agent has filled in, the key and headers the user typed, the time budget `timeoutMilliseconds` (20 seconds) and the answer size limit `maximumResponseBytes` (8 MiB for a list of models, 64 KiB for a connection test), and waits at most 30 seconds. The plugin reaches only the endpoint's origin, follows no redirect, and uses the proxy and certificates the CLI would. The answer has only a closed `category` (`ok`, `unauthorized`, `notFound`, `rateLimited`, `requestRejected`, `serverError`, `redirected`, `invalidResponse`, `responseTooLarge`, `timeout`, `dnsFailed`, `connectFailed`, `tlsFailed`, `noKey`, `unsupported`), the HTTP `status`, the server's error `code`, `durationMs` and the `models`; no field holds text, so no server message reaches the host, which shows its own message for each category. A failed connection is a result, not a refusal; a failed call is `agentProviders.probeFailed` and an answer that breaks the rules `agentProviders.invalidProbeAnswer`. A probe saves nothing, and nothing probes in the background.

The commands are `agentProviders.read {agent?}`, `agentProviders.apply {agent, change}`, `agentProviders.restore {agent, discardLaterChanges?}`, `agentProviders.showModels {agent, show?, hide?}`, `agentProviders.readModelSettings {agent}`, `agentProviders.applyModelSettings {agent, settings}`, `agentProviders.fetchModels {agent, provider, key?, headers?}` and `agentProviders.testConnection {agent, provider, key?, headers?}`; fields, refusal codes and a full example are in the [contract](../../contract/v1/README.md#models-and-providers), the rules of listed models in its [Listed models](../../contract/v1/README.md#listed-models), presets, headers and probes in its [Provider presets](../../contract/v1/README.md#provider-presets), [Request headers](../../contract/v1/README.md#request-headers) and [Probes](../../contract/v1/README.md#probes), and sample data in `fixtures/agents/model-catalog.json` and `fixtures/agents/provider-probes.json`.

### Plans

A plan (added within `agents` 0) keeps each agent's model and its library switches together under a name, and switches back to them in one step. Plans are Lithe's own data: plugins neither declare nor read nor change them, and an agent is in a plan through its `configuration` alone, with no change to its plugin. There is no plan until the user captures one.

- **Storage**: `plans.json` in the library directory (owner-only, living as long as the directory); `revision` is the file's SHA-256, or `empty` without a file. `capture`, `update` and `delete` change it only while it is still at the `revision` given (`agentPlans.revisionChanged`); a file Core cannot read as plans is `agentPlans.invalidPlansFile`, never rewritten on Core's own; plans that would make it larger than the 8 MiB Core reads are not written (`agentLibrary.fileTooLarge`). At most 64 plans (`agentPlans.tooManyPlans`); a plan covers at most 256 agents and, for each, no more servers, hooks, skills or hidden models than the library and the model settings keep, a capture past them writing nothing (`agentPlans.planTooLarge`). A name is 1–128 characters without leading or trailing spaces or control characters (`agentPlans.invalidName`), unique (`agentPlans.nameExists`); an icon is a 1–64 character token of the same rules the host chose, opaque to Core (`agentPlans.invalidIcon`). A name or icon that follows the rules but looks like a key has a refusal of its own (`agentPlans.secretLikeName`, `agentPlans.secretLikeIcon`).
- **What a plan keeps of an agent**: only what the plugin lets Lithe change and the user set. For each of `setProfile`, `setProvider`, `setModel`, `setEffort` and `setSpeed` the plugin declares, the profile, provider (with `listKeptBy: "lithe"`, the saved provider in use), model, effort or speed in use, and only a value of the `user` layer or without a source; for a plugin that lists models, every hidden record of Lithe's pickers, `hiddenModels`; for a plugin that changes MCP servers or hooks, whether each library server and hook is on (`true`) or off (`false`) for the agent; for an agent that declares `skills` or `instructions`, each library skill's switch and whether it follows the library's instructions. The switches of the library's instruction sets (`on` and `agents`) are the library's own and kept once per plan.
- **What an empty value means**: a field the plan leaves out, or an empty map, is left as it is when the plan is applied; `hiddenModels: []` is a value, the pickers hiding no model. A value of the `default` or `profile` layer follows the CLI's default or the profile and is not kept: no change removes a setting, so it could not be put back. A value an environment variable sets is not kept, and is reported in `skipped` as `agentProviders.overridden`.
- **No secrets**: a plan keeps no text (no set text, agent extra text, or server or hook command). Every value is run through the shared redaction rules first; one they would change (such as `sk-…`) is not kept and is reported by kind as `agentPlans.secretLike`, without the value; a `plans.json` that follows the rules but holds such a value (edited outside Lithe, or kept before the redaction rules changed) is still read: Core sets each such value aside in memory, never previews, applies or compares it in `current`, and the rest of the plan and the other plans stay usable. The plan lists what was set aside in `withheld: [{agent?, item, key?, reason}]`, `reason` being `agentPlans.secretLike` and `item` being `name`, `icon`, `agent` (an agent key that looks like a key) or an item `preview` names other than `instructions`; an `agent` or `key` that would look like a key is left out. The host asks the user to capture the plan again. `hiddenModels` with one such ID is set aside whole (without it that model would show), and so is an instruction set's switch with one such agent (without it the set could reach every agent); a name set aside becomes the plan's `id`, unique among the names, since a plan always has one. `list`, `preview`, `apply` and `current` never write `plans.json`; the next `capture`, `update` or `delete` writes it without what was set aside and keeps the `withheld` records: capturing into the plan drops all but those of `name` and `icon`, and `update` drops those two.
- **Conflicts and deletions**: an agent's own server or skill of the same name that differs (`conflict`) is neither kept nor overwritten nor removed, and is reported as `agentPlans.ownItem`; an item deleted from the library after the capture is skipped on apply as `agentLibrary.unknownItem`; an item added to the library later is in no plan and never touched. An agent that is not installed or not granted is skipped (`agentLibrary.unknownAgent`, `agentLibrary.notGranted`).
- **Preview and apply**: `agentPlans.preview {plan}` answers, per agent, what each item would change from and to (`changes`) and what would be skipped and why (`skipped`), the change to the library's instruction sets, and a `token`. `agentPlans.apply {plan, token}` (user requests only) reads and compares again, and when that differs from the preview it changes nothing and refuses with `agentPlans.stateChanged`. Otherwise it goes agent by agent through the existing changes: `setProfile`, `setProvider`, the model, effort and speed as one group (as `applyModelSettings`, everything checked before the first change), the hidden records, then MCP servers, hooks and skills (as `agentLibrary.apply`, on the plugin's staged copy, backed up first), and last one library save of the follow switches and set switches with a sync of the instruction files. One item's failure never stops the others; the answer gives each agent `applied`, `partial`, `failed`, `unchanged` or `skipped`, and each item `changed`, `unchanged`, `failed` (with the refusal code) or `skipped`.
- **The plan in use**: `agentPlans.current` answers which plans match now (`inUse`: at least one item of an agent compared, nothing to change, every agent of the plan read, agents not installed or not granted aside) and the agents whose read failed (`unread`).

The commands are `agentPlans.list`, `agentPlans.capture {revision, name, icon?}` or `{revision, plan}`, `agentPlans.update {revision, plan, name, icon?}`, `agentPlans.delete {revision, plan}`, `agentPlans.preview {plan}`, `agentPlans.apply {plan, token}` and `agentPlans.current`; fields, refusal codes and an example are in the [contract](../../contract/v1/README.md#plans), and a sample file and every token in `rust/fixtures/agents/plans-v1.json`.

### Backups before a change, and restore

Before Core replaces any of an agent's files, it backs the file up under `backups/` in the library directory (directories `0700`, files `0600`), whichever command replaces it: a declared file `agentProviders.apply` changes, a declared file `agentLibrary.apply` changes for an MCP server, hook, a declared file `agentPlans.apply` changes through the same changes or environment variable, a subagent, command or rule file an `agentLibrary.apply` writes or removes (a restore puts a removed file back and removes one a `put` created), and the instruction file an `agentLibrary.apply` write or import or the sync after an `agentLibrary.save` changes, including the write over an edited block that the user confirmed with `replace: true`. A skill link replaces and removes nothing of the agent's own, so it is not backed up, and a restore leaves it as it is. When the backup cannot be kept, the file is not changed and the command refuses in its own domain: an `agentLibrary.*` command with `agentLibrary.backupFailed`, an `agentProviders.*` command with `agentProviders.backupFailed`. A library skill's `SKILL.md` that `agentLibrary.writeSkill` replaces is backed up the same way (one baseline and the newest 20), and the directory an `agentLibrary.reinstallSkill` replaces is kept there as `replaced/`; no restore command reads them, and removing the skill removes them.

- **One baseline per file**: the baseline is the file as it was before Lithe's first change since the last restore, or that it did not exist. Whether the library or a providers change reaches the file first, it is kept once and later changes never replace it, also when a CLI keeps its MCP servers and model providers in one file. Core also keeps the SHA-256 of what Lithe last wrote and the newest 20 earlier contents. A backup is a byte-for-byte copy and may hold keys; it stays in the local Lithe data directory and never goes into a log, a plugin or the host.
- **Status**: while a backup exists, each agent of `agentLibrary.read`, and of `agentProviders.read` for an agent that declares `providers`, carries the same `backup: {savedAtMs, modifiedSince}`: when the oldest baseline was kept, and whether a backed-up file now differs from what Lithe last wrote (a file that is gone or cannot be read counts as changed).
- **Restore**: `agentProviders.restore {agent, discardLaterChanges?}` accepts only a request the user started, for any agent that declares `configuration` and whose plugin is granted, with or without `providers`. It puts each backed-up file back as its baseline, removing a file that did not exist. No backup is `agentProviders.noBackup`, a file changed after Lithe's last write without `discardLaterChanges: true` is `agentProviders.changedSinceApply` (neither writes anything), and a restore that cannot be written is `agentProviders.restoreFailed`.
- **State follows the disk after a restore**: before it puts the instruction file back, Core forgets the digest of what it last put in the block and turns the agent's `enabled` off, answering `{restored: true, unfollowed}`; `unfollowed` says whether the restore stopped the agent following the library (`false` when no instruction file was put back, the agent did not follow, or `library.json` cannot be read). `instructions.state` then follows what the file holds; once the user turns following on again, the block goes after the restored text, and a block in it Lithe did not write is `edited`. MCP servers and hooks are read from the restored files. The rest of the library, the providers Lithe keeps and the keys a plugin keeps do not change.
- The backups of library changes, `backup` in `agentLibrary.read` and restoring an agent without `providers` were added within `agents` 0. See the [contract](../../contract/v1/README.md#backups-and-restore).

### Contract sections

| Section | Content |
| --- | --- |
| [Agents](../../contract/v1/README.md#agents) | Overview and manifest example |
| [Agent declarations](../../contract/v1/README.md#agent-declarations) | Fields, limits, and the programs the install review lists |
| [Agent permissions and activation](../../contract/v1/README.md#agent-permissions-and-activation) | The five permissions, `onAgent:<id>`, and refusal codes |
| [Host commands](../../contract/v1/README.md#host-commands) | The `agents.*` commands the host calls and the event queue |
| [CLI versions and installation](../../contract/v1/README.md#cli-versions-and-installation) | The `latestVersion` function, `agents.cliVersions`, version comparison, the cache, update all, the install section, and refusal codes |
| [Native sessions](../../contract/v1/README.md#native-sessions) | Launch flow, notifications, host methods, session events |
| [Composer items and prompt references](../../contract/v1/README.md#composer-items-and-prompt-references) | Candidate reports, triggers, cold-start fallback, matching, references and error codes |
| [Session records](../../contract/v1/README.md#session-records) | Session sources, the `scan` and `read` functions, totals, and refusal codes |
| [Usage features](../../contract/v1/README.md#usage-features) | The `usage` declaration, the `agentUsage.*` commands, the plugin's rate-limit and exchange-rate functions, where settings and rate-limit history are kept, and refusal codes |
| [Agent configuration](../../contract/v1/README.md#agent-configuration) | The `configuration` declaration, the library's storage, commands and filters, the `read` and `edit` functions, limits, and refusal codes |
| [MCP servers](../../contract/v1/README.md#mcp-servers) | A server's further fields, write-only values, writing by declaration, states, and importing from an agent |
| [Library skills](../../contract/v1/README.md#library-skills) | Creating a skill, reading and writing `SKILL.md`, installing from a folder, checking sources and reinstalling, removing, and refusal codes |
| [Subagents, commands and rules](../../contract/v1/README.md#subagents-commands-and-rules) | Subagent, slash command and rule documents, writing by declaration, the records states come from, removing and importing |
| [Environment variables](../../contract/v1/README.md#environment-variables) | Write-only values, states, and importing from an agent |
| [Found items](../../contract/v1/README.md#found-items) | How items only in agents are grouped, compared and imported |
| [Pasted servers](../../contract/v1/README.md#pasted-servers) | The shapes `agentLibrary.parseServers` reads and its problem reasons |
| [Instruction files](../../contract/v1/README.md#instruction-files) | Lithe's block in the instruction file, its states, the sync after a save, import, and how existing data is migrated |
| [Models and providers](../../contract/v1/README.md#models-and-providers) | `configuration.providers`, the `agentProviders.*` commands, snapshots and changes, privacy rules, and refusal codes |
| [Plans](../../contract/v1/README.md#plans) | The `agentPlans.*` commands, the plans file, what a plan keeps of each agent, preview, apply, and refusal codes |
| [Backups and restore](../../contract/v1/README.md#backups-and-restore) | Backups before library and providers changes, the `backup` status, `agentProviders.restore` and its refusal codes |
| [Privacy and logging](../../contract/v1/README.md#privacy-and-logging) | Logs carry only IDs and metadata; no credential file is read |
| [Limits of version 0](../../contract/v1/README.md#limits-of-version-0) | No ACP client; trusted local workspaces only |
| [Rust Core API: Commands](https://github.com/Lithe-IDEA/Lithe-core-rust/blob/main/rust/contracts/rust-core-api.md#commands) | The `agents.*`, `agentSessions.*`, `agentUsage.*`, `agentLibrary.*`, `agentProviders.*`, and `agentPlans.*` commands (Rust Core API document) |

### Examples and cases

| File | Content |
| --- | --- |
| [`agents/agents.plugin.json`](../../contract/v1/fixtures/agents/agents.plugin.json) | An agent with a native session, a terminal form, an update command, a latest-version function, an install page, one session source, a library configuration declaration, and every usage feature |
| [`agents/terminal-agent.plugin.json`](../../contract/v1/fixtures/agents/terminal-agent.plugin.json) | A terminal-only agent without a backend |
| [`manifest/invalid-manifests.json`](../../contract/v1/fixtures/manifest/invalid-manifests.json) | Rejection cases built on these two manifests |
| [`agents/cli-versions.json`](../../contract/v1/fixtures/agents/cli-versions.json) | How `agents.cliVersions` compares an installed version with the newest one, and which `latestVersion` answers it takes and refuses |
| [`agents/native-session.json`](../../contract/v1/fixtures/agents/native-session.json) | Native-session notifications with the calls each session's handler receives, the `turnEnded` reports of failed starts and prompts, and the `agents` host method requests; all four SDKs test against it |
| [`agent-composer.schema.json`](../../contract/v1/agent-composer.schema.json) / [`composer-v1.json`](../../../../rust/fixtures/agents/composer-v1.json) | Candidate/reference schema and Core cases for triggers, UTF-8 byte offsets, replacement and reference reconciliation |
| [`folder-categories-v1.json`](../../../../rust/fixtures/agents/folder-categories-v1.json) | Cases of the `category` of a session directory group: roots, temporary directories and hidden folders in macOS, Linux and Windows path forms |

### 停止竞争和事件恢复

停止中的当前轮次仍可能报告问题。Core 校验问题的结构、限额、能力和轮次，随后抑制它；同一批的结束事件继续生效。插件可以撤回该问题，不能因为用户已停止就反复重报整个结束批次。畸形或其他轮次的事件仍使整批报告失败，四语 SDK 的报告类型和调用接口均不变。

桌面宿主的事件重放同时受 8192 条和 16 MiB 限额约束，每个活动会话只保留最新交互快照。被拒绝的补充通过独立 `recoveries` 返回，宿主恢复后在下次 `agents.waitEvents` 用 `acknowledge` 确认序列；仅推进游标不代表恢复成功。预留恢复容量耗尽时，新的补充会在交付前返回 `agents.interactionBusy`。详情见[原生会话契约](../../contract/v1/README.md#native-sessions)。
