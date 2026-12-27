---
name: core-code-review
description: 面向 Lithe-core-rust 的高信号轻量代码审查 Skill（适用于审查 GitHub PR、当前分支或指定 diff）。通过 6 个机械化审查抓手系统捞出协议/四语 SDK 漏接线、跨平台 cfg 与测试放置违规、兼容与边界回归、并发/锁/生命周期缺陷、测试假绿与合并阻塞。用户明确要求 review、代码审查、提交前自检、审查 PR 或输入 $core-code-review 时触发；单独实现功能、修复 Bug 或只跑测试时不触发。
---

# Lithe Core 代码审查（高信号轻量版）

这是 `Lithe-core-rust` 提交前自审与 PR 审查使用的 Skill。目标：**用 6 个固定机械动作系统覆盖“写错了”和“漏改了”两类问题**，不靠预读冗长文档稀释注意力，不把算力耗在套话上。

## 触发边界

- 触发：用户要求 review / 代码审查 / 提交前自检 / 审查 PR 或 diff，或输入 `$core-code-review`；同时要求实现和审查时，先实现再对最终变更执行本 Skill。
- 不触发：单独实现功能、修复 Bug、解释代码、跑测试或只要求提交代码 / 创建 PR。

## 铁律

- **严格只读、零残留、不碰工作区**：不改仓库文件、不提交、不切分支、不建临时 worktree。拉取 PR head 统一用 `git fetch origin pull/<n>/head && PR_HEAD=$(git rev-parse FETCH_HEAD)` 获取提交 SHA，**严禁创建本地分支或 `refs/review/*`、`refs/tmp-*` 等持久化引用**；若写出过 `/tmp/*` 临时文件或复现目录，审查结束前必须 `rm -rf` 清理。
- **严禁误读过期工作区**：当本地工作区 `HEAD` 与目标 `<head>` 不一致或存在未提交改动时，**严禁直接读工作区源码或对工作区跑脚本**，所有源码阅读与检索一律通过 `git show <head>:<path>`、`git diff`、`git grep ... <head>` 与 `git merge-tree` 完成。
- **不预读大文档**：不要在看 diff 前通读全部契约或指南；仅在 diff 触及对应领域时按需查阅 `CONTRIBUTING.md`、`rust/logging/README.md`、`shared/plugins/guides/plugin-api-pr-guide.zh-CN.md` 或 `shared/plugins/contract/v1/README.md`。
- **事实精准**：所有行号、提交数、符号名、错误码编号与命令输出必须来自刚执行的命令，绝不凭印象估算。
- **高信号原则**：只报置信度 ≥ 80%、能写清**实际影响 + 触发与复现 + 可行修复方向**的问题；不凑数，不报纯风格偏好；非本次引入且未被恶化的存量问题不要求本次顺手重构。

---

## 第一步：目标分支与 CI 现场取证（30 秒先拿铁事实）

1. **确定精确范围**（用户指定范围 > 当前分支相对 `origin/main` > 当前未合并提交与工作区改动）：
   - `git merge-base <head> origin/main`、`git rev-list --count <merge-base>..origin/main`、`git diff --stat <merge-base>..<head>`。
2. **合入冲突 & 同目录撞车**（落后 `origin/main` 时必跑）：
   - `git merge-tree --write-tree --name-only <head> origin/main`（零副作用冲突检查）。
   - `git log --oneline <merge-base>..origin/main -- <本次改动的 crate / 目录>`（检查 `origin/main` 近期是否已合入同类修复或等价 helper）。
3. **PR 元数据与 CI 归因**（审查 GitHub PR 时必跑）：
   - `gh pr view <n> --repo Lithe-IDEA/Lithe-core-rust --json title,state,isDraft,mergeable,mergeStateStatus,baseRefOid,headRefOid,body`
   - `gh pr checks <n> --repo Lithe-IDEA/Lithe-core-rust`；有失败 job 先用 `gh run view <id> --repo Lithe-IDEA/Lithe-core-rust --log-failed` 定位真实失败项，不反复拉全量 `--log`。
   - 若失败用例与本 PR 无关且分支落后 `main`，确认 `origin/main` 是否已修后点到为止，不深挖无关存量用例。

---

## 第二步：6 把抓手深挖真问题（占 65% 精力，每把抓手都过一遍）

