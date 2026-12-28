---
name: develop-core
description: 在 Lithe-core-rust 仓库进行 Rust Core 实现、重构、缺陷修复、平台测试、结构化日志目录更新、插件契约与四语官方 SDK 开发或文档维护时使用。规定 Core 架构红线、平台差异数据化与测试放置、英文注释与 Rustdoc 门禁、日志目录与脱敏边界、公共插件 API 复用/禁升版与四语 SDK 同步交付、稳定测试写法和本地 CI 对齐验证。
---

# Lithe Rust Core 开发规范

本 Skill 是 `Lithe-core-rust` 编码与本地验证的快速操作手册；各领域的详细规则保留在对应唯一真源文档中（`CONTRIBUTING.md`、`rust/logging/README.md`、`shared/plugins/guides/plugin-api-pr-guide.zh-CN.md`、`shared/plugins/contract/v1/README.md`），本文件只沉淀高频硬红线与执行清单，不复制会漂移的长篇细节。

路径除特别说明外均相对于本仓库根目录。

## 一、Core 硬红线

1. **确定性与低开销优先**：跨进程/跨语言边界全部使用 UTF-8 JSON；路径标识统一 `/` 分隔的工作区相对路径；行号从 1 开始；列表与序列化顺序必须确定；缓存/队列/输出缓冲必须有命名上限与有界淘汰；禁止静默吞错（不得裸写 `.ok();` 或 `let _ =` 丢弃未豁免失败）。
2. **对具体插件零依赖**：Core 与共享契约只建模通用领域能力，不得按工具名、语言服务器名或具体插件 ID 写特判分支；测试只使用内联合成插件 ID（如 `dev.lithe.test.*`）与 `shared/plugins/contract/v1/fixtures/`。
3. **跨仓契约兼容**：修改 C ABI（`rust/crates/core/`）、JSON 命令名/字段、错误码或公开 Rust 类型签名时，必须检查全部消费者（包括 `Lithe-IDEA` 桌面端桥接与四个官方 SDK），新行为先在 `rust/fixtures/` 补共享用例。
4. **平台差异写成数据**：平台规则（路径比较、Windows 保留文件名、分隔符、Unix 权限位、batch 参数转义等）收进 `lithe-platform`（`rust/crates/platform`）并以 `Platform { Unix, Windows }` 参数表达；`cfg` 仅用于必须调用 OS API 的最小边界。
5. **可取消、有界超时与无残留**：进程启动、管道读取、远端转发与后台线程必须支持取消、有界超时和进程树清理；测试启动的子进程和临时目录在结束前必须彻底回收。

## 二、按任务读取唯一真源（不预读无关文档）

| 任务 | 必读文档 |
| --- | --- |
| 平台差异代码、平台测试、`[package.metadata.lithe-ci]`、工具链升级 | `CONTRIBUTING.md` |
| 新增/修改 Core 命令或跨平台边界 | `rust/contracts/application-boundary.md`、`rust/contracts/rust-core-api.md` |
| 日志事件目录、Core 队列、panic hook、辅助 crate 失败日志 | `rust/logging/README.md` |
| 公共插件 API 扩展、禁升版规则、错误码查重、四语 SDK 同步 | `shared/plugins/guides/plugin-api-pr-guide.zh-CN.md` |
| 插件清单/协议字段、严格解码、权限与错误码（规范定义） | `shared/plugins/contract/v1/README.md` |
| 查 API-01–45 现状、能力版本支持表、登记协议变更 | `shared/plugins/reference/api-catalog.md`、`capabilities-and-versions.md`、`protocol-changelog.md` |
| SDK 单元测试、发版与端到端脚本 | `shared/plugins/README.md` |
| CI 选包、平台测试校验与注释检查实现 | `scripts/rust-core/README.md` |

## 三、平台测试放置与稳定测试

按 `CONTRIBUTING.md` 顺序判定测试位置（命中第一条即停）：

