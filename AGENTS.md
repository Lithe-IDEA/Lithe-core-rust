# Lithe Rust Core Agent 入口

本文件是 `Lithe-core-rust` 仓库的总入口：只保留开工速览、Skill 路由、协作底线与按需指针；编码与验证细则见 `.agents/skills/develop-core/SKILL.md`，不在此复制会漂移的长段规范。

## 开工 10 秒速览

- **四条硬红线**：
  1. **平台差异数据化**：路径比较、保留名、斜杠、权限位、参数转义等规则放 `lithe-platform`（`Platform { Unix, Windows }`）；真实 OS 行为测试放 `lithe-platform-tests`，不得在其他 crate 写只在 Windows / macOS 编译的测试（详见 `CONTRIBUTING.md`）。
  2. **英文注释与 Rustdoc 门禁**：`rust/crates/` 第一方代码写英文注释、模块首行 `//!`、导出项 `///`、`unsafe` 补 `# Safety`，通过 `scripts/rust-core/verify-rust-core-comments.sh`。
  3. **零具体插件依赖**：Core 与契约测试只用合成插件 ID（如 `dev.lithe.test.*`）和 `shared/plugins/contract/v1/fixtures/`，不依赖任何真实插件包或按工具名硬编码分支。
  4. **插件 API 复用与同步交付**：新增/修改公共插件 API 先查 API-01–45 复用，工具特有需求**严禁提升任何系统 API / 能力 / 协议版本**；变更必须同 PR 同步契约、schema、fixture、统一日志、全契约无冲突错误码、协议更新记录、API 总表及 **Rust / Go / Node / Java 四语官方 SDK**（example 可后补，详见 `shared/plugins/guides/plugin-api-pr-guide.zh-CN.md`）。
- **高频本地命令**：
  - 受影响 crate 与平台测试放置：`node scripts/rust-core/affected-crates.mjs`、`node scripts/rust-core/verify-platform-tests.mjs`
  - 格式、注释、日志目录与文档：`cargo fmt --manifest-path rust/Cargo.toml --all -- --check`、`scripts/rust-core/verify-rust-core-comments.sh [crate目录...]`、`node scripts/logging/generate-log-events.mjs --check`、`node shared/plugins/scripts/verify-docs.mjs`
  - 跨平台 Windows clippy（无 Windows 机器时必跑）：`LIBSQLITE3_SYS_USE_PKG_CONFIG=1 ZSTD_SYS_USE_PKG_CONFIG=1 PKG_CONFIG_ALLOW_CROSS=1 cargo clippy --locked --manifest-path rust/Cargo.toml --workspace --all-targets --target x86_64-pc-windows-msvc -- -D warnings`
  - 四语 SDK 端到端：`node shared/plugins/scripts/sdk-e2e.mjs`
- **跨仓提醒**：桌面端 Viva（Go）客户端与长期架构决策笔记（`.agents/notes/`）在 [1lck/Lithe-IDEA](https://github.com/1lck/Lithe-IDEA)。Core 合入后由桌面端升级 `scripts/desktop/build-desktop-core.sh` 的 `PINNED_CORE_REVISION` 消费；本地联调可在桌面端传 `LITHE_CORE_RUST_DIR=<本仓库检出路径>`。

## 按任务加载 Skill

| 场景 | 先加载 |
| --- | --- |
| 任何 Core 编码、修复、重构、平台测试、日志目录或插件契约/SDK 改动 | `.agents/skills/develop-core/SKILL.md` |
| Core 代码审查、PR 评审或提交前自检 | `.agents/skills/core-code-review/SKILL.md` |

## 开发与协作

1. **选检出与编译缓存**：从最新 `origin/main` 切分支；主检出空闲就原地切分支，被占用优先复用空闲已有工作树，最后才在 `.claude/worktrees/` 新建并复制缓存（macOS 用 `cp -cR <源>/rust/target <新>/rust/`，首次编译前运行 `cargo clean --manifest-path rust/Cargo.toml --workspace`）。禁止将 `CARGO_TARGET_DIR` 指向临时目录，禁止 `git worktree remove --force`。
2. **工具链固定**：遵循仓库根目录 `rust-toolchain.toml`（经 rustup 使用固定版本）；Rust 插件 SDK（`shared/plugins/sdk/rust`）额外保持最低支持 `rust-version = "1.87"`。
3. **PR 模板与 Draft 习惯**：`gh pr create --draft --body-file` 不会自动套模板，提交前先读 `.github/pull_request_template.md` 逐项填写。默认提 Draft PR（CI 仅跑 Linux）；本地验证通过再 `gh pr ready` 触发已声明主机的 macOS / Windows 测试，ready 后把修改攒在一起再 push。
4. **GitHub 与进程清理**：优先使用 `gh` CLI；本次测试或调试启动的任何子进程与临时服务必须在结束前全部关闭并确认无残留。

## 按领域按需查阅（不预读）

| 改动涉及 | 必读唯一真源 |
| --- | --- |
| 平台差异写法、平台测试放置、`[package.metadata.lithe-ci]` 与 CI 选包 | [CONTRIBUTING.md](CONTRIBUTING.md) |
| 仓库目录结构与常用命令 | [README.md](README.md) |
| 插件开发总览、四语 SDK 单测与端到端命令 | [shared/plugins/README.md](shared/plugins/README.md) |
| 公共插件 API 扩展、禁升版规则、日志定位、错误码查重与四语 SDK 交付 | [shared/plugins/guides/plugin-api-pr-guide.zh-CN.md](shared/plugins/guides/plugin-api-pr-guide.zh-CN.md) |
| 插件契约字段、校验规则、权限与错误码（规范英文版） | [shared/plugins/contract/v1/README.md](shared/plugins/contract/v1/README.md) |
| 插件 API 总表、能力版本对照与协议更新记录 | [shared/plugins/reference/api-catalog.md](shared/plugins/reference/api-catalog.md)、[capabilities-and-versions.md](shared/plugins/reference/capabilities-and-versions.md)、[protocol-changelog.md](shared/plugins/reference/protocol-changelog.md) |
| Core 应用边界与命令契约 | [rust/contracts/application-boundary.md](rust/contracts/application-boundary.md)、[rust/contracts/rust-core-api.md](rust/contracts/rust-core-api.md) |
| 结构化日志 v2 事件目录、通道、脱敏与生成器 | [rust/logging/README.md](rust/logging/README.md) |
| CI 选包、平台测试放置与注释门禁脚本 | [scripts/rust-core/README.md](scripts/rust-core/README.md) |