### 抓手 1：同类特性、四语 SDK 与公开资料全仓对照（专抓“漏接线”）
只要变更**新增或修改了 Core 命令、插件能力、宿主方法/通知、错误码、权限、日志事件或契约字段**：
- 挑 1 个仓库里**已存在的同级特性**跑 `git grep <peer> <head>`，列出它登记过的所有位置：
  - `rust/crates/core` / `plugin-model` / `plugin-rpc` / `plugin-manifest` / `diagnostics`
  - `rust/contracts/`、`rust/fixtures/`、`rust/logging/events/` + `catalog_generated.rs`
  - `shared/plugins/contract/v1/`（README、schema、fixtures）
  - `shared/plugins/reference/`（`api-catalog.md`、`capabilities-and-versions.md`、`protocol-changelog.md`、功能页）
  - **四个官方 SDK**：`shared/plugins/sdk/{rust,go,node,java}`（接口、类型、通知、错误码、日志上下文、测试）
- 逐项核对本次改动是否漏改任何一处（特别警惕只补了一个插件所用语言 SDK、漏改 `protocol-changelog.md` 或 `api-catalog.md`）。

### 抓手 2：跨平台 `Platform` vs `cfg` 与测试放置审计（专抓 Windows / macOS 隐雷）
- 查新增/修改的路径、权限、进程、转义逻辑：能否数据化为 `lithe-platform` 的 `Platform { Unix, Windows }`，却错误写成了 `#[cfg(...)]` 分叉？
- 查新增/修改的测试：是否在其他 crate 写了 `#[cfg(windows)]` / `#[cfg(target_os = "macos")]`（应放 `lithe-platform-tests`），或用 `cfg!` 按系统切换预期断言，或导致在所属 crate 的所有 CI 主机上都不会运行？
- 查 `#[cfg(windows)]` 代码与依赖条件编译：在 `x86_64-pc-windows-msvc` 目标下是否存在未导入符号、类型宽度差异（如 `u32` vs `usize` / `RawHandle`）或未使用变量告警？

### 抓手 3：协议兼容、版本演进与替换等价性反证（专抓破坏性回归）
- **插件契约与版本**：是否因工具特有需求偷偷提升了能力/协议版本？省略新增可选字段时是否 100% 保持原有默认值与行为？未知字段是否仍严格拒绝（未为“兼容”擅自放宽 schema/解码）？
- **错误码唯一性**：新增自定义错误码或 JSON-RPC 业务编号，在 `shared/plugins/` 与 `rust/crates/` 全仓检索是否撞号、是否占用标准 JSON-RPC 保留码、是否改变了已有编号语义？
- **替换旧路径**：凡把旧解析/旧命令/旧执行链换为新实现，追查边界输入：空值、非 UTF-8 路径或输出、符号链接、超长 payload/限额、detached HEAD/子模块/特殊 remote、取消与超时、部分失败。拿不准的边界可在 `/tmp` 跑最小对照实验（跑完 `rm -rf`）。

### 抓手 4：并发、锁、资源生命周期与 Panic / 日志安全（专抓死锁、泄漏与脱敏漏网）
- **锁与重入**：持有 `Mutex`/`RwLock` 期间是否执行阻塞 I/O、子进程等待、外部回调或可能重入同一锁（尤其是 `diagnostics` 队列与唤醒回调）？
- **清理与 Drop**：子进程、管道、临时文件、会话表项在提前返回、超时、取消和 `Drop` 路径上是否都会释放，是否存在“先查存活 → 写表 → 再注册清理”的竞态泄漏窗口？
- **`unsafe` 边界**：每处新增/修改的 `unsafe` 核对 `# Safety` 前提是否真的被所有调用方满足（特别关注 C ABI 指针生命周期、空指针、对齐、UTF-8 假定与跨 FFI unwind 禁止）。
- **日志隐私与 panic hook**：日志字段是否把源码、文件内容、环境变量值、凭据、命令 stdout 或未脱敏绝对路径塞进 `text`/`error`/模板？panic hook 路径是否坚持非阻塞 `record_without_waiting`？

### 抓手 5：PR 自述 vs 测试覆盖真伪对账（专抓“全绿但核心坏掉”）
- 把 PR 描述声称覆盖的场景、四个新旧兼容组合、以及四语 SDK 覆盖逐条核对实际测试代码，查是否有“描述写了、代码没测”的缺口。
- 查假绿写法：`std::thread::sleep` 赌时序、无界 `.recv()`、`#[ignore]` / `cfg_attr(..., ignore)`、测试绕过真实 JSON-RPC/manifest 解码与权限校验、或只测 happy path 不测拒绝/错误码/超时/取消路径。
- 宣称某分支“未测”前通读完整测试函数，避免漏看后半段断言导致误报。

### 抓手 6：修复建议可行性自检
写每条 Finding 的“修复方向”前，核对建议的 crate 归属（不引入 workspace 循环依赖）、feature flag、C ABI 兼容、以及四语 SDK 的最低工具链限制（Rust 1.87、Java 8、Node 20.3、Go `go.mod` 版本），绝不给出编译不过或违反依赖方向的建议。

