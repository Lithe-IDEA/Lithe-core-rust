# 最近项目管理 / Recent projects management

[中文](#中文) · [English](#english)

## 中文

插件可以读取并管理 Lithe 起始页的最近项目列表：读取列表、批量修改、调整保留上限。宿主拥有列表、排序、去重、容量与持久化；插件不读写宿主的历史存储。来源工具（IDEA、VS Code 等）的格式解析在插件内，Core 与宿主只见规范化数据，不按工具名加分支。

| 项目 | 内容 |
| --- | --- |
| 宿主方法 | `lithe/host/workspace/recentProjects.list`、`.edit`、`.setCapacity` |
| 能力版本 | 无新版本；现有协议内增加，经 `getCapabilities` 发现 |
| API 编号 | API-05（工作区上下文） |
| 权限 | `workspace.recentProjects.read`（list）、`workspace.recentProjects.write`（edit、setCapacity）；都是单独方法授权，不随 `workspace` 服务授予，需 `backend` |
| 激活事件 | 无专用；后端按插件声明启动，操作由用户运行插件命令发起 |
| Lithe 桌面端 | 接线中；未注册处理器的宿主不列出方法 |
| 官方 SDK | Rust、Go、Node、Java 随本扩展下一次发布提供 |

### list

请求 `{}`。回答 `{capacity, defaultCapacity, entries}`：`capacity` 当前未置顶保留上限，`defaultCapacity` 恢复默认值（20）。`entries` 按起始页顺序、置顶在前，每项含 `path`、`lastOpenedAt`、`pinned`、`tags`；远程项目只含 `remote: {name}`（显示名），**不返回连接 ID、SSH 指纹、WSL、容器**。

### edit

请求 `{operations, dryRun?}`，`operations` 非空：

| op | 字段 | 说明 |
| --- | --- | --- |
| `upsert` | `entries: [{path, lastOpenedAt}]` | 只接受本地绝对路径；已有路径取较新时间，保留置顶与标签；不能新建远程项目 |
| `remove` | `paths` | 本地路径或远程标识 |
| `setPinned` | `path, pinned` | |
| `setTags` | `path, tags` | ≤16 个、每个 ≤64 字节 |

整批原子：按顺序作用于最新列表，排序裁剪只在末尾一次。不存在的路径忽略。路径总数 ≤1024，另受 `hostRequestBytes`。回答 `{added, removed}`。`dryRun: true` 只算不存不发。

### setCapacity

请求 `{capacity, dryRun?}`，`capacity` 1–200；传 `list` 的 `defaultCapacity` 恢复默认。回答 `{capacity, removed}`。调低立即裁剪超出上限的未置顶项目（置顶不受影响），宿主丢弃其元数据；插件应先 `dryRun` 让用户确认 `removed`。宿主持久化该值，用于所有 reduce 调用，改动发布到各窗口。

### 错误

复用既有码：未知顶层选项 `plugin.host.unsupportedOption`（`-32018`，`details.option`）；请求畸形 `plugin.host.invalidParams`（`-32602`）；未授权 `plugin.host.permissionDenied`（`-32010`）；无处理器 `plugin.host.unavailable`（`-32601`）；存储失败 `plugin.host.failed`（`-32603`），原子写入失败保留原列表。旧 Core 安装时 `plugin.permission.unknown` 拒绝未知权限。

### 第二个使用场景

IDEA 导入、VS Code 导入、清理失效项目、导出列表都用同一组方法；各自在插件内解析格式，宿主与 Core 无需知道来源。

### 契约章节

| 章节 | 内容 |
| --- | --- |
| [Workspace contexts and capability discovery](../../contract/v1/README.md#workspace-contexts-and-capability-discovery) | 方法表、参数、合并、授权与错误 |

### 示例与用例

| 文件 | 内容 |
| --- | --- |
| [`backend/recent-projects-import.plugin.json`](../../contract/v1/fixtures/backend/recent-projects-import.plugin.json) | 声明读写两权限与 `window.messages` 的后端插件 |
| [`backend/function-protocol.json`](../../contract/v1/fixtures/backend/function-protocol.json) | `hostRequests` 中三方法的转发、授权与拒绝用例 |

---

## English

A plugin can read and manage Lithe's welcome-screen recent projects list: read the list, edit it in batches, and adjust the retention capacity. The host owns the list, ordering, deduplication, capacity and persistence; the plugin never reads or writes the host's history store. Source-tool format parsing (IDEA, VS Code, …) lives in the plugin; Core and the host see only normalized data and add no branch per tool name.

| Item | Value |
| --- | --- |
| Host methods | `lithe/host/workspace/recentProjects.list`, `.edit`, `.setCapacity` |
| Capability versions | No new version; added within the existing protocol, discovered through `getCapabilities` |
| API IDs | API-05 (workspace contexts) |
| Permissions | `workspace.recentProjects.read` (list), `workspace.recentProjects.write` (edit, setCapacity); each a method grant of its own, not granted with the `workspace` service, requires `backend` |
| Activation events | None dedicated; the backend starts on the plugin's declaration, operations start when the user runs a plugin command |
| Lithe desktop | Integration in progress; a host without a handler does not list the methods |
| Official SDKs | Rust, Go, Node and Java ship them in their next release after this extension |

### list

Request `{}`. Answer `{capacity, defaultCapacity, entries}`: `capacity` is the current unpinned retention limit, `defaultCapacity` restores the default (20). `entries` are in welcome-screen order, pinned first, each with `path`, `lastOpenedAt`, `pinned`, `tags`; a remote project carries only `remote: {name}` (its display name), **never the connection ID, SSH fingerprint, WSL or container route**.

### edit

Request `{operations, dryRun?}`, `operations` non-empty:

| op | Fields | Notes |
| --- | --- | --- |
| `upsert` | `entries: [{path, lastOpenedAt}]` | Local absolute paths only; a listed path keeps the newer time, its pin and tags; cannot create a remote project |
| `remove` | `paths` | Local paths or remote identities |
| `setPinned` | `path, pinned` | |
| `setTags` | `path, tags` | ≤16 labels of ≤64 bytes |

The batch is atomic: operations run in order on the latest list, ordering and capacity apply once at the end. Unknown paths are ignored. Total paths ≤1024, plus `hostRequestBytes`. Answer `{added, removed}`. `dryRun: true` computes without saving or publishing.

### setCapacity

Request `{capacity, dryRun?}`, `capacity` 1-200; pass `defaultCapacity` from `list` to restore the default. Answer `{capacity, removed}`. Lowering trims the unpinned projects beyond the limit at once (pinned unaffected) and the host discards their metadata; a plugin should preview with `dryRun` and let the user confirm `removed`. The host persists the value, uses it for every reduction, and publishes the change to every window.

### Errors

Existing codes reused: unknown top-level option `plugin.host.unsupportedOption` (`-32018`, `details.option`); malformed request `plugin.host.invalidParams` (`-32602`); no grant `plugin.host.permissionDenied` (`-32010`); no handler `plugin.host.unavailable` (`-32601`); storage failure `plugin.host.failed` (`-32603`), atomic write keeps the previous list on failure. An older Core refuses an unknown permission at install with `plugin.permission.unknown`.

### A second use case

IDEA import, VS Code import, cleaning dead projects, exporting the list all use the same methods; each parses its format inside the plugin, and the host and Core need not know the source.

### Contract sections

| Section | Content |
| --- | --- |
| [Workspace contexts and capability discovery](../../contract/v1/README.md#workspace-contexts-and-capability-discovery) | Method table, params, merge, grant and errors |

### Examples and cases

| File | Content |
| --- | --- |
| [`backend/recent-projects-import.plugin.json`](../../contract/v1/fixtures/backend/recent-projects-import.plugin.json) | A backend plugin declaring the read and write permissions and `window.messages` |
| [`backend/function-protocol.json`](../../contract/v1/fixtures/backend/function-protocol.json) | Forward, grant and refusal cases of the three methods in `hostRequests` |