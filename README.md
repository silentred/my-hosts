# My Hosts

使用用户指定的 [gpui-kit](https://github.com/longbridge/gpui-kit) 构建的 Rust 原生 hosts 管理工具，目标覆盖 Windows、Linux、macOS 的 amd64 / arm64 六个组合。最低编译版本为 **Rust 1.100.1**，支持更高版本。

## 功能设计

- **Current**：只读展示实际系统 hosts。
- **RecordSet**：新建、编辑、重命名、删除、启用、关闭和优先级排序。
- 首次启动将原 hosts 完整复制到默认启用的 **Local**，并保留原始备份。
- 保存已启用的 Set 或切换启用状态后自动应用；同域名、同地址族按 Set 优先级覆盖，IPv4/IPv6 可并存。
- GUI 普通权限运行，写入通过固定用途辅助程序按需提权；错误、外部修改与中断都有明确恢复流程。

## 研发状态

hosts 解析合并、持久化和事务恢复核心已实现并完成测试与独立审查。平台辅助程序和授权适配正在完成审查修复。实际 gpui-kit 窗口与组件尚未接入：当前执行环境无法访问上游源码，也无法连接用户提供的本地代理，具体阻塞及接入要求见 [gpui-kit 接入状态](docs/gpui-kit-integration.md)。

六个平台是交付目标；目前的原生编译证据主要来自 macOS arm64，不能据此声称其他目标或 GUI 已验证。详见[平台验证记录](docs/platform-validation.md)。

## 已实现包的本地检查

```sh
rustc --version
cargo test --manifest-path crates/hosts-core/Cargo.toml --locked
cargo test --manifest-path crates/hosts-helper/Cargo.toml --locked
cargo test --manifest-path crates/hosts-platform/Cargo.toml --locked
cargo run --manifest-path crates/xtask/Cargo.toml -- helper --target aarch64-apple-darwin --release
```

将最后一条的 target 替换为所需 Rust target；构建需要对应工具链和系统依赖。产物位于 `dist/bin/<target>/`，这是打包输入，不表示辅助程序已安装到可安全提权执行的位置。自动化测试只使用临时文件，不修改真实系统 hosts。

## 文档

- [设计规范](docs/superpowers/specs/2026-12-04-hosts-manager-design.md)
- [实现计划](docs/superpowers/plans/2026-12-04-hosts-manager.md)
- [gpui-kit 接入状态](docs/gpui-kit-integration.md)
- [平台验证记录](docs/platform-validation.md)
