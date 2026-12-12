# 开发指南

本文面向参与 My Hosts 开发、测试和发布验证的研发人员。产品概念、界面行为和用户操作见[设计说明](design_cn.md)。

## 技术基线

- Rust 最低版本为 1.100.1，发布构建固定使用该版本。
- Rust edition 为 2024。
- 桌面 GUI 使用 gpui-kit 0.12.0，固定到提交 `0cd3867e6f44e39b164b1eeb802a1fc970689b75`。
- 每个 crate 独立维护清单和 lockfile。常规命令应通过 `--manifest-path` 指定包，并使用 `--locked`。
- 产品目标覆盖 Windows、Linux 和 macOS 的 x86_64、arm64。本版自动发布 Windows AMD64、macOS Intel 和 macOS Apple Silicon 版本。
- macOS DMG 中只有一个应用 bundle。GUI 构建时内嵌单独编译的固定用途 session worker，不安装常驻 helper 或系统服务。

## 组件职责

| 组件 | 职责 | 边界 |
| --- | --- | --- |
| `hosts-core` | Hosts 解析、合并与优先级、领域模型、配置存储、事务恢复、摘要校验和服务编排 | 不依赖 GUI，不负责系统授权 |
| `hosts-helper` | 固定用途的提权会话协议、请求校验、心跳、Hosts 安全替换和读回，也可用 `macos-session-bin` 构建供 GUI 内嵌的 macOS worker | 协议不接收任意路径或任意命令 |
| `hosts-platform` | 调用各系统授权机制并复用提权会话。macOS 首次写入时在私有 root 临时目录中校验、运行内嵌 worker | 只操作操作系统固定的 Hosts 路径 |
| `hosts-ui` | 与 GUI 框架无关的会话、选择、草稿、确认流程和后台 worker 状态 | 不渲染控件，不直接访问系统 Hosts |
| `hosts-desktop` | gpui-kit 桌面界面、本地化、编辑器、对话框、系统 Hosts 视图、程序入口 | `e2e` feature 只允许临时 fixture 模式 |
| `xtask` | 检查二进制格式和架构，生成原生安装载荷，复制第三方许可证 | staging 不安装、不提权、不签名，也不启动应用 |

保存已启用记录集、且合并结果需要写盘时，各组件按以下顺序协作。

```text
GPUI 事件
  -> hosts-ui Session / Worker
  -> hosts-core Service
  -> hosts-platform SystemHosts
  -> hosts-helper 固定用途提权会话
  -> 固定 Hosts 文件原子替换与摘要读回
  -> 本地配置提交
```

启用中的记录集需要写入系统 Hosts。应用先完成系统文件读回，再提交本地配置。授权取消、外部文件冲突、连接中断或摘要不一致都不能被当作成功。禁用记录集的内容变更只保存本地配置。

## 本地开发与检查

下面的命令均从仓库根目录运行。普通开发构建可以启动 GUI，但 macOS 上需要实际写入系统 Hosts 时，应使用本页后续的 `macos-bundle` 构建流程，以便内嵌 session worker。

```sh
cargo run --manifest-path crates/hosts-desktop/Cargo.toml --locked
```

这个入口读取本机系统 Hosts 和用户配置。要在临时数据上试界面，可运行以下命令（macOS 或 Linux shell），关闭窗口结束预览：

```sh
preview_dir=$(mktemp -d "${TMPDIR:-/tmp}/my-hosts-preview.XXXXXX")
printf '127.0.0.1 localhost\n::1 localhost\n' > "$preview_dir/current-hosts"
cargo run --manifest-path crates/hosts-desktop/Cargo.toml --locked \
  --features e2e -- --e2e-fixture-root "$preview_dir"
```

首次拉取代码后，可按包预取锁定依赖。

```sh
for package in hosts-core hosts-helper hosts-platform hosts-ui xtask hosts-desktop; do
  cargo fetch --manifest-path "crates/$package/Cargo.toml" --locked || exit
done
```

独立包的完整检查命令如下。