1. 接收 `Platform` 参数的规则 → 留在规则所属 crate，对 `Platform::Unix` 与 `Platform::Windows` 各测一次，不加 `cfg`。
2. 依赖真实 OS 行为（进程树、job object、权限位、batch 启动、可执行文件查找等）→ 放进 `rust/crates/platform-tests/tests/platform/`，需要辅助程序时扩展 `lithe-platform-fixture`；**不得**在其他 crate 新增 `#[cfg(windows)]` / `#[cfg(target_os = "macos")]` 测试。
3. 仅借 Unix 夹具（符号链接/权限位）且在 Linux 上运行的 `#[cfg(unix)]` 测试可留在本 crate；Windows 侧行为另进 `lithe-platform-tests`。
4. 测试里的 `cfg!` 仅用于将夹具转为本机路径格式，**不得**按系统切换预期断言。
5. 例外：必须用 `CARGO_BIN_EXE_*` 启动本包可执行文件的集成测试，可在 `Cargo.toml` 的 `[package.metadata.lithe-ci]` 声明 `hosts`，并在 PR 说明理由。

编写确定性测试：
- 不使用 `std::thread::sleep` 协调并发时序，不使用无界 `.recv()`；改用 channel、barrier、注入时钟、`recv_timeout` 或有界轮询。
- 每次改动测试后跑 `node scripts/rust-core/verify-platform-tests.mjs`，确保没有任何测试在所属 crate 的所有 CI 主机上都被 `cfg` 或 `cfg_attr(..., ignore)` 跳过。

## 四、英文注释与 Rustdoc 门禁

`scripts/rust-core/verify-rust-core-comments.sh` 覆盖 `rust/crates/` 全部第一方代码且无豁免名单：

- 注释一律使用**英文**并随行为同步更新。
- 每个生产模块以简短 `//!` 开头说明职责或架构边界。
- 导出 API、共享请求/响应类型、核心领域类型与 C ABI 入口写 `///`；`unsafe` 函数/块补充 `# Safety` 说明调用前提；内部类型语义不自明时同样补充文档注释。
- 实现内部用 `//` 解释兼容性、顺序、并发、安全或跨平台约束，**不为凑覆盖率复述代码或给平凡访问器写废话**。
- 提交前先跑 `scripts/rust-core/verify-rust-core-comments.sh <crate目录...>`（文本检查覆盖全仓，Rustdoc 只建指定 crate，速度快）。

## 五、结构化日志 v2 速查

完整规范见 `rust/logging/README.md`，高频红线：

- 事件唯一真源在 `rust/logging/events/<root>.json`（12 个固定根）；修改后运行 `node scripts/logging/generate-log-events.mjs` 生成 `rust/crates/diagnostics/src/catalog_generated.rs`，**严禁手改生成文件**，提交前跑 `--check`。
- `description` 去首尾空白至少 16 字符且拒绝通用模板话术；只有 `text` 字段允许并必须写 `reason`（不能写“方便调试”）。
- 源码、编辑缓冲、文件内容、提交说明正文、环境变量值、进程 stdout/stdin、凭据、终端历史与协议正文**禁止入日志**；外部进程 argv 走 `command_trace::format_arguments`，动态通道段只能来自已校验 ID。
- 辅助 crate（`git-host`、`ide-host`、`remote`）经各自 `failure_log` 交由 `rust/crates/core/src/runtime/helper_failures.rs` 统一注册，不写 stderr；panic hook 内只能用 `core_events::record_without_waiting`（防死锁与二次 panic）。
- 删除不再使用的事件前，**必须同时检索 `Lithe-IDEA/desktop/`** 确认桌面端也无调用点。

## 六、公共插件 API 与四语 SDK 同步交付

凡涉及 `shared/plugins/` 或公共插件能力扩展，严格执行 `shared/plugins/guides/plugin-api-pr-guide.zh-CN.md`：

1. **先复用后扩展**：先查 `shared/plugins/reference/api-catalog.md`，优先复用 API-01–45 并在所属领域兼容扩展；不得自编 `API-46` 等新编号。
2. **禁升版红线**：插件、LSP、构建工具特有需求严禁提升 `pluginAPIVersion`、`schemaVersion`、`requires.<能力>`、进程协议或文档格式版本；可选字段须写清省略时的缺省行为、未知字段拒绝规则与旧宿主降级/拒绝策略；已有 `1`/`2` 版本保持原样不回退。
3. **错误码全契约查重**：复用已有语义码，新增自定义码或 JSON-RPC 编号前扫描全部插件协议与四个 SDK，确保不冲突、不改旧含义、不占标准 JSON-RPC 保留码。
4. **日志可定位且脱敏**：确保能回答操作、阶段、稳定原因、结果与关联 `op`；新增日志回调在所有生产构造处接真实现。
5. **同 PR 同步公开资料与四语 SDK**：
   - 同步 `contract/v1/`（README、schema、fixture）、受影响 `guides/` 与 `reference/`、`api-catalog.md`、`capabilities-and-versions.md`（如适用）与 `protocol-changelog.md`。
   - PR 正文按 API-01–45 升序列出新增/修改宿主方法与通知表。
   - **Rust、Go、Node、Java 四个官方 SDK 必须同 PR 补齐**（接口、通知、错误映射、日志上下文与单测/类型检查）；新增 example 可后补，但既有 `sdk-e2e.mjs` 必须跑通。

