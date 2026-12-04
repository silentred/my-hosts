# gpui-kit 接入状态

GUI 框架由用户指定为 [longbridge/gpui-kit](https://github.com/longbridge/gpui-kit)。采用 Rust 原生界面；Rust 最低版本为 **1.100.1**。原有 hosts 核心、事务恢复和平台辅助程序继续使用。

## 当前证据

截至 2026-12-04，已核实用户提供的本地 checkout `/Users/jason/Desktop/projects/gpui-kit`：

- origin 为 `https://github.com/longbridge/gpui-kit`，固定 commit 为 `0cd3867e6f44e39b164b1eeb802a1fc970689b75`（`v0.12.0-61-g0cd3867e`）。
- `crates/kit` 中的 Cargo package 为 `gpui-kit` 0.12.0，Rust import 为 `gpui_kit`；重导出 GPUI、Base、Component 和 Assets。
- 默认特性为 `gpui-pre, component, assets, x11, web-threads`；工作区固定 `gpui-pre = "=0.3.15"`。
- 上游未声明 MSRV，CI 使用 stable；本项目 Rust 1.100.1 兼容性仍须实际编译验证。
- 先前网络及本地代理连接被沙箱拒绝（EPERM）；本地源码解决 API 证据问题，但不证明所有传递依赖已缓存。

发布依赖固定上述 Git revision，并提交 Cargo 生成的 lockfile；开发可使用指向 `gpui-kit/crates/kit` 的相对路径覆盖，不将本机绝对路径作为唯一构建方式。

```toml
gpui-kit = { git = "https://github.com/longbridge/gpui-kit", rev = "0cd3867e6f44e39b164b1eeb802a1fc970689b75", version = "0.12.0" }
```

## 已核实的 API 与平台证据

以下源码位置均基于上述 commit：

- `examples/hello_world/src/main.rs`、`crates/kit/src/lib.rs`：`application().with_assets(gpui_kit::assets::Assets).run(...)`；先 `gpui_kit::init(cx)`，再 `open_window(WindowOptions::default(), cx, ...)`，后者挂载 Base Root。
- `examples/input/src/main.rs`：通过 `cx.new` 创建 `InputState`，保留 `cx.subscribe_in` 订阅，在 `InputEvent::Change` 更新草稿并 `cx.notify()`；呈现 `Input::new(&state)`。
- `examples/editor/src/main.rs`、`crates/component/src/input/editor.rs`：hosts 多行文本使用 `EditorState::new(window,cx).line_number(true).soft_wrap(false).default_value(text)` 和 `Editor::new(&state).readonly(readonly)`；`set_value(value,window,cx)` 不发 Change 事件并重置撤销历史，因此只在切换文档或明确重载时调用。
- `crates/kit/tests/rendering.rs`：`Button::new(...).label(...).on_click(...)`；列表使用 `ListDelegate` / `ListState` / `ListItem`。
- `crates/story/src/stories/progress_story.rs`、`crates/kit/tests/native_shutdown.rs`：持有 `Task<()>`，后台执行阻塞工作，完成后通过实体 update 回到 UI。关闭拦截的具体接线仍需按源码核实。
- `crates/component/src/theme/mod.rs`：默认 Light；修改主题使用 `Theme::update`。`crates/assets/README.md`：默认 Assets 嵌入 101 个图标，不注册会导致组件图标空白。
- `.github/workflows/ci.yml`：原生测试矩阵为 macOS arm64、Linux x86_64、Windows x86_64；`release-shell.yml` 另有 macOS x86_64 构建。未找到 Linux arm64、Windows arm64 的上游矩阵证据；六目标产品要求保持不变。
- `script/install-linux.sh`：Ubuntu 24.04，依赖 fontconfig、Wayland/X11、OpenSSL、zstd、ALSA、Vulkan；渲染测试使用 macOS Metal 或 Linux WGPU，Linux CI 安装 Mesa Vulkan 驱动。
- `test-support` 特性提供 GPUI 测试支持；无显示测试不能替代真实窗口和提权验证。
- 上游打包工作流只覆盖 gpui-shell，没有消费应用的安装器生成接口；本项目需单独实现安装包及保护 helper 的安装边界。

## 尚未解除的验证阻塞

对本地 checkout 执行隔离的 `cargo metadata --offline`（使用可写临时 CARGO_HOME 和 target 目录）时，首个缺失包为 crates.io 的 **gpui-pre**。因此依赖图尚不能完整解析，不能生成可信应用 lockfile，也不能声称 GUI 已编译或 Rust 1.100.1 兼容性已通过。

Kit 源码可核实 `observe_window_activation`、快捷键 actions/KeyBinding 和行拖放；但只有关闭后的 `on_window_closed` 以及 Linux 自绘标题栏关闭回调。跨平台原生关闭前拦截尚需 GPUI-pre 源码核实。未保存草稿的 OS 关闭确认仍是待完成验收项，不能以应用内退出按钮替代后宣称完整支持。

## 接入前必须核实的内容

接入过程中继续补齐：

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
- `hosts-desktop`：基于已核实上游 API 实现的实际 gpui-kit 原生窗口与组件，尚待实现和编译验证。

界面状态测试不能替代真实 GUI 编译或运行。辅助程序构建成功也不表示桌面应用已经完成。详见[设计](superpowers/specs/2026-12-04-hosts-manager-design.md)、[实现计划](superpowers/plans/2026-12-04-hosts-manager.md)和[平台验证](platform-validation.md)。
