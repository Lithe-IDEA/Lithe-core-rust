# 在 Linux 上交叉编译插件 / Cross-compile plugins on Linux

[中文](#中文) · [English](#english)

## 中文

推荐把多平台插件的日常编译和打包放在 Linux CI。每个目标用独立的工作目录和产物名，缓存键包含目标、工具链、依赖锁和 SDK 摘要。在构建机上运行单元测试，目标系统负责验证程序启动、动态库加载和界面交互。只发布实际支持的目标。

下面的 GitHub Actions 示例从 `go.mod` 读取工具链，为纯 Go 后端 `./cmd/backend` 生成五份可执行文件。按项目调整入口。将生成的程序连同清单和资源组装成插件后再上传 ZIP。`GOOS-GOARCH` 是构建标签，填写市场 `downloads[].platforms` 时按[市场文档](../reference/domains/marketplace.md)映射，例如 `windows-amd64` 对应 `windows-x64`。

### 构建示例 / Build example

```yaml
name: Plugin backends
on: [push, pull_request]
permissions:
  contents: read
jobs:
  build:
    runs-on: ubuntu-24.04
    strategy:
      fail-fast: false
      matrix:
        target: [linux-amd64, linux-arm64, windows-amd64, darwin-arm64, darwin-amd64]
    steps:
      - uses: actions/checkout@v7
      - uses: actions/setup-go@v7
        with:
          go-version-file: go.mod
          cache: false
      - name: Compile the packaged backend
        env:
          TARGET: ${{ matrix.target }}
        run: |
          mkdir -p "stage/$TARGET/bin"
          output="stage/$TARGET/bin/backend"
          if [[ $TARGET == windows-* ]]; then output+=.exe; fi
          CGO_ENABLED=0 GOOS="${TARGET%-*}" GOARCH="${TARGET#*-}" \
            go build -trimpath -o "$output" ./cmd/backend
          file "$output"
```

### 原生依赖与分发

1. **选择目标工具链。** cgo 需要 `CGO_ENABLED=1` 和目标 `CC`。例如 Linux ARM64 用 `zig cc -target aarch64-linux-gnu.2.28`，Windows x64 用 `x86_64-w64-mingw32-gcc`。Zig 的 `translate-c` 和 `build-lib` 要选同一目标。Rust 用 `rustup target add` 安装目标标准库，再给 `cargo build --target` 配套链接器。编译 macOS 框架时，给 Clang 和 LLD 配置获准使用的 macOS SDK 和最低系统版本。需要原生工具的步骤可在对应系统执行。
2. **验证最终文件。** 核对 ZIP 内 ELF、PE 或 Mach-O 的架构、库类型、后端可执行位和 `backend.launch.path`。检查 Linux 所需的最高 glibc 版本。带原生 UI 的插件要在目标机验证加载和 ABI 握手。随包提供的运行时、原生扩展和语言服务器也要匹配目标。
3. **按顺序签名。** 先完成平台代码签名，再按最终库字节填写 `nativeView.sha256`。在受信任的发布任务中为插件包签名，最后计算分发 ZIP 的 SHA-256。让签名密钥仅对发布任务可见。参见[插件契约](../contract/v1/README.md)和[分发示例](lsp-plugin-lifecycle.md)。

## English

We recommend Linux CI for routine multi-platform plugin builds and packaging. Give each target its own staging directory and artifact name. Include the target, toolchain, dependency locks and SDK digest in cache keys. Run unit tests on the build host and verify startup, library loading and UI interactions on the target systems. Publish the targets you support.

The [GitHub Actions example](#构建示例--build-example) reads the toolchain from `go.mod` and builds a pure Go backend at `./cmd/backend` for five targets. Adjust the entry point for your project. Stage the manifest and resources with the program before uploading a plugin ZIP. Map the `GOOS-GOARCH` build labels to the [marketplace identifiers](../reference/domains/marketplace.md) in `downloads[].platforms`. For example, `windows-amd64` maps to `windows-x64`.

### Native dependencies and distribution

1. **Select a target toolchain.** For cgo, set `CGO_ENABLED=1` and a target `CC` such as `zig cc -target aarch64-linux-gnu.2.28` for Linux ARM64 or `x86_64-w64-mingw32-gcc` for Windows x64. Use the same target for Zig's `translate-c` and `build-lib`. For Rust, install the standard library with `rustup target add` and configure the linker for `cargo build --target`. For macOS frameworks, configure Clang and LLD with an authorized macOS SDK and minimum OS version. Run steps that require native tools on that OS.
2. **Verify the final files.** Inspect the ELF, PE or Mach-O architecture and library type, the executable bit, and `backend.launch.path` in the ZIP. Check the highest glibc version required on Linux. Exercise native UI loading and the ABI handshake on each supported host. Match bundled runtimes, native extensions and language servers to the target too.
3. **Sign in order.** Apply platform code signatures first, then compute `nativeView.sha256` over the final library bytes. Sign the plugin package in a trusted release job, then compute the distribution ZIP's SHA-256. Expose signing keys only to the release job. See the [plugin contract](../contract/v1/README.md) and [distribution example](lsp-plugin-lifecycle.md).
