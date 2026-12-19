# AI 文本生成 / AI text generation

[中文](#中文) · [English](#english)

## 中文

插件可以用用户在 Lithe 里配置的 AI 供应商一次性生成文本：发一段提示词，拿回一段文本。宿主拥有供应商、模型、端点与密钥，也拥有 HTTP 请求、输出预算和解码；Core 用 `ai.completion.plan` 与 `ai.completion.decode` 校验并规划请求。插件既读不到也改不了这些设置，也不直接联网。

| 项目 | 内容 |
| --- | --- |
| 宿主方法 | `lithe/host/ai/generate` |
| 能力版本 | 无新版本；现有协议内增加，经 `getCapabilities` 发现 |
| API 编号 | API-34（IDE/AI/MCP） |
| 权限 | `ai.generate`；单独方法授权，不随其他 AI 能力授予，需 `backend` |
| 激活事件 | 无专用；后端按插件声明启动，生成由用户运行插件命令或视图交互发起 |
| Lithe 桌面端 | 接线中；未注册处理器的宿主不列出方法 |
| 官方 SDK | Rust、Go、Node、Java 随本扩展下一次发布提供 |

### generate

请求 `{context, prompt, system?}`：

| 字段 | 说明 |
| --- | --- |
| `prompt` | 必填，自由文本，非空，不超过 32000 字节（UTF-8），原样发送 |
| `system` | 可选，不超过 16000 字节（UTF-8）；空白或省略时用 Core 的固定默认指令 |

回答 `{text}`：生成结果去掉首尾空白，并去掉包住整段答案的一层 Markdown 代码围栏。没有采样温度，也不流式返回。

宿主经 Core 的 `ai.completion.plan` 规划请求：沿用提交信息生成的供应商协议（`responses`、`chatCompletions`、`anthropicMessages`）、端点规范化与 4096 输出 token 预算，所以推理模型的思考也计入同一预算。宿主解析密钥、带上认证头、用自己既有的 AI 请求超时与响应上限发起 HTTPS 请求，再经 `ai.completion.decode` 取出文本。生成被截断时是失败，不会把半截答案当结果返回。

### 错误

| 情况 | 码 |
| --- | --- |
| 顶层有未知字段 | `plugin.host.unsupportedOption`（`-32018`，`details.option`） |
| 请求畸形、`prompt` 为空或超过上限、`system` 超过上限、缺 `context` | `plugin.host.invalidParams`（`-32602`） |
| 未声明 `ai.generate` 或用户未同意 | `plugin.host.permissionDenied`（`-32010`） |
| 宿主没有注册处理器 | `plugin.host.unavailable`（`-32601`） |
| 上下文已关闭或代次更旧 | `plugin.host.contextExpired` |
| 没有配置供应商、缺密钥、供应商报错、答案为空、生成被截断 | `plugin.host.failed`（`-32603`） |
| 超过宿主自己的 AI 期限 | `plugin.host.timeout`（`-32015`） |

失败信息里不含提示词、答案或密钥，日志也只记插件、会话和结果。旧 Core 安装时会用 `plugin.permission.unknown` 拒绝未知权限。

### 隐私边界

请求与答案都是插件自己的内容，宿主不落盘、不写日志，也不把它们放进任何通知。用量与额度不在此方法内：Agent 用量另见 [Agents](agents.md)。

### 契约章节

| 章节 | 内容 |
| --- | --- |
| [Workflow host methods](../../contract/v1/README.md#workflow-host-methods) | 方法表、参数、权限与错误 |
| [One-shot text generation](../../contract/v1/README.md#one-shot-text-generation) | `ai/generate` 的边界与宿主职责 |

### 示例与用例

| 文件 | 内容 |
| --- | --- |
| [`backend/editor-view-ai-generate.plugin.json`](../../contract/v1/fixtures/backend/editor-view-ai-generate.plugin.json) | 声明 `editor.open` 与 `ai.generate` 的后端插件 |
| [`plugins/host-api-v1.json`](../../../../rust/fixtures/plugins/host-api-v1.json) | `ai/generate` 的授权与拒绝用例 |
| [`plugins/workflow-v1.json`](../../../../rust/fixtures/plugins/workflow-v1.json) | `ai/generate` 的 `prepare` 用例 |
| [`ai/completion-v1.json`](../../../../rust/fixtures/ai/completion-v1.json) | Core 的 `ai.completion.plan` 与 `ai.completion.decode` 用例 |

---

## English

A plugin can generate text once with the AI provider the user configured in Lithe: send a prompt, get text back. The host owns the provider, model, endpoint and credential, and it owns the HTTP request, output budget and decoding; Core validates and plans the request with `ai.completion.plan` and `ai.completion.decode`. A plugin reads none of those settings, changes none of them, and makes no network request of its own.

| Item | Value |
| --- | --- |
| Host method | `lithe/host/ai/generate` |
| Capability versions | No new version; added within the existing protocol, discovered through `getCapabilities` |
| API IDs | API-34 (IDE, AI, MCP) |
| Permissions | `ai.generate`; a method grant of its own, not granted with any other AI capability, requires `backend` |
| Activation events | None dedicated; the backend starts on the plugin's declaration, generation starts when the user runs a plugin command or interacts with a view |
| Lithe desktop | Integration in progress; a host without a handler does not list the method |
| Official SDKs | Rust, Go, Node and Java ship it in their next release after this extension |

### generate

Request `{context, prompt, system?}`:

| Field | Notes |
| --- | --- |
| `prompt` | Required, free text, not blank, at most 32000 UTF-8 bytes, sent unchanged |
| `system` | Optional, at most 16000 UTF-8 bytes; a blank or omitted instruction becomes Core's fixed default |

Answer `{text}`: the generated text trimmed, with one Markdown fence wrapping the whole answer removed. No sampling temperature is sent and the answer is never streamed.

The host plans the request through Core's `ai.completion.plan`, so the provider protocols of commit generation (`responses`, `chatCompletions`, `anthropicMessages`), the endpoint normalization and the 4096 output-token budget apply; a reasoning model's thinking counts against that same budget. The host resolves the credential, attaches the authentication header, performs the HTTPS request within its existing AI request deadline and response bounds, and reads the text back through `ai.completion.decode`. A truncated generation is a failure, never a shorter answer.

### Errors

| Situation | Code |
| --- | --- |
| An unknown top-level field | `plugin.host.unsupportedOption` (`-32018`, `details.option`) |
| Malformed request, blank or oversized `prompt`, oversized `system`, missing `context` | `plugin.host.invalidParams` (`-32602`) |
| `ai.generate` is not declared or the user has not consented | `plugin.host.permissionDenied` (`-32010`) |
| The host has no handler registered | `plugin.host.unavailable` (`-32601`) |
| The context closed or has a newer generation | `plugin.host.contextExpired` |
| No configured provider, a missing credential, a provider error, an empty answer, a truncated generation | `plugin.host.failed` (`-32603`) |
| The host's own AI deadline passed | `plugin.host.timeout` (`-32015`) |

Failures carry neither the prompt, the answer nor a credential, and nothing beyond the plugin, session and outcome is logged. An older Core refuses an unknown permission at install with `plugin.permission.unknown`.

### Privacy boundary

The prompt and the answer are the plugin's own content: the host stores neither, logs neither and puts neither in a notification. Usage and rate limits are not part of this method; agent usage lives in [Agents](agents.md).

### Contract sections

| Section | Content |
| --- | --- |
| [Workflow host methods](../../contract/v1/README.md#workflow-host-methods) | Method table, params, grant and errors |
| [One-shot text generation](../../contract/v1/README.md#one-shot-text-generation) | The bounds of `ai/generate` and what the host owns |

### Examples and cases

| File | Content |
| --- | --- |
| [`backend/editor-view-ai-generate.plugin.json`](../../contract/v1/fixtures/backend/editor-view-ai-generate.plugin.json) | A backend plugin declaring `editor.open` and `ai.generate` |
| [`plugins/host-api-v1.json`](../../../../rust/fixtures/plugins/host-api-v1.json) | Grant and refusal cases of `ai/generate` |
| [`plugins/workflow-v1.json`](../../../../rust/fixtures/plugins/workflow-v1.json) | `prepare` cases of `ai/generate` |
| [`ai/completion-v1.json`](../../../../rust/fixtures/ai/completion-v1.json) | Core's `ai.completion.plan` and `ai.completion.decode` cases |