```sh
for package in hosts-core hosts-helper hosts-platform hosts-ui xtask; do
  cargo fmt --manifest-path "crates/$package/Cargo.toml" --check || exit
  cargo test --manifest-path "crates/$package/Cargo.toml" --locked || exit
  cargo clippy --manifest-path "crates/$package/Cargo.toml" \
    --locked --all-targets -- -D warnings || exit
done
```

桌面端需要单独检查。Apple Silicon macOS 可运行以下命令。

```sh
cargo fmt --manifest-path crates/hosts-desktop/Cargo.toml --check
cargo test --manifest-path crates/hosts-desktop/Cargo.toml \
  --release --target aarch64-apple-darwin --locked
cargo clippy --manifest-path crates/hosts-desktop/Cargo.toml \
  --release --target aarch64-apple-darwin --locked \
  --all-targets -- -D warnings
cargo build --manifest-path crates/hosts-desktop/Cargo.toml \
  --release --target aarch64-apple-darwin --locked
git diff --check
```

其他平台将 target triple 换为本机对应目标。日常测试必须使用临时 Store 和临时 Hosts 文件，不应访问真实系统 Hosts，也不应触发提权。

只有修改依赖时才重新生成 lockfile。生成后应立即恢复 `--locked` 检查。

```sh
cargo generate-lockfile --manifest-path crates/hosts-desktop/Cargo.toml
cargo metadata --manifest-path crates/hosts-desktop/Cargo.toml --locked
```

截至 2026-12-10，Apple Silicon macOS 上已使用 Rust 1.100.1 跑通五个非桌面包的测试、桌面端 50 项测试和 macOS E2E 脚本自检。桌面预览已启动过。本机缺少自动化运行器的辅助功能权限，原生 AX 交互仍待验证。DMG 和内嵌 worker 需要在合入后记录新的完整验证证据。

## 测试分层

| 层级 | 能证明的内容 | 不能证明的内容 |
| --- | --- | --- |
| core、会话和 worker 测试 | 解析、合并、持久化、冲突、草稿、请求生命周期和错误处理 | 原生 GUI 和系统授权 |
| GPUI 交互测试 | 真实 view handler、输入、点击、快捷键和渲染状态 | 原生输入法、辅助功能桥接、GPU 和授权对话框 |
| macOS Accessibility smoke | 原生 `.app` 中的辅助功能操作和临时数据读写 | 正式安装、真实 Hosts 写入、Windows 和 Linux 辅助功能 |
| 一次性机器发布验证 | 安装保护、授权、会话复用、真实文件替换和恢复 | 不能由普通单元测试自动覆盖 |

GPUI 测试使用 gpui-kit 的 `test-support` feature 和 TestPlatform。新增界面交互时，应测试用户可见结果以及关键状态保持行为，例如未保存草稿、筛选条件、选择项和语言偏好。

### macOS 原生辅助功能测试

```sh
bash scripts/testing/test-macos-e2e.sh
bash scripts/testing/macos-e2e.sh --preflight
bash scripts/testing/macos-e2e.sh
```

最后一条命令需要图形登录会话和 Accessibility 权限。脚本使用 `--features e2e` 构建并临时签名独立 `.app`，再以 `--e2e-fixture-root` 启动。fixture 后端只读写临时目录下的 `current-hosts` 和 `store`。该构建拒绝正式 GUI 和内部提权会话参数，不得分发。

权限缺失应报告为 blocked，不能静默跳过或记为通过。设置 `MY_HOSTS_E2E_KEEP=1` 可保留成功运行的日志和辅助功能树。失败运行默认保留诊断材料。Windows UI Automation 和 Linux AT-SPI 的原生测试仍需分别建设。

## GitHub Release

[Build and release](../.github/workflows/release.yml) 使用 GitHub 托管 runner 并行构建三个原生发行包。