---

## 第三步：Core 仓库硬红线（只查本次 diff 触及的项）

| 维度 | 检查标准 | 最小取证 |
| --- | --- | --- |
| **合并与 CI** | 不得带冲突合入、不得重复实现 `origin/main` 已有修复、必过 CI（`Rust Core gate` / `Plugin SDKs`）不得红灯 | 第一步 `merge-tree` / `git log` / `gh pr checks` |
| **零具体插件依赖** | Core 与契约测试不得引用真实插件 ID、插件包或按工具名硬编码分支，违者 **P1 阻塞** | 扫 diff 与 `git grep` |
| **平台与测试放置** | 符合 `CONTRIBUTING.md` 放置规则；工作区在目标 head 时跑 `node scripts/rust-core/verify-platform-tests.mjs` | 实际运行或逐行审计并标明未运行 |
| **注释与 Rustdoc** | 第一方代码英文注释、模块 `//!`、导出 `///`、`unsafe` `# Safety` | 核对 diff 或在目标 head 跑 `verify-rust-core-comments.sh` |
| **日志目录与脱敏** | 仅改 `rust/logging/events/*.json` 并重新生成 `catalog_generated.rs`；无敏感数据泄漏；删事件不破坏桌面端调用 | 核对 diff 或跑 `generate-log-events.mjs --check` |
| **插件 API 与四语 SDK** | 遵循禁升版规则、错误码无冲突、契约/schema/fixture/文档/四语 SDK 同步更新 | 核对 diff、对照 `api-catalog.md` / `protocol-changelog.md` / `verify-docs.mjs` |
| **跨仓破坏性变更** | 修改 C ABI、JSON 字段或共享 fixture 时同步说明并确认桌面端消费影响 | 查 `rust/crates/core/` 与 `rust/fixtures/` 改动 |

---

## 第四步：交叉核验外部评论（仅限已有评审意见的 GitHub PR）

在**独立完成第二、三步之后**，拉取已有评论交叉查漏：
- `gh api repos/Lithe-IDEA/Lithe-core-rust/pulls/<n>/comments --jq '.[] | {user: .user.login, path, line, body}'`
- 每条外部评论必须回源码亲自复核，绝不照抄；准备写“不成立”前按对方前置条件走一遍，窄边界差异记为“窄边界 / 影响有限（非阻塞）”。

---

## 严重度与结论规则

- **P0**：安全漏洞、凭据/隐私泄漏、UB / FFI 内存安全事故、数据破坏。
- **P1**：核心协议或行为回归、破坏性契约/C ABI 变更、零具体插件依赖违例、私自提升系统 API 版本、死锁或关键资源泄漏、四语 SDK 漏交付。
- **P2**：可复现但影响有限的缺陷、跨平台测试放置违规、错误码/文档/更新记录漏同步、核心路径缺测或测试假绿。
- **P3**：明确的清理、注释完善、边界测试加固（非阻塞）。
- **阻塞 / 合并门禁**：与 `origin/main` 冲突或必过 CI 失败。

结论严格对应：
- `⛔ 阻塞合并`：存在 **P0 / P1** 或**合并门禁阻塞**。
- `⚠️ 建议修改`：无阻塞项，仅有 **P2 / P3**。
- `✅ 可合并`：无实质问题。
- `❓ 信息不足`：范围、调用链或契约前提无法核对时。

---

## 输出格式（简体中文，紧凑直给）

```markdown
## Lithe Core Review

**结论：** ✅ 可合并 / ⚠️ 建议修改 / ⛔ 阻塞合并 / ❓ 信息不足 — 一句写清核心原因
**范围：** `origin/main (<sha>) ← <branch> (<sha>)` · <N> commits，merge-base `<sha>`（落后 main <M> commits；冲突：<无 / 文件列表>；CI：<状态>）

### Findings

1. **[阻塞 / 合并门禁 | P0–P3 / 本次引入或本次加剧] 简短直接的问题标题**
   `相对路径:精确行号`
   - 影响：
   - 触发与复现：
   - 修复方向：

（无实质问题时写“未发现需要阻塞合并的问题。”）

### 关键核验（逐项一句，证明未跳步）

- 同类特性与四语 SDK 对照：
- 跨平台 `Platform` / `cfg` 与测试放置：
- 协议兼容、错误码与边界等价性：
- 并发、锁、生命周期与 `unsafe` / 日志隐私：
- 测试真实性对账与受影响 crate 门禁：（区分“实际运行”与“未运行及原因”）

### 已核验无问题 / 外部评论复核（无则省略）

- 仅列有争议点或外部评论的源码复核结论。
```