## 七、修复缺陷与无用代码处理

- **修复缺陷**：先复现并定位根因（查 `git log -S` / `git blame` 防破坏历史修复）→ 先写修前失败、修后通过的最小回归测试 → 检查全部调用方（含跨平台与桌面端）→ 只改必要代码不夹带大范围重构。
- **无用代码**：本次改动造成失去生产调用的代码**当次删除**；发现的既有技术债不在本次 PR 顺手大改，在 PR 中记录并按目标仓库规则跟进建单。

## 八、按改动选择本地验证（与 CI 对齐）

迭代先跑最小受影响 crate，转 ready 前跑齐对应行全部检查；未执行的平台检查在 PR 中如实说明。

| 改动范围 | 本地必跑命令 |
| --- | --- |
| 仅改文档 / `AGENTS.md` / Skill（未动 `rust/` 与 `shared/plugins/`） | `node scripts/rust-core/affected-crates.mjs`（确认无受影响 crate）；涉及 `shared/plugins/` 文本另跑 `node shared/plugins/scripts/verify-docs.mjs` |
| 修改 `scripts/rust-core/` | `node --test scripts/rust-core/*.test.mjs`、`node scripts/rust-core/verify-platform-tests.mjs` |
| 修改 `rust/crates/` 或 `rust/contracts/` / `rust/fixtures/` | 1) `node scripts/rust-core/affected-crates.mjs`<br>2) `node scripts/rust-core/verify-platform-tests.mjs`<br>3) `cargo fmt --manifest-path rust/Cargo.toml --all -- --check`<br>4) `scripts/rust-core/verify-rust-core-comments.sh <受影响crate目录...>`<br>5) `cargo clippy --locked --manifest-path rust/Cargo.toml <受影响-p...> --all-targets --all-features -- -D warnings`<br>6) Windows 交叉 clippy：`LIBSQLITE3_SYS_USE_PKG_CONFIG=1 ZSTD_SYS_USE_PKG_CONFIG=1 PKG_CONFIG_ALLOW_CROSS=1 cargo clippy --locked --manifest-path rust/Cargo.toml <受影响-p...> --all-targets --target x86_64-pc-windows-msvc -- -D warnings`<br>7) `cargo test --locked --manifest-path rust/Cargo.toml <affected-crates给出的测试参数>` |
| 修改 `rust/logging/` 或 `scripts/logging/` | `node scripts/logging/generate-log-events.mjs --check` + 受影响 crate 测试（并在桌面端跑 `TestEveryLoggedEventIsAcceptedByTheKernel`） |
| 修改 `shared/plugins/` 契约、指南或参考 | `node --test shared/plugins/scripts/*.test.mjs`、`node shared/plugins/scripts/verify-docs.mjs` |
| 修改四语官方 SDK 或插件协议 | 上行文档检查 + 各 SDK 单测：<br>- Node：`node --test shared/plugins/sdk/node/test/*.test.mjs` 与 `npm run --prefix shared/plugins/sdk/node test:types`<br>- Java：`mvn -B -ntp -f shared/plugins/sdk/java/pom.xml verify`<br>- Rust：`cargo +1.87 test --locked --manifest-path shared/plugins/sdk/rust/Cargo.toml`、`cargo fmt/clippy --manifest-path shared/plugins/sdk/rust/Cargo.toml`<br>- Go：`go -C shared/plugins/sdk/go test -race ./...`、`go -C shared/plugins/sdk/go vet ./...`、`gofmt -l shared/plugins/sdk/go`<br>- 端到端：`node shared/plugins/scripts/sdk-e2e.mjs` |