| 平台 | Rust target | Runner | 发布文件 |
| --- | --- | --- | --- |
| Windows AMD64 | `x86_64-pc-windows-msvc` | `windows-2022` | `my-hosts-vX.Y.Z-windows-amd64.exe` |
| macOS Apple Silicon | `aarch64-apple-darwin` | `macos-15` | `my-hosts-vX.Y.Z-darwin-arm64.dmg` |
| macOS Intel | `x86_64-apple-darwin` | `macos-15-intel` | `my-hosts-vX.Y.Z-darwin-amd64.dmg` |

**试构建。** 在 GitHub 的 **Actions → Build and release → Run workflow** 选择分支运行。各平台的安装包可从运行页的 Artifacts 下载。日常分支 push 和 PR 不触发发布。

**正式发布。** 在要发布的提交中确认 `crates/hosts-desktop/Cargo.toml` 的包版本，并确保该提交已包含此工作流。以包版本 `0.1.0` 为例，在该提交上创建并推送标签：

```sh
git tag -a v0.1.0 -m 'My Hosts v0.1.0'
git push origin v0.1.0
```

只有推送形如 `v1.2.3` 的正式版本标签才触发发布流程。每个构建都会核对标签和包版本。全部打包成功后，发布任务将三个安装包上传到同名 Release 草稿，再公开发布。失败时可在 Actions 页面重跑该次任务，继续上传未完成的草稿。

Windows 安装器未签名。macOS DMG 中的应用使用 ad hoc 签名，尚未 Developer ID 签名或 notarize。Windows 安装器将可执行文件和第三方许可证安装到受保护的 `%ProgramFiles%\My Hosts`。macOS DMG 包含 **My Hosts.app**、指向 `/Applications` 的快捷方式和 `/h` 应用图标。

## Staging 与打包

`xtask stage` 只接受六个受支持 target。它拒绝不存在的文件、符号链接、错误格式、错误架构、fat Mach-O 和已存在的输出目录。它识别 ELF64、thin Mach-O 64 和 PE/COFF 的 x86_64、arm64 头部。

下列示例使用 Cargo 的默认输出目录。如果设置了 `CARGO_TARGET_DIR`，请将 `--desktop` 指向该目录下对应 target 的 release 二进制。每次打包都使用未启用 `e2e` 的构建和新的 staging 目录。

### macOS

macOS release build 分两步完成。先从 `hosts-helper` crate 构建固定用途 worker，并单独做 ad hoc 签名。再通过绝对路径环境变量把 worker 注入启用了 `macos-bundle` 的 GUI 构建。

```sh
cargo build --manifest-path crates/hosts-helper/Cargo.toml \
  --locked --release --target aarch64-apple-darwin \
  --features macos-session-bin --bin my-hosts-session

session_bin="$(pwd)/crates/hosts-helper/target/aarch64-apple-darwin/release/my-hosts-session"
test "${session_bin#/}" != "$session_bin"
codesign --force --sign - "$session_bin"
codesign --verify --strict "$session_bin"

MY_HOSTS_SESSION_BINARY="$session_bin" \
  cargo build --manifest-path crates/hosts-desktop/Cargo.toml \
    --locked --release --target aarch64-apple-darwin \
    --features macos-bundle --bin hosts-desktop

cargo run --manifest-path crates/xtask/Cargo.toml --locked -- stage \
  --target aarch64-apple-darwin \
  --desktop crates/hosts-desktop/target/aarch64-apple-darwin/release/hosts-desktop \
  --out dist/stage/aarch64-apple-darwin \
  --version 0.1.0 \
  --macos-icon packaging/macos/MyHosts.icns

packaging/macos/build-dmg.sh \
  dist/stage/aarch64-apple-darwin \
  dist/my-hosts-aarch64-apple-darwin.dmg
```

`MY_HOSTS_SESSION_BINARY` 指向已构建并签名的 worker，使用绝对路径。GUI 编译时嵌入 worker 字节。首次写系统 Hosts 时，GUI 从内嵌字节计算 SHA-256 并请求系统授权。授权脚本在 root 私有临时目录内复制 worker，核对摘要后才运行。worker 仅接受固定用途会话协议。会话正常结束后临时文件会被清理。

