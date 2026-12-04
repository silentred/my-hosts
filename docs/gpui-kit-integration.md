# gpui-kit 接入状态

GUI 框架由用户指定为 [longbridge/gpui-kit](https://github.com/longbridge/gpui-kit)。采用 Rust 原生界面；Rust 最低版本为 **1.100.1**。原有 hosts 核心、事务恢复和平台辅助程序继续使用。

## 当前证据

截至 2026-12-04，此执行环境尚未取得上游源码：

- GitHub 网页和原始 README 请求均在 HTTP 响应前失败。
- `gh api repos/longbridge/gpui-kit` 未能连接 GitHub API。
- 本地 Cargo 源码、归档、索引和 checkout 中未找到该项目。
- 用户提供了 HTTP `127.0.0.1:7897` 和 SOCKS5 `127.0.0.1:13659` 代理；两端口的连接均被执行沙箱以 `EPERM / Operation not permitted` 拒绝。没有证据证明代理本身不可用。

因此，目前不声明准确 crate 名称、版本、API、最低 Rust 版本、图形后端、六个平台的支持范围或原生打包方式。仓库 URL 也尚未通过 HTTP 结果确认重定向或更名；不得直接改用名称相近的组件库。

## 接入前必须核实的内容

取得可读取的官方源码或本地 checkout 后，在本文记录：

1. 仓库规范地址、固定 tag/commit、具体 Cargo package/import 名称。
2. 与 Rust 1.100.1 的兼容证据；若上游要求更高版本，先寻找符合项目最低版本要求的可用版本，不静默提高下限。
3. 官方最小程序和组件示例对应的窗口生命周期、输入框/多行编辑、按钮、列表、事件与后台任务接口。
4. Windows、Linux、macOS 的 x86_64/aarch64 编译、图形后端和运行支持证据；区分源码声明、CI 编译和真实运行。
5. 系统库、显示服务/GPU、字体、图标与资源打包要求，以及随包分发辅助程序的布局。
6. 上游支持的原生 UI 测试方法及构建、授权、写入和恢复的分平台验证结果。

## 已确定的本地边界

- `hosts-core`：RecordSet、解析合并、持久化、串行应用与恢复。
- `hosts-helper`：只操作固定系统 hosts 的短生命周期提权程序。
- `hosts-platform`：普通权限进程发起系统授权，并校验写入结果。
- `hosts-ui`：计划中的 Rust 界面状态与后台服务适配，可脱离图形环境测试。
- `hosts-desktop`：取得上游 API 证据后实现的实际 gpui-kit 原生窗口与组件。

界面状态测试不能替代真实 GUI 编译或运行。辅助程序构建成功也不表示桌面应用已经完成。详见[设计](superpowers/specs/2026-12-04-hosts-manager-design.md)、[实现计划](superpowers/plans/2026-12-04-hosts-manager.md)和[平台验证](platform-validation.md)。
