# 开发指南

本文面向参与 My Hosts 开发、测试和发布验证的研发人员。产品概念、界面行为和用户操作见[设计说明](design_cn.md)。

## 技术基线

- Rust 最低版本为 1.100.1，CI 同时使用 1.100.1 和当前 stable。
- Rust edition 为 2024。
- 桌面 GUI 使用 gpui-kit 0.12.0，固定到提交 `0cd3867e6f44e39b164b1eeb802a1fc970689b75`。
- 每个 crate 独立维护清单和 lockfile。常规命令应通过 `--manifest-path` 指定包，并使用 `--locked`。
- 目标平台为 Windows、Linux 和 macOS 的 x86_64、arm64。CI 为这六个目标配置了对应架构的原生 runner。
- 发布载荷只有一个桌面可执行文件。它同时提供普通用户 GUI 和受控的内部提权会话入口。

## 组件职责

| 组件 | 职责 | 边界 |
| --- | --- | --- |
| `hosts-core` | Hosts 解析、合并与优先级、领域模型、配置存储、事务恢复、摘要校验和服务编排 | 不依赖 GUI，不负责系统授权 |
| `hosts-helper` | 固定用途的提权会话协议、请求校验、心跳、Hosts 安全替换和读回 | 协议不接收任意路径或任意命令 |
| `hosts-platform` | 校验受保护的已安装程序，调用系统授权机制，复用提权会话 | 只操作操作系统固定的 Hosts 路径 |
| `hosts-ui` | 与 GUI 框架无关的会话、选择、草稿、确认流程和后台 worker 状态 | 不渲染控件，不直接访问系统 Hosts |
| `hosts-desktop` | gpui-kit 桌面界面、本地化、编辑器、对话框、系统 Hosts 视图、程序入口 | `e2e` feature 只允许临时 fixture 模式 |
| `xtask` | 检查二进制格式和架构，生成原生安装载荷，复制第三方许可证 | staging 不安装、不提权、不签名，也不启动应用 |

保存已启用记录集、且合并结果需要写盘时，各组件按以下顺序协作。

```text
GPUI 事件
  -> hosts-ui Session / Worker
  -> hosts-core Service
  -> hosts-platform SystemHosts
  -> hosts-helper 提权会话
  -> 固定 Hosts 文件原子替换与摘要读回
  -> 本地配置提交
```

启用中的记录集需要写入系统 Hosts。应用先完成系统文件读回，再提交本地配置。授权取消、外部文件冲突、连接中断或摘要不一致都不能被当作成功。禁用记录集的内容变更只保存本地配置。

## 本地开发与检查

下面的命令均从仓库根目录运行。启动桌面 GUI 可直接使用普通用户权限：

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

截至 2026-12-10，Apple Silicon macOS 上已使用 Rust 1.100.1 跑通五个非桌面包的测试、桌面端 50 项测试和 macOS E2E 脚本自检。桌面预览已启动过，未签名安装包已生成并检查过载荷。本机缺少自动化运行器的辅助功能权限，原生 AX 交互仍待验证。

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

## CI 与目标平台

项目的 CI 验证矩阵在以下原生 self-hosted runner 上使用 Rust 1.100.1 和 stable。

| Target | Runner 标签 |
| --- | --- |
| `x86_64-pc-windows-msvc` | `my-hosts-windows-x64` |
| `aarch64-pc-windows-msvc` | `my-hosts-windows-arm64` |
| `x86_64-unknown-linux-gnu` | `my-hosts-linux-x64` |
| `aarch64-unknown-linux-gnu` | `my-hosts-linux-arm64` |
| `x86_64-apple-darwin` | `my-hosts-macos-x64` |
| `aarch64-apple-darwin` | `my-hosts-macos-arm64` |

每个目标运行各包的格式检查、锁定测试和 Clippy，并构建桌面版 release 二进制。stable runner 额外生成 staging 载荷。macOS 还检查 Accessibility harness 和旧安装迁移脚本。Linux 从原生二进制推导运行时依赖。

来自 fork 的 pull request 在分配 self-hosted runner 前被跳过。工作流不使用 `pull_request_target`。CI 采用固定 commit 的 GitHub Actions，更新引用时需要重新核对来源。

CI 通过只说明对应任务执行成功。它不证明原生窗口可用、安装路径安全、授权行为正确、签名有效或真实 Hosts 写入成功。

