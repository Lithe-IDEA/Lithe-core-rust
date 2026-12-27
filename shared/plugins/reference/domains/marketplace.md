# 插件市场 / Marketplace

[中文](#中文) · [English](#english)

## 中文

插件市场是一份 JSON 索引，列出插件和各版本的发布压缩包。宿主负责获取、缓存和下载；索引是否有效、某个版本在当前平台能不能装、安装审查里列出哪些权限和程序，都由 Rust Core 的 `plugins.marketplace.*` 命令决定，所以各个宿主看到同样的目录和同样的审查。

| 项目 | 内容 |
| --- | --- |
| 索引格式 | [`plugin-index.schema.json`](../../contract/v1/plugin-index.schema.json)，`schemaVersion` 为 `0`，根对象只有 `schemaVersion` 和 `plugins` |
| 社区索引文件名 | 仓库根目录的 `lithe-plugin-index.json` |
| Core 命令 | `plugins.marketplace.resolveSource`、`plugins.marketplace.validateIndex`、`plugins.marketplace.installReview` |
| 能力 | 没有单独的能力；版本能不能装按 `pluginAPIVersion` 和 `requires` 判断，见[能力与协议版本](../capabilities-and-versions.md) |
| API 编号 | 不在 API-01–45 内（安装和打包层面的契约），见 [API 总表](../api-catalog.md) |
| 信任 | 见[包信任](package-trust.md)；社区包使用 `vendor.signatureRequirement: "none"` |
| Lithe 桌面端 | 把自己声明的能力作为 `hostCapabilities` 传给 `validateIndex` 和 `installReview`，见[宿主现状](#宿主现状) |
| 官方 SDK | 与 SDK 无关 |

### 索引与可用性规则

| 规则 | 内容 |
| --- | --- |
| 索引 `schemaVersion` | 必须是 `0`；其他值整份拒绝（`plugin.index.schemaUnsupported`） |
| 条目 `pluginAPIVersion` | 必填；`0` 才可能可用，其他值只让该版本不可用（`plugin.index.apiUnsupported`），不让索引无效 |
| 条目 `requires` | 必填，至少一项，内容等于包清单的 `requires`；契约不认识的能力 ID 或版本允许出现，但该版本永远不可用。这样宿主不用下载就知道自己能不能运行它 |
| 宿主能力表 | `validateIndex` 只提供宿主和这版 Core 都支持 `requires` 里每一项的版本；没有 `hostCapabilities` 时不提供任何版本。不使用构建系统的插件因此仍会提供给不能运行构建系统的宿主 |
| 平台标识 | 已知的是 `darwin-arm64`、`darwin-x64`、`windows-arm64`、`windows-x64`；其他格式正确的标识可以出现，只是不会匹配 |

### 来源

| 来源 | 地址 | 规则 |
| --- | --- | --- |
| 官方 | Lithe 仓库的 `Plugins/marketplace/index.json` | 应用内带一份只读副本供离线使用；刷新时从 `https://raw.githubusercontent.com/Lithe-IDEA/Lithe-IDEA/HEAD/Plugins/marketplace/index.json` 获取 |
| Lithe Store | [Lithe-IDEA/Lithe-store](https://github.com/Lithe-IDEA/Lithe-store) 的 `lithe-plugin-index.json` | 预置的社区来源，各方面都按第三方处理（社区信任、拒绝 `dev.lithe` ID）；默认启用，可以删除，删除后宿主记住，不会再加回来 |
| 第三方 | 用户添加 | `resolveSource` 把用户粘贴的内容变成要获取的索引地址，见下表 |

| 用户输入 | 结果 |
| --- | --- |
| https 索引地址 | 原样使用，去掉 `#` 片段 |
| `https://github.com/<owner>/<repo>` | 默认分支（`HEAD`）根目录的 `lithe-plugin-index.json` |
| `…/blob/<ref>/<path>` | 对应的 raw 文件 |
| http、带账号密码的地址、其他 GitHub 页面 | `plugin.source.invalid` |

raw.githubusercontent.com 会把分支地址缓存几分钟，刚合入的索引可能还是旧的。索引托管在 GitHub 上且地址不带查询参数时，`resolveSource` 还返回 `revision: { repository: { owner, name }, ref }`，也就是地址跟随的分支或标签：`HEAD`、路径的第一段，或者 `refs/heads/<name>`、`refs/tags/<name>`。其他来源和已经指向完整提交的地址，`revision` 为 null。宿主可以用 GitHub 的 `latestCommit` 操作查到这个 ref 当前的提交，再带上 `commit`（完整的 SHA-1 或 SHA-256，否则返回 `plugin.source.commitInvalid`）调用一次 `resolveSource`，结果多出 `pinned: { commit, indexURL, recommendationsURL }`，即同一批文件在这个提交上的地址；无法固定时为 null。宿主下载固定地址，查询或下载失败时退回原地址。`indexURL` 始终是来源的身份，宿主记录和比较的都是它，不是固定地址。分支名含 `/` 时，只有写成 `refs/heads/<name>` 才能固定。

获取到的索引缓存在平台缓存或 Application Support，不写进安装目录。

#### 未审核列表

来源可以在索引旁边再放一份 `lithe-plugin-unreviewed.json`，格式与索引相同，列出自动收集、没有人审核过的插件；索引本身仍然只列维护者审核过的插件。Lithe Store 收集带 GitHub topic `lithe-idea` 的仓库。没有这个文件就表示没有未审核插件。

| 项目 | 规则 |
| --- | --- |
| 地址 | `resolveSource` 返回 `unreviewedURL`，`pinned` 里也有；索引地址带查询参数时为空字符串 |
| 合并 | 宿主把解析后的文件作为 `unreviewed` 传给 `validateIndex`，这些插件排在索引自己的插件之后，带 `unreviewed: true` |
| 与索引重复的 ID | 始终归索引，即使索引里的那个条目被拒绝；未审核的条目返回 `plugin.index.duplicate` |
| ID 命名空间 | 必须是 `io.github.<仓库所有者小写>.<名称>`，否则返回 `plugin.index.ownerNamespace`，所以不能冒用别人的 ID；`dev.lithe` ID 一律拒绝 |
| 列表损坏 | 只记入 `rejected`，不影响索引 |
| 宿主义务 | 在列表、详情和安装确认里标明未审核；已安装插件的来源记录 `unreviewedURL` 而不是 `indexURL`；没有用户操作不更新；不参与工作区推荐 |

这份列表里的校验和只证明下载的包就是收集时的那一个，不代表有人看过它。

#### 依赖列表

来源可以在索引旁边再放一份 `lithe-plugin-dependencies.json`（[`plugin-dependency-index.schema.json`](../../contract/v1/plugin-dependency-index.schema.json)），写明插件最新版本依赖哪些插件，宿主在安装前就能告诉用户。索引没有这个字段，因为已发布的宿主会拒绝带有不认识字段的条目。

| 项目 | 规则 |
| --- | --- |
| 内容 | `{schemaVersion: 0, plugins: [{id, version, dependencies: [{id, name}]}]}`；`version` 是读取依赖的那个版本；`dependencies` 等于包清单里 `pluginExtensions.extensions[].provider`，同一个插件只写一次，最多 32 个 |
| 地址 | `resolveSource` 返回 `dependenciesURL`，`pinned` 里也有；索引地址带查询参数时为空字符串 |
| 合并 | 宿主把解析后的文件作为 `dependencies` 传给 `validateIndex`，每个插件带 `dependencies`；没有这个文件或没有写到的插件为空数组 |
| 列表或条目损坏 | 只记入 `rejected`，不影响索引 |
| 用途 | 只用于安装前告诉用户；装好以后依赖什么、缺什么，由包清单决定，见[扩展点](../../contract/v1/README.md#extension-points) |

### 索引条目

| 字段 | 规则 |
| --- | --- |
| `id` | 插件 ID，必须等于包里 `plugin.json` 的 `id` |
| `name`、`author`、`description`、`license` | 展示信息，不能为空 |
| `localizedDescriptions` | 可选，`description` 的翻译，键是语言标签（如 `zh-Hans`）；宿主按界面语言选，找不到时用 `description` |
| `repository` | `https://github.com/<owner>/<repo>`，拥有该插件的发布和问题跟踪 |
| `homepage` | 可选，https 地址 |
| `tags` | 可选，单个词，Core 转小写并排序 |
| `icon` | 可选，同一仓库在 `raw.githubusercontent.com` 上的文件 |
| `versions[]` | `version`、`pluginAPIVersion`、`requires`、`releaseDate`（`YYYY-MM-DD`）、`downloads[]` |
| `downloads[]` | `platforms`（如 `darwin-arm64`、`windows-x64`）、`downloadURL`、压缩包的小写十六进制 `sha256`；一个版本里每个平台最多出现在一个下载项 |

`downloadURL` 必须是条目自己仓库的 GitHub Release `.zip` 资源（`https://github.com/<owner>/<repo>/releases/download/<tag>/<asset>.zip`，owner 和仓库名不区分大小写），索引不能把插件指向别的项目的发布。

#### 一个仓库发布多个插件

发布标签写成 `<前缀><版本号>`：只有一个插件的仓库用 `v1.2.0`，同一个仓库里的多个插件各用自己的前缀，例如 `codex-v0.1.0`、`claude-code-v0.1.0`。前缀不能以数字或 `.` 结尾，这样每个标签最多拆出一种前缀和版本号，不同前缀的插件不会认领彼此的发布。

索引没有前缀字段（旧宿主会拒绝不认识的字段），Core 从下载地址推出前缀：每个下载地址的 `<tag>` 都拆成同一个前缀加上列出它的那个版本号时，条目输出 `releaseTagPrefix`；混用写法、标签和版本号对不上或标签经过百分号编码时为 null。宿主读取插件的更新日志时把它当作 GitHub `listReleases` 的 `tagPrefix` 传入，只显示这个插件自己的发布，见 [GitHub 契约](../../../../rust/contracts/github.md)；为 null 时显示仓库的全部发布。

### 校验与可用性

`validateIndex` 的输入是 `{index, unreviewed?, dependencies?, sourceKind: "official" | "thirdParty", platform, hostCapabilities?}`，`unreviewed` 是[未审核列表](#未审核列表)，`dependencies` 是[依赖列表](#依赖列表)。索引根对象格式错误或 `schemaVersion` 不是 `0` 时整份拒绝；否则返回 `{plugins, rejected}`：

| 输出 | 内容 |
| --- | --- |
| `rejected` | 按索引顺序列出被拒绝的条目和错误：格式错误 `plugin.index.invalid`；第三方来源列出官方命名空间 ID `plugin.index.officialNamespace`；重复 ID 保留第一个，之后的 `plugin.index.duplicate`。未审核列表的错误排在后面，`field` 以 `unreviewed.` 开头；最后是依赖列表的错误，以 `dependencies.` 开头 |
| `plugins` | 先列索引的插件，再列未审核的插件，各自按 ID 排序，用 `unreviewed` 区分；每个条目规范化，`versions` 从新到旧（各带自己的 `requires`），带 `platforms`、`latestVersion`、`latestReleaseDate`、`releaseTagPrefix`（见[一个仓库发布多个插件](#一个仓库发布多个插件)）、`dependencies` 和 `availability` |

| `availability` | 条件 |
| --- | --- |
| `{status: "available", version, pluginAPIVersion, releaseDate, downloadURL, sha256}` | 当前平台有压缩包、宿主能运行的最新版本：`pluginAPIVersion` 为 `0`，且 `requires` 里每项能力都被宿主以它写的版本声明 |
| `{status: "unsupported", code: "plugin.index.apiUnsupported", platform, message}` | 列出当前平台的版本都需要宿主没有的能力、能力版本或 `pluginAPIVersion` |
| `{status: "unsupported", code: "plugin.index.platformUnsupported", platform, message}` | 没有版本列出当前平台；宿主显示“不支持此平台”而不是安装按钮 |

### 信任与安装审查

| 安装来源 | 流程 |
| --- | --- |
| 官方 | 只有来自官方来源、并通过 Lithe 发布者签名的条目才算官方 |
| 社区市场 | 第三方来源的条目：用索引的 SHA-256 校验压缩包（`plugin.archive.checksumMismatch`）→ 校验声明和包 → `installReview` → 显示审查 → 用户确认后安装。索引校验和只证明与那份索引一致，不代表发布者身份 |
| 社区本地磁盘 | 用户选的 ZIP 或解压目录没有索引和仓库：先复制私有快照，再用同一个 Core 命令校验和审查快照；本地校验和不能显示成仓库匹配 |

`installReview` 的输入是 `{manifest, expectedID?, expectedVersion?, approvedPrograms?, hostCapabilities?}`，返回 `{id, version, permissions, programs, newPrograms}`。ID 或版本与索引条目不符时返回 `plugin.package.mismatch`；包要求 `hostCapabilities` 里没有的能力版本时返回 `plugin.api.unsupported`。`programs` 列出宿主可能为插件启动的全部程序，按 `kind`、语言和工具排序：

| `kind` | 含义 |
| --- | --- |
| `packagedLanguageServer`、`systemLanguageServer`、`runtimeLanguageServer` | 包内可执行文件、宿主发现的命令，或由运行时启动的包内入口，带启动参数和校验探针 |
| `buildSystem` | 构建系统能规划的每条命令；`provider` 是把构建请求发给语言服务器的共享形式 |
| `packagedBuildProvider`、`systemBuildProvider`、`runtimeBuildProvider` | 有独立进程的构建提供者，带 `buildSystemID`、`executesProjectCode`、`mayUseNetwork` |
| `packagedVcsProvider`、`systemVcsProvider`、`runtimeVcsProvider` | VCS 提供者进程，带 `vcs`、`vcsTool`、`mayUseNetwork` |
| `runtime` | 宿主发现并交给语言服务器、构建提供者或 VCS 提供者的运行时 |
| `run`、`test` | 运行和测试命令及参数模板 |
| `projectGenerator` | 项目生成器的 `command` 步骤；`files`、`archive` 步骤不启动程序 |

每项都带决定实际运行内容的全部字段，所以只改参数、参数模板或校验探针的更新也算新程序。宿主显示全部权限和完整程序清单，并把每个批准的程序按规范 JSON 原样保存，不丢字段；显示可以用易读的标签，但必须保留全部规范内容，无法完整描述的种类要给出完整 JSON。

| 情形 | 是否需要用户确认 |
| --- | --- |
| 本地磁盘：首次安装、更新、重装、同版本替换 | 每次都要，即使程序和权限都没变；`newPrograms` 为空也不能免确认 |
| 市场：首次安装、没有之前的批准记录、`newPrograms` 非空 | 要 |
| 市场：更新且没有新程序 | 可以沿用记录的批准 |

同一个 ID 出现在多个来源时，用户在安装时选择来源，之后只从这个来源更新。本地磁盘安装不是市场来源，也不会自动订阅更新。确认界面总是显示当前的完整审查；`installReview` 只描述和比较，不授予批准。

### 宿主现状

| 宿主 | 现状 |
| --- | --- |
| Lithe 桌面端 | 预置 Lithe Store 为第三方来源；调用 `validateIndex` 和 `installReview` 时传入自己声明的能力，所以需要它没有声明的能力（`buildModelInputs`、`executionProviders`、`keymapImportProviders`、`packageTrust`、`toolchainProviders`、`vcsProviders`）的插件版本不会被提供安装。能力清单见[桌面端源码](https://github.com/1lck/Lithe-IDEA/blob/main/desktop/internal/pluginhost/pluginhost.go) |

### 契约章节

| 章节 | 内容 |
| --- | --- |
| [Marketplace](../../contract/v1/README.md#marketplace) | 市场的分工 |
| [Sources](../../contract/v1/README.md#sources) | 官方、Lithe Store、第三方来源和 `resolveSource` |
| [Index entries](../../contract/v1/README.md#index-entries) | 条目字段和下载地址规则 |
| [Validation and availability](../../contract/v1/README.md#validation-and-availability) | `validateIndex` 的输入输出和可用性 |
| [Trust and install review](../../contract/v1/README.md#trust-and-install-review) | 三条安装路径、`installReview`、程序种类和确认规则 |
| [Host capabilities](../../contract/v1/README.md#host-capabilities) | `hostCapabilities` 怎样决定提供哪些版本 |
| [Existing community store](../../contract/v1/README.md#existing-community-store) | 给社区包加界面并发布到 Lithe Store 的步骤 |

### 示例与用例

| 文件 | 内容 |
| --- | --- |
| [`marketplace/index.json`](../../contract/v1/fixtures/marketplace/index.json) | 5 个条目：两个版本的 Zig 插件、官方命名空间的插件（含 `pluginAPIVersion` 为 99 的版本）、只有 `pluginAPIVersion` 99 的插件、三个版本的 Elixir 插件、重复的 Zig 条目 |
| [`marketplace/index-cases.json`](../../contract/v1/fixtures/marketplace/index-cases.json) | 7 个 `validateIndex` 用例：没有宿主能力表的官方来源、第三方来源不能列官方命名空间、Windows 平台选自己的压缩包、宿主能运行语言服务器但不能运行构建系统、有构建系统但没有构建提供者时保留只含语言的版本、没有语言服务器时不提供语言插件、Core 无法校验的能力永远不可用 |
| [`marketplace/invalid-index-entries.json`](../../contract/v1/fixtures/marketplace/invalid-index-entries.json) | 26 个条目错误用例：25 个 `plugin.index.invalid`，1 个 `plugin.index.officialNamespace` |
| [`marketplace/unreviewed-cases.json`](../../contract/v1/fixtures/marketplace/unreviewed-cases.json) | 8 个未审核列表用例：所有者命名空间内的 ID、所有者大小写、冒用他人或官方命名空间、列表内重复、列表格式错误时索引不受影响 |
| [`marketplace/dependencies.json`](../../contract/v1/fixtures/marketplace/dependencies.json) | Zig 插件依赖两个插件的依赖列表 |
| [`marketplace/install-reviews.json`](../../contract/v1/fixtures/marketplace/install-reviews.json) | 19 个 `installReview` 用例：首次安装、无变化更新、改了参数或探针需要重新批准、包与条目不符、官方命名空间的未签名包、构建插件的能力要求 |
| [`marketplace/source-urls.json`](../../contract/v1/fixtures/marketplace/source-urls.json) | 17 个 `resolveSource` 用例：10 个解析成功（其中 5 个带 `commit`），6 个 `plugin.source.invalid`，1 个 `plugin.source.commitInvalid` |

### 相关指南

- [从零构建一个完整生命周期的 LSP 插件](../../guides/lsp-plugin-lifecycle.md)：发布、更新与回退演练，社区索引 `lithe-plugin-index.json`

---

## English

A marketplace is a JSON index that lists plugins and the release archives of each version. Hosts fetch, cache, and download; Rust Core's `plugins.marketplace.*` commands decide whether an index is valid, whether a version can be installed on the current platform, and which permissions and programs the install review lists, so every host shows the same catalog and the same review.

| Item | Details |
| --- | --- |
| Index format | [`plugin-index.schema.json`](../../contract/v1/plugin-index.schema.json); `schemaVersion` is `0`, and the root has only `schemaVersion` and `plugins` |
| Community index file name | `lithe-plugin-index.json` at the repository root |
| Core commands | `plugins.marketplace.resolveSource`, `plugins.marketplace.validateIndex`, `plugins.marketplace.installReview` |
| Capability | None of its own; whether a version can be installed follows its `pluginAPIVersion` and `requires`. See [capabilities and protocol versions](../capabilities-and-versions.md) |
| API number | Outside API-01–45 (an installation and packaging contract); see the [API catalog](../api-catalog.md) |
| Trust | See [Package trust](package-trust.md); community packages use `vendor.signatureRequirement: "none"` |
| Lithe desktop | Passes the capabilities it declares as `hostCapabilities` to `validateIndex` and `installReview`. See [Host status](#host-status) |
| Official SDKs | Not SDK-related |

### Index and availability rules

| Rule | Details |
| --- | --- |
| Index `schemaVersion` | Must be `0`; any other value rejects the whole index (`plugin.index.schemaUnsupported`) |
| Entry `pluginAPIVersion` | Required; only `0` can be available, and any other value makes that version unavailable (`plugin.index.apiUnsupported`) without invalidating the index |
| Entry `requires` | Required, at least one entry, equal to the package manifest's `requires`; a capability ID or version the contract does not define is allowed but the version is never available. A host therefore knows before downloading whether it can run it |
| Host capability table | `validateIndex` offers a version only when the host and this Core build both support every entry of its `requires`; without `hostCapabilities` it offers none. A plugin that uses no build systems is therefore still offered to a host that cannot run them |
| Platform identifiers | The known ones are `darwin-arm64`, `darwin-x64`, `windows-arm64`, and `windows-x64`; other well-formed identifiers may appear and simply never match |

### Sources

| Source | Location | Rules |
| --- | --- | --- |
| Official | `Plugins/marketplace/index.json` in the Lithe repository | A read-only copy ships with the application for offline use; refreshing fetches `https://raw.githubusercontent.com/Lithe-IDEA/Lithe-IDEA/HEAD/Plugins/marketplace/index.json` |
| Lithe Store | `lithe-plugin-index.json` in [Lithe-IDEA/Lithe-store](https://github.com/Lithe-IDEA/Lithe-store) | A preset community source treated as third-party in every respect (community trust, `dev.lithe` IDs refused); enabled by default and removable, and the host remembers the removal instead of adding it back |
| Third-party | Added by the user | `resolveSource` turns what the user pasted into the index URL to fetch; see the table below |

| User input | Result |
| --- | --- |
| An https index URL | Used as is, with the `#` fragment removed |
| `https://github.com/<owner>/<repo>` | `lithe-plugin-index.json` at the root of the default branch (`HEAD`) |
| `…/blob/<ref>/<path>` | The matching raw file |
| Plain http, embedded credentials, other GitHub pages | `plugin.source.invalid` |

raw.githubusercontent.com caches a branch URL for minutes, so a just-merged index can look unchanged. For a GitHub-hosted index without a query, `resolveSource` also returns `revision: { repository: { owner, name }, ref }`, the branch or tag the URL follows: `HEAD`, the first path segment, or `refs/heads/<name>` / `refs/tags/<name>`. It is null for other sources and for a URL already at a full commit. A host may look the ref's current commit up with the GitHub `latestCommit` operation and call `resolveSource` again with `commit` (a full SHA-1 or SHA-256, otherwise `plugin.source.commitInvalid`); the answer then adds `pinned: { commit, indexURL, recommendationsURL }`, the same files at that commit, or null when nothing can be pinned. The host fetches the pinned URLs and falls back to the unpinned ones when the lookup or the fetch fails. `indexURL` stays the source's identity: the host records and compares it, never the pinned URL. A branch whose name contains `/` is only pinned when written as `refs/heads/<name>`.

Fetched indexes are cached in platform cache or Application Support storage, never inside the installation.

#### Unreviewed list

A source may place a second file, `lithe-plugin-unreviewed.json`, beside its index in the same format. It lists plugins that were collected automatically and that nobody reviewed, while the index keeps only what the maintainers accepted. Lithe Store collects repositories tagged with the `lithe-idea` GitHub topic. A source without the file has no unreviewed plugins.

| Item | Rule |
| --- | --- |
| Address | `resolveSource` returns `unreviewedURL`, also in `pinned`; it is an empty string when the index URL has a query |
| Merging | The host passes the parsed file as `unreviewed` to `validateIndex`; its plugins follow the index's own with `unreviewed: true` |
| An ID the index names | Always the index's, even when that index entry is refused; the unreviewed entry returns `plugin.index.duplicate` |
| ID namespace | Must be `io.github.<repository owner in lowercase>.<name>`, otherwise `plugin.index.ownerNamespace`, so nobody can claim another author's ID; `dev.lithe` IDs are always refused |
| Malformed list | Reported in `rejected` only; the index is unaffected |
| Host duties | Label the plugin as unreviewed in the list, the listing and the install confirmation; record `unreviewedURL`, not `indexURL`, as an installed plugin's source; never update it without the user; leave it out of workspace recommendations |

A checksum in this list only proves that the archive is the one the collector saw, not that anyone looked at it.

#### Dependency list

A source may place `lithe-plugin-dependencies.json` ([`plugin-dependency-index.schema.json`](../../contract/v1/plugin-dependency-index.schema.json)) beside its index. It names the plugins that the newest version of a plugin depends on, so a host can tell the user before an installation. The index has no such field because released hosts refuse an entry with fields they do not know.

| Item | Rules |
| --- | --- |
| Contents | `{schemaVersion: 0, plugins: [{id, version, dependencies: [{id, name}]}]}`; `version` is the listed version whose package was read; `dependencies` equals `pluginExtensions.extensions[].provider` of the package manifest, each plugin once, at most 32 |
| Address | `resolveSource` returns `dependenciesURL`, also in `pinned`; it is an empty string when the index URL has a query |
| Merging | The host passes the parsed file as `dependencies` to `validateIndex`; every plugin carries `dependencies`, an empty array without the file or an entry in it |
| Malformed list or entry | Reported in `rejected` only; the index is unaffected |
| Purpose | Only informs the user before an installation; what an installed plugin depends on, and what is missing, follows its package manifest, see [Extension points](../../contract/v1/README.md#extension-points) |

### Index entries

| Field | Rules |
| --- | --- |
| `id` | Plugin ID; must equal `id` in the package's `plugin.json` |
| `name`, `author`, `description`, `license` | Display metadata; must not be empty |
| `localizedDescriptions` | Optional translations of `description`, keyed by language tag such as `zh-Hans`; hosts pick the interface language and fall back to `description` |
| `repository` | `https://github.com/<owner>/<repo>` that owns the plugin's releases and issue tracker |
| `homepage` | Optional https URL |
| `tags` | Optional single words, lowercased and sorted by Core |
| `icon` | Optional `raw.githubusercontent.com` file of the same repository |
| `versions[]` | `version`, `pluginAPIVersion`, `requires`, `releaseDate` (`YYYY-MM-DD`), and `downloads[]` |
| `downloads[]` | `platforms` (for example `darwin-arm64`, `windows-x64`), `downloadURL`, and the archive's lowercase hex `sha256`; a platform may appear in at most one download of a version |

A `downloadURL` must be a `.zip` GitHub Release asset of the entry's own repository (`https://github.com/<owner>/<repo>/releases/download/<tag>/<asset>.zip`, owner and repository compared case-insensitively), so an index cannot point a plugin at another project's release.

#### Several plugins in one repository

Tag releases `<prefix><version>`: a repository with one plugin uses `v1.2.0`, and plugins sharing a repository each use their own prefix, such as `codex-v0.1.0` and `claude-code-v0.1.0`. A prefix must not end in a digit or `.`, so each tag splits into at most one prefix and version and plugins with different prefixes never claim each other's releases.

The index has no prefix field (older hosts refuse unknown fields), so Core derives it from the download URLs: when every download's `<tag>` splits into one shared prefix and the version listing it, the entry reports `releaseTagPrefix`; it is null when the index mixes conventions, a tag does not match its version, or a tag is percent-encoded. A host passes it as the `tagPrefix` of GitHub `listReleases` when it reads the plugin's changelog, so only the plugin's own releases are shown; see the [GitHub contract](../../../../rust/contracts/github.md). When it is null, the host shows every release of the repository.

### Validation and availability

`validateIndex` takes `{index, unreviewed?, dependencies?, sourceKind: "official" | "thirdParty", platform, hostCapabilities?}`, where `unreviewed` is the [unreviewed list](#unreviewed-list) and `dependencies` the [dependency list](#dependency-list). A malformed index root or a `schemaVersion` other than `0` rejects the whole index; otherwise it returns `{plugins, rejected}`:

| Output | Contents |
| --- | --- |
| `rejected` | Refused entries in index order with their error: malformed entries `plugin.index.invalid`; an official-namespace ID from a third-party source `plugin.index.officialNamespace`; a repeated ID keeps the first listing and refuses later ones with `plugin.index.duplicate`. Errors of the unreviewed list follow, with a `field` starting with `unreviewed.`, then those of the dependency list, starting with `dependencies.` |
| `plugins` | The index's plugins, then the unreviewed ones, each group sorted by ID and told apart by `unreviewed`; each entry is normalized, lists `versions` newest first (each with its own `requires`), and carries `platforms`, `latestVersion`, `latestReleaseDate`, `releaseTagPrefix` (see [Several plugins in one repository](#several-plugins-in-one-repository)), `dependencies`, and `availability` |

| `availability` | When |
| --- | --- |
| `{status: "available", version, pluginAPIVersion, releaseDate, downloadURL, sha256}` | The newest version with this platform's archive that the host can run: `pluginAPIVersion` `0`, and every capability in its `requires` declared by the host at the version it names |
| `{status: "unsupported", code: "plugin.index.apiUnsupported", platform, message}` | Every version listing this platform needs a capability, a capability version, or a `pluginAPIVersion` the host does not run |
| `{status: "unsupported", code: "plugin.index.platformUnsupported", platform, message}` | No version lists this platform; hosts show "not supported on <platform>" instead of an install action |

### Trust and install review

| Install route | Flow |
| --- | --- |
| Official | An entry is official only when it comes from the official source and its package passes the Lithe publisher signature |
| Community marketplace | Entries from third-party sources: check the archive against the index SHA-256 (`plugin.archive.checksumMismatch`) → validate the declaration and package → `installReview` → show the review → install after the user confirms. The index checksum proves a match to that index's bytes, not an authenticated publisher |
| Community local disk | A user-selected ZIP or unpacked directory has no index or repository: take a private snapshot first, then validate and review the snapshot with the same Core command; a local checksum is never shown as a repository match |

`installReview` takes `{manifest, expectedID?, expectedVersion?, approvedPrograms?, hostCapabilities?}` and returns `{id, version, permissions, programs, newPrograms}`. An ID or version that differs from the index entry returns `plugin.package.mismatch`; a package that requires a capability version missing from `hostCapabilities` returns `plugin.api.unsupported`. `programs` lists everything the host may start for the plugin, sorted by `kind`, language, and tool:

| `kind` | Meaning |
| --- | --- |
| `packagedLanguageServer`, `systemLanguageServer`, `runtimeLanguageServer` | An executable in the package, a command found by host discovery, or a package entry started by a runtime, with launch arguments and validation probe |
| `buildSystem` | Every command line the build system can plan; `provider` is the shared form that sends build requests to a language server |
| `packagedBuildProvider`, `systemBuildProvider`, `runtimeBuildProvider` | A build provider with a process of its own, with `buildSystemID`, `executesProjectCode`, and `mayUseNetwork` |
| `packagedVcsProvider`, `systemVcsProvider`, `runtimeVcsProvider` | A VCS provider process, with `vcs`, `vcsTool`, and `mayUseNetwork` |
| `runtime` | A runtime the host discovers and passes to a language server, build provider, or VCS provider |
| `run`, `test` | Run and test commands with their argument templates |
| `projectGenerator` | A `command` step of a project generator; `files` and `archive` steps start no program |

Each entry carries every field that decides what actually runs, so an update that only changes arguments, argument templates, or the validation probe is a new program. Hosts show all permissions and the complete program list, and persist each approved program as canonical JSON without dropping fields; a display may use readable labels but must keep all canonical content, with the full JSON for any kind it cannot describe completely.

| Case | Needs user confirmation |
| --- | --- |
| Local disk: first install, update, reinstall, same-version replacement | Always, even when programs and permissions are unchanged; an empty `newPrograms` never waives it |
| Marketplace: first install, no previous approval, or nonempty `newPrograms` | Yes |
| Marketplace: update with no new programs | May reuse the recorded approval |

When several sources list the same ID, the user chooses the source at install time and later updates come only from it. A local disk installation is never a marketplace source or an automatic update subscription. A confirmation always shows the complete current review; `installReview` only describes and compares, and grants no approval.

### Host status

| Host | Status |
| --- | --- |
| Lithe desktop | Presets Lithe Store as a third-party source and passes the capabilities it declares to `validateIndex` and `installReview`, so a plugin version that needs a capability it does not declare (`buildModelInputs`, `executionProviders`, `keymapImportProviders`, `packageTrust`, `toolchainProviders`, `vcsProviders`) is not offered for installation. The capability list is in the [desktop source](https://github.com/1lck/Lithe-IDEA/blob/main/desktop/internal/pluginhost/pluginhost.go) |

### Contract sections

| Section | Covers |
| --- | --- |
| [Marketplace](../../contract/v1/README.md#marketplace) | Division of work between hosts and Core |
| [Sources](../../contract/v1/README.md#sources) | Official, Lithe Store, and third-party sources, and `resolveSource` |
| [Index entries](../../contract/v1/README.md#index-entries) | Entry fields and download URL rules |
| [Validation and availability](../../contract/v1/README.md#validation-and-availability) | `validateIndex` input, output, and availability |
| [Trust and install review](../../contract/v1/README.md#trust-and-install-review) | The three install routes, `installReview`, program kinds, and confirmation rules |
| [Host capabilities](../../contract/v1/README.md#host-capabilities) | How `hostCapabilities` decides which versions are offered |
| [Existing community store](../../contract/v1/README.md#existing-community-store) | Steps to add a view to a community package and publish it to Lithe Store |

### Examples and cases

| File | Contents |
| --- | --- |
| [`marketplace/index.json`](../../contract/v1/fixtures/marketplace/index.json) | 5 entries: a Zig plugin with two versions, an official-namespace plugin (one version with `pluginAPIVersion` 99), a plugin with only `pluginAPIVersion` 99, an Elixir plugin with three versions, and a duplicate Zig entry |
| [`marketplace/index-cases.json`](../../contract/v1/fixtures/marketplace/index-cases.json) | 7 `validateIndex` cases: the official source without a host capability table, a third-party source listing the official namespace, a Windows platform picking its own archive, a host that runs language servers but not build systems, a host with build systems but no build providers keeping the language-only version, a host without language servers offered no language plugin, and a capability Core cannot validate never being offered |
| [`marketplace/invalid-index-entries.json`](../../contract/v1/fixtures/marketplace/invalid-index-entries.json) | 26 entry error cases: 25 `plugin.index.invalid` and 1 `plugin.index.officialNamespace` |
| [`marketplace/unreviewed-cases.json`](../../contract/v1/fixtures/marketplace/unreviewed-cases.json) | 8 unreviewed-list cases: IDs in the owner's namespace, owner case, another author's or the official namespace, a duplicate within the list, and a malformed list leaving the index intact |
| [`marketplace/dependencies.json`](../../contract/v1/fixtures/marketplace/dependencies.json) | A dependency list in which the Zig plugin depends on two plugins |
| [`marketplace/install-reviews.json`](../../contract/v1/fixtures/marketplace/install-reviews.json) | 19 `installReview` cases: first install, an unchanged update, argument or probe changes needing new approval, a package that does not match its entry, an unsigned official-namespace package, and the capability requirements of build plugins |
| [`marketplace/source-urls.json`](../../contract/v1/fixtures/marketplace/source-urls.json) | 17 `resolveSource` cases: 10 resolved (5 of them with a `commit`), 6 `plugin.source.invalid` and 1 `plugin.source.commitInvalid` |

### Related guides

- [Building a complete-lifecycle LSP plugin](../../guides/lsp-plugin-lifecycle.md): release, update, and rollback drills, and the community index `lithe-plugin-index.json`