`xtask stage` 生成 `My Hosts.app` 和指向 `/Applications` 的快捷方式。应用资源中包含 `MyHosts.icns` 和第三方许可证。`build-dmg.sh` 的参数依次为 staging 目录和新的输出 DMG 路径。脚本对应用做 ad hoc 签名，创建压缩磁盘映像，重新只读挂载并核对应用、快捷方式和签名。

本地检查 DMG 后，将应用拖入 `/Applications`。下列命令只挂载和检查，不安装或提权。

```sh
hdiutil verify dist/my-hosts-aarch64-apple-darwin.dmg
mount_dir=$(mktemp -d "${TMPDIR:-/tmp}/my-hosts-dmg.XXXXXX")
hdiutil attach -readonly -nobrowse \
  -mountpoint "$mount_dir" dist/my-hosts-aarch64-apple-darwin.dmg
codesign --verify --deep --strict "$mount_dir/My Hosts.app"
hdiutil detach "$mount_dir"
rmdir "$mount_dir"
```

当前 DMG 使用 ad hoc 签名，正式分发仍需 Developer ID 签名和 notarization。不要把 `e2e` feature 用于发行构建。

#### 卸载

先退出应用，再将 `/Applications/My Hosts.app` 移到废纸篓。这会移除程序，并保留用户配置与当前系统 Hosts。用户数据清理属于单独操作，不能和卸载应用混在一起。

### Linux

在原生 Ubuntu x86_64 环境构建桌面版，再从二进制提取实际依赖。仓库的 `packaging/linux/debian/control` 为 `dpkg-shlibdeps` 提供包元数据。

```sh
set -e
cargo build --manifest-path crates/hosts-desktop/Cargo.toml \
  --target x86_64-unknown-linux-gnu --locked --release
desktop_bin="$(pwd)/crates/hosts-desktop/target/x86_64-unknown-linux-gnu/release/hosts-desktop"
dependency_line=$(cd packaging/linux && dpkg-shlibdeps -O "$desktop_bin")
depends=${dependency_line#shlibs:Depends=}
test -n "$depends" && test "$depends" != "$dependency_line" || exit 1
cargo run --manifest-path crates/xtask/Cargo.toml --locked -- stage \
  --target x86_64-unknown-linux-gnu \
  --desktop "$desktop_bin" \
  --out dist/stage/x86_64-unknown-linux-gnu \
  --version 0.1.0 \
  --linux-depends "$depends"

dpkg-deb --root-owner-group --build \
  dist/stage/x86_64-unknown-linux-gnu \
  dist/my-hosts-x86_64-unknown-linux-gnu.deb
```

### Windows

Windows staging 生成 `dist/stage/My Hosts/`，其中包含 `my-hosts.exe` 和第三方许可证。Inno Setup 6 随后生成需要管理员权限的安装器，把目录固定在 `%ProgramFiles%`。未知的预存目录会被拒绝。重复安装或升级只接受登记在系统卸载项中且通过现有路径、owner 和 DACL 校验的安装。安装后，应用目录和可执行文件的 owner 与 DACL 会固定为 Administrators/SYSTEM 可写、Users 只读执行且禁止继承。发布前仍需完成发布者签名。

在 Windows PowerShell 中使用新的 `dist/stage` 目录构建安装器。

```powershell
$target = 'x86_64-pc-windows-msvc'
$env:CARGO_TARGET_DIR = Join-Path $PWD 'target'
cargo build --manifest-path crates/hosts-desktop/Cargo.toml --locked --release --target $target
cargo run --manifest-path crates/xtask/Cargo.toml --locked -- stage `
  --desktop "target/$target/release/hosts-desktop.exe" --target $target `
  --out dist/stage --version 0.1.0

$sourceDir = (Resolve-Path 'dist/stage/My Hosts').Path
$outputDir = (Resolve-Path 'dist').Path
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" `
  '/DAppVersion=0.1.0' "/DSourceDir=$sourceDir" "/DOutputDir=$outputDir" `
  '/DOutputBaseFilename=my-hosts-v0.1.0-windows-amd64' `
  'packaging/windows/MyHosts.iss'