Linux runner 需要 gpui-kit 的原生构建依赖，以及 `dpkg-dev` 和 `dpkg-deb`。原生启动验证还需要 Wayland 或 X11 会话、字体、GPU/Vulkan 支持和 polkit agent。macOS runner 需要对应 SDK、Xcode Command Line Tools、`pkgbuild` 和 `pkgutil`。Windows runner 需要对应架构的 MSVC 工具链。

## Staging 与打包

`xtask stage` 只接受六个受支持 target。它拒绝不存在的文件、符号链接、错误格式、错误架构、fat Mach-O 和已存在的输出目录。它识别 ELF64、thin Mach-O 64 和 PE/COFF 的 x86_64、arm64 头部。

下列示例使用 Cargo 的默认输出目录。如果设置了 `CARGO_TARGET_DIR`，请将 `--desktop` 指向该目录下对应 target 的 release 二进制。每次打包都使用未启用 `e2e` 的构建和新的 staging 目录。

### macOS

```sh
cargo build --manifest-path crates/hosts-desktop/Cargo.toml \
  --locked --release --target aarch64-apple-darwin

cargo run --manifest-path crates/xtask/Cargo.toml --locked -- stage \
  --target aarch64-apple-darwin \
  --desktop crates/hosts-desktop/target/aarch64-apple-darwin/release/hosts-desktop \
  --out dist/stage/aarch64-apple-darwin \
  --version 0.1.0

pkgbuild --root dist/stage/aarch64-apple-darwin/root \
  --component-plist packaging/macos/components.plist \
  --scripts packaging/macos/scripts \
  --identifier com.my-hosts.installer --version 0.1.0 \
  --install-location / --ownership recommended \
  dist/my-hosts-aarch64-apple-darwin.pkg

pkgutil --payload-files dist/my-hosts-aarch64-apple-darwin.pkg
```

必须保留 `--component-plist` 和 `--scripts`。前者禁止 bundle relocation，后者负责受控的旧版本迁移。生成的本地包未签名，正式分发仍需签名和 notarization。

只有需要验证正式安装和提权链路时，才在明确授权的一次性机器上执行安装。

```sh
sudo /usr/sbin/installer \
  -pkg dist/my-hosts-aarch64-apple-darwin.pkg -target /
stat -f '%Su %Sg %Sp %N' \
  '/Library/Application Support/My Hosts/My Hosts.app/Contents/MacOS/my-hosts'
open '/Applications/My Hosts.app'
```

真实 bundle 安装在 `/Library/Application Support/My Hosts/My Hosts.app`。`/Applications/My Hosts.app` 是相对符号链接，只负责普通启动。`/Applications` 的常规权限不能作为提权可执行文件的信任根。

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

Windows staging 生成 `dist/stage/<target>/My Hosts/`，其中包含 `my-hosts.exe` 和第三方许可证。正式安装器需要把目录放入 `%ProgramFiles%`，建立 Administrators/SYSTEM 所有且普通用户不可写的 DACL，并完成发布者签名。安装器选型、ACL 实现和受保护安装测试仍是发布前工作。

## 安装与授权安全边界

| 平台 | 受保护可执行文件 | 授权机制 | 固定 Hosts 路径 |
| --- | --- | --- | --- |
| macOS | `/Library/Application Support/My Hosts/My Hosts.app/Contents/MacOS/my-hosts` | `osascript` 启动内部会话模式 | canonical `/etc/hosts` |
| Linux | `/usr/bin/my-hosts` | `pkexec` 启动内部会话模式 | `/etc/hosts` |
| Windows | `%ProgramFiles%\My Hosts\my-hosts.exe` | `ShellExecuteExW` 的 `runas` | `GetSystemDirectoryW()/drivers/etc/hosts` |

授权前和内部会话入口都会重新验证可执行文件。用户所有、可写、符号链接、reparse point、hardlink、不安全祖先目录或文件身份变化都会被拒绝。macOS 还检查可能授予修改权限的 extended ACL。

提权协议有版本和大小限制，拒绝未知字段，携带预期摘要与目标摘要。写入使用固定目标、同级锁、备份与恢复文件、原子替换和摘要读回。GUI 退出、连接断开或心跳超时会结束提权进程。响应丢失后的写入不会自动重试。

`hosts-desktop --check-authorization` 可验证已安装应用的授权启动和会话复用。该命令会显示系统授权提示，但不会发送 Apply 请求或写入 Hosts。

```sh
'/Library/Application Support/My Hosts/My Hosts.app/Contents/MacOS/my-hosts' \
  --check-authorization
```

若 macOS 授权启动在提示框出现前被 `SIGKILL`，应检查 endpoint security 日志。明确的进程执行阻止需要由安全策略负责人处理，不能通过解释器绕开。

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
