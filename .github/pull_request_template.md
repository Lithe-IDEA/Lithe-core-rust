<!--
提交前请读完这段注释，它不会显示在最终页面里。

1. 先写关联 Issue，再选 PR 类型，标题格式：`类型(范围): 摘要`（如 `feat(plugins): …`、`fix(git): …`、`docs(agents): …`）。
2. 每个检查项按实际勾选 `[x]` 或改写为 `[N/A]：原因`；整组不适用时保留小节标题，写一行 `N/A：原因`。
3. 默认以 Draft 提交（`gh pr create --draft --body-file`），Draft 仅跑 Linux CI；本地验证通过后再 `gh pr ready` 触发声明主机的 macOS / Windows 测试。
4. 详细规则见 `AGENTS.md`、`CONTRIBUTING.md`、`.agents/skills/develop-core/SKILL.md` 及 `shared/plugins/guides/plugin-api-pr-guide.zh-CN.md`。
-->

## 关联 Issue / Linked issue

- Refs / Closes #（无则写“无”）

## PR 类型 / Type

- [ ] feat：新能力、新命令、插件 API 扩展或性能改进
- [ ] fix：缺陷修复、稳定性修复或不改行为的重构
- [ ] docs：文档、规范、Skill、契约说明或 PR 模板（无运行行为变化）

## 改动说明 / What changes

### 背景 / Why

-

### 改动 / Changes

-

### 不在本 PR 范围内 / Out of scope

- 无

---

## 范围检查 / Scope checks

### 平台差异与测试放置 / Platform & test placement

<!-- 触发：修改 `rust/crates/` 代码或测试。规则见 `CONTRIBUTING.md`。 -->

- [ ] 可数据化的平台规则放在 `lithe-platform`（`Platform { Unix, Windows }`），两侧平台均有测试
- [ ] 依赖真实 OS 行为的测试放在 `lithe-platform-tests`，未在其他 crate 新增只在 Windows / macOS 编译的测试，也未用 `cfg!` 按系统切换预期结果
- [ ] 已运行 `node scripts/rust-core/verify-platform-tests.mjs` 与 `node scripts/rust-core/affected-crates.mjs`

### 注释、安全与统一日志 / Comments, safety & structured logging

<!-- 触发：修改 `rust/crates/` 或 `rust/logging/`。 -->

- [ ] 第一方 Rust 注释为英文，模块有 `//!`，导出项有 `///`，`unsafe` 有 `# Safety`，已运行 `scripts/rust-core/verify-rust-core-comments.sh`
- [ ] 涉及日志目录改动时，仅改 `rust/logging/events/<root>.json` 并运行 `node scripts/logging/generate-log-events.mjs --check`（未手改 `catalog_generated.rs`）
- [ ] 日志不含源码、凭据、环境变量值、原始命令 stdout 或未脱敏路径；删事件前已确认桌面端 `Lithe-IDEA/desktop/` 零调用

### 插件契约、错误码与四语 SDK / Plugin contract, errors & 4 SDKs

<!-- 触发：修改 `shared/plugins/`、`rust/crates/plugin-*` 或新增/修改公共插件 API。完整提纲见 `shared/plugins/guides/plugin-api-pr-guide.zh-CN.md` 第 10 节。 -->

- [ ] 已先查 `api-catalog.md` 复用 API-01–45；未因工具特有需求提升任何系统 API / 能力 / 协议版本；省略可选字段保持原行为
- [ ] 新增/复用错误码与 JSON-RPC 编号已做全插件契约查重，无冲突且未改旧含义
- [ ] 已同步更新契约 README、schema、fixture、`api-catalog.md`、`capabilities-and-versions.md`（如适用）与 `protocol-changelog.md`
- [ ] 已在同一个 PR 同步 **Rust / Go / Node / Java** 四个官方 SDK 的类型、调用/处理、错误与日志支持（example 可后补）
- [ ] 新增或修改宿主方法 / 通知的，已在下表逐项列出（按 API-01–45 升序，无对应编号写 `—`）：

| 原计划编号 | 方法 | 用途 |
| --- | --- | --- |
|  |  |  |

### 跨仓与兼容性 / Cross-repo & compatibility

<!-- 触发：改动 C ABI、JSON envelope、共享 `rust/fixtures/` 或宿主能力。 -->

- [ ] 对具体插件零依赖（只用合成 ID 与契约 fixture）
- [ ] 已说明关联桌面端 PR / 消费方影响（如 `PINNED_CORE_REVISION` 升级、旧宿主降级/拒绝行为）：

---

## 验证 / Verification

| 命令 | 结果 |
| --- | --- |
|  |  |

**未能执行的检查和原因：**（例如本地无 Windows 主机时标明已跑 Windows 交叉 clippy，真机测试待 ready 后由 Windows CI 覆盖）

## 提交前确认 / Final checks

- [ ] 分支从最新 `origin/main` 创建，无无关改动，未提交 `.artifacts/`、`target/` 等产物
- [ ] 以 Draft 提交，本地验证通过后再 `gh pr ready`
- [ ] 本次测试启动的子进程与临时服务已全部关闭，无残留