```

运行生成的安装器并批准管理员提示。安装完成后，从开始菜单启动 **My Hosts**。安装器会出现在 Windows 设置的 **Installed apps** 中，并提供正常卸载入口。发布工作流会静默安装产物，运行 `my-hosts.exe --check-authorization` 验证受保护路径和授权会话，再执行卸载。

## 安装与授权安全边界

| 平台 | 应用或 worker | 授权机制 | 固定 Hosts 路径 |
| --- | --- | --- | --- |
| macOS | `/Applications/My Hosts.app` 内嵌固定用途 worker | 首次写入时在私有 root 临时目录校验内嵌 worker 的 SHA-256，再授权运行 | canonical `/etc/hosts` |
| Linux | 受保护的 `/usr/bin/my-hosts` | `pkexec` 启动内部会话模式 | `/etc/hosts` |
| Windows | 受保护的 `%ProgramFiles%\My Hosts\my-hosts.exe` | `ShellExecuteExW` 的 `runas` | `GetSystemDirectoryW()/drivers/etc/hosts` |

macOS 的授权脚本对临时目录中的 worker 校验 SHA-256，预期摘要来自运行中 GUI 的内嵌字节。Linux 和 Windows 在授权前及内部会话入口验证已安装可执行文件的身份与权限。

提权协议有版本和大小限制，拒绝未知字段，携带预期摘要与目标摘要。写入使用固定目标、同级锁、备份与恢复文件、原子替换和摘要读回。GUI 退出、连接断开或心跳超时会结束提权进程。响应丢失后的写入不会自动重试。

macOS 授权链路应从 DMG 安装后的 GUI 验证。第一次更改启用状态或保存已启用记录集时应出现系统授权提示，同一 GUI 生命周期内的后续写入应复用现有 session。退出后再次写入应重新授权。若授权启动在提示框出现前被 `SIGKILL`，应检查 endpoint security 日志。明确的进程执行阻止需要由安全策略负责人处理，不能通过解释器绕开。

## 发布验证要求

编译、测试、staging、打包、安装、启动、授权和 Hosts 写入是相互独立的验证门。发布前每个支持目标都应记录以下证据。

1. 编译器版本和 `--locked` 检查结果。
2. 原生 release build 与 staging 产物检查结果。
3. 原生 GUI 启动和基本交互结果。
4. 安装路径的所有者、权限、ACL 与签名结果。
5. 授权允许、拒绝、取消和会话复用结果。
6. 受控 Hosts 写入、摘要读回、外部冲突和备份轮换结果。
7. 中断后的事务恢复，以及测试后原始 Hosts 字节完全恢复的结果。

涉及安装、管理员凭据或真实 Hosts 的测试只能在明确授权的一次性环境中执行。测试前保存原始文件字节，测试后恢复并逐字节比较。成功读回 Hosts 不代表应用或操作系统已刷新 DNS 缓存。

## 研发注意点

- 新功能应优先复用现有 `Service`、`Session`、`Worker`、协议和平台边界，避免在桌面层复制领域逻辑。
- 系统 Hosts 视图只读。导入外部修改、重新应用记录集和打开文件位置应保持为明确操作。
- 修改提权协议时，需要同步检查编码、大小限制、未知字段、心跳、断线和重复写入语义。
- 修改 Hosts 替换逻辑时，需要覆盖并发锁、外部摘要冲突、权限和 metadata 保留、原子替换、目录 flush、备份轮换与读回。
- 修改 GPUI 交互时，需要验证加载态、空态、忙碌态、错误态、未保存草稿、关闭窗口和双语显示。
- staging 输出目录必须是新目录。工具会拒绝旧目录，以避免把陈旧文件误认为本次完成的载荷。
- `dist/` 和 `target/` 是本地产物，不应提交。
- 第三方许可证必须随原生载荷分发。gpui-kit 使用 Apache-2.0 许可证。
