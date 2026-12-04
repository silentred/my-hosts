# gpui-kit 接入状态

GUI 框架由用户指定为 [longbridge/gpui-kit](https://github.com/longbridge/gpui-kit)。采用 Rust 原生界面；Rust 最低版本为 **1.100.1**。原有 hosts 核心、事务恢复和平台辅助程序继续使用。

## 当前证据

截至 2026-12-04，已核实用户提供的本地 checkout `/Users/jason/Desktop/projects/gpui-kit`：

- origin 为 `https://github.com/longbridge/gpui-kit`，固定 commit 为 `0cd3867e6f44e39b164b1eeb802a1fc970689b75`（`v0.12.0-61-g0cd3867e`）。
- `crates/kit` 中的 Cargo package 为 `gpui-kit` 0.12.0，Rust import 为 `gpui_kit`；重导出 GPUI、Base、Component 和 Assets。
- `crates/kit/Cargo.toml` 声明 `license = "Apache-2.0"`；仓库根 `LICENSE-APACHE` 是 Apache License 2.0 全文，`crates/base` 与 `crates/component` 也各自包含同名许可证。该固定 revision 未找到 upstream `NOTICE` 文件。
- 默认特性为 `gpui-pre, component, assets, x11, web-threads`；工作区固定 `gpui-pre = "=0.3.15"`。
- 上游未声明 MSRV，CI 使用 stable；本项目 Rust 1.100.1 兼容性仍须实际编译验证。
- 先前网络及本地代理连接被沙箱拒绝（EPERM）；本地源码解决 API 证据问题，但不证明所有传递依赖已缓存。

发布依赖固定上述 Git revision；依赖可解析后才由 Cargo 生成并提交 lockfile。当前不能伪造 lockfile 或校验和。开发者可用 Cargo 的本地 patch 指向 `gpui-kit/crates/kit`，但项目清单不把本机绝对路径作为唯一构建方式。

```toml
gpui-kit = { git = "https://github.com/longbridge/gpui-kit", rev = "0cd3867e6f44e39b164b1eeb802a1fc970689b75", version = "0.12.0" }
```

## 已核实的 API 与平台证据

以下源码位置均基于上述 commit：

- `examples/hello_world/src/main.rs`、`crates/kit/src/lib.rs`：`application().with_assets(gpui_kit::assets::Assets).run(...)`；先 `gpui_kit::init(cx)`，再 `open_window(WindowOptions::default(), cx, ...)`，后者挂载 Base Root。
- `examples/input/src/main.rs`：通过 `cx.new` 创建 `InputState`，保留 `cx.subscribe_in` 订阅，在 `InputEvent::Change` 更新草稿并 `cx.notify()`；呈现 `Input::new(&state)`。
- `examples/editor/src/main.rs`、`crates/component/src/input/editor.rs`：hosts 多行文本使用 `EditorState::new(window,cx).line_number(true).soft_wrap(false).default_value(text)` 和 `Editor::new(&state).readonly(readonly)`；`set_value(value,window,cx)` 不发 Change 事件并重置撤销历史，因此只在切换文档或明确重载时调用。
- `crates/kit/tests/rendering.rs`：`Button::new(...).label(...).on_click(...)`；列表使用 `ListDelegate` / `ListState` / `ListItem`。
- `crates/story/src/stories/progress_story.rs`、`crates/kit/tests/native_shutdown.rs`：持有 `Task<()>`，计时或后台工作完成后通过实体 update 回到 UI。桌面应用保留约 100ms 的 `spawn_in` 计时任务，只在 UI 线程用 `Worker::try_recv` 接收现成响应，不在事件循环等待或 join。
- `crates/base/src/otp_input.rs`：`cx.observe_window_activation` 的订阅必须保留；应用在窗口重新激活时触发 typed refresh，Session 保留未保存 draft。
- `crates/story/src/stories/command_story.rs`：按平台注册 `KeyBinding`，应用提供 Ctrl/Cmd+S 和 Alt+上/下移动优先级。
- `crates/story/src/stories/list_story.rs`：`on_drag` / `on_drop` 使用 typed drag value；应用拖放只形成完整 `Reorder { ids }`，最终优先级与空输出规则仍由 coordinator 判断。
- `crates/component/src/switch.rs`：`Switch` 是 controlled value，`on_change` 仅提交 `Session::begin_toggle`，不乐观修改 snapshot。
- `crates/component/src/theme/mod.rs`：默认 Light；修改主题使用 `Theme::update`。`crates/assets/README.md`：默认 Assets 嵌入 101 个图标，不注册会导致组件图标空白。
- `.github/workflows/ci.yml`：原生测试矩阵为 macOS arm64、Linux x86_64、Windows x86_64；`release-shell.yml` 另有 macOS x86_64 构建。未找到 Linux arm64、Windows arm64 的上游矩阵证据；六目标产品要求保持不变。
- `script/install-linux.sh`：Ubuntu 24.04，依赖 fontconfig、Wayland/X11、OpenSSL、zstd、ALSA、Vulkan；渲染测试使用 macOS Metal 或 Linux WGPU，Linux CI 安装 Mesa Vulkan 驱动。
- `test-support` 特性提供 GPUI 测试支持；无显示测试不能替代真实窗口和提权验证。
- 上游打包工作流只覆盖 gpui-shell，没有消费应用的安装器生成接口；本项目需单独实现安装包及保护 helper 的安装边界。
- 分发桌面应用时必须在安装包/随附第三方许可证中包含 Apache-2.0 许可证副本，保留 upstream 源码及嵌入资源中的版权、专利、商标和 attribution notice；若未来固定 revision 新增 `NOTICE`，还必须按 Apache-2.0 第 4 节把其可读 attribution 一并分发。修改过的 upstream 文件需要显著标注修改。本项目当前只依赖固定 Git revision，没有把 upstream 源码修改后重新发布，但 Assets 会嵌入应用，因此发布物仍须携带相应第三方许可证。

## 尚未解除的验证阻塞

对本地 checkout 执行隔离的 `cargo metadata --offline`（使用可写临时 CARGO_HOME 和 target 目录）时，首个缺失包为 crates.io 的 **gpui-pre**。因此依赖图尚不能完整解析，不能生成可信应用 lockfile，也不能声称 GUI 已编译或 Rust 1.100.1 兼容性已通过。

Kit 源码可核实 `observe_window_activation`、快捷键 actions/KeyBinding 和行拖放；但只有关闭后的 `on_window_closed` 以及 Linux 自绘标题栏关闭回调。跨平台原生关闭前拦截尚需 GPUI-pre 源码核实。未保存草稿的 OS 关闭确认仍是待完成验收项，不能以应用内退出按钮替代后宣称完整支持。

本项目 `hosts-desktop` 的发布清单使用上述 Git revision。2026-12-04 对该清单运行 `cargo metadata --offline` 时，Cargo 因离线模式不能 checkout 该 Git source 而在编译前停止；本地 upstream checkout 自身的隔离 metadata 又因 crates.io `gpui-pre = 0.3.15` 未缓存而停止。代理/GitHub/crates.io 连接被沙箱以 `EPERM` 拒绝。因此目前只有 rustfmt 语法解析和独立路径逻辑测试证据，**没有** GUI typecheck、native test、真实窗口 smoke、MSRV 或 lockfile 证据。

## 已实现的桌面边界

`crates/hosts-desktop` 现在包含真实 gpui-kit 应用源码，而不是 Web/mock 前端：

- 使用 `application().with_assets(gpui_kit::assets::Assets)`、`gpui_kit::init` 和 `gpui_kit::open_window` 启动带 Base Root 的窗口。
- 两栏布局固定显示 Current 与有序 RecordSets；初次初始化导入的 Set 名称为 Local。支持选择、创建、重命名、保存、删除确认、启停 switch、拖放以及 Alt+上/下键排序。
- 右侧复用一个有行号且关闭 soft-wrap 的 `EditorState`。Current 和失败导入原文的恢复预览只读；RecordSet 在 active request/授权等待期间只读。恢复操作先创建一个 disabled `Recovered import` RecordSet，等待成功快照确认其新 ID，再选择它并把原文写入 Session draft 供修正；不会自动保存或应用无效内容。只有文档键或内容真正变化时调用 `set_value`，避免每次 render 清空 undo。
- 编辑器同步同时比较 document key 与 `EditorState::value()` 的实时文本，而不是只信任上次 projection cache；因此保存成功、保存失败和 dirty-confirm save 响应在可见文本未变时不会调用 `set_value` 清空 undo，切换到不同文档时即使文本相同仍会正确重置边界。
- diagnostics 与 override winner/loser 来源显示在编辑器下方；busy、stale、sync status 和 structured error 保持可见。
- 只有匹配 `Session::active_request_id` 的 Worker response 才能改变 import recovery、pending recovery、错误或 editor projection；stale completion 在任何桌面副作用前即被忽略。Worker channel 断开会用 active ID 完成当前 Session request 并解除 busy，保留更具体的启动错误，且清理同 ID 的 pending recovery。
- 拖放行默认插到目标行之前，列表末尾另有 typed terminal drop target，因此第一项和中间项都能移动到最后；无效、同项和已在末尾的 drop 不提交 reorder。
- 所有修改都先经过现有 `Session` 生成带 revision/confirmation 的 typed command，再交给单一 `Worker`。完成响应只由保留的 UI task 在 UI 线程应用；Session 拒绝 stale response。
- `Worker::spawn_with` 在后台解析 private app-data 路径、打开 Store、创建 Service、恢复事务并读取初始 Current。UI 线程不执行这些步骤。
- 桌面 `HostsAccess` 可直接读取固定 production hosts path，但只在 `apply` 内从固定安装位置构造并验证 `SystemHosts`。因此未安装 helper 时仍可启动、查看 Current 和维护尚不触发 apply 的本地状态；任何实际 apply 都不能绕过 helper 校验。
- private app-data 路径遵循 macOS `~/Library/Application Support/My Hosts`、Linux `$XDG_DATA_HOME/my-hosts`（仅绝对值，否则回退 `~/.local/share/my-hosts`）和 Windows `%LOCALAPPDATA%\My Hosts`。缺失、空或相对的必需根路径会失败，避免相对当前目录持久化。
- helper 仅解析为平台验证文档中的保护位置：macOS `/Library/PrivilegedHelperTools/com.my-hosts.hosts-helper`、Linux `/usr/libexec/my-hosts/hosts-helper`、Windows `%ProgramFiles%\My Hosts\hosts-helper.exe`。保护属性继续由 `SystemHosts` 在 apply 时验证。
- 应用内“退出”和快捷键使用 `Session::request_close` 的保存/丢弃/取消流程；保存成功后才 `cx.quit()`。`on_window_closed` 只处理窗口已关闭后的进程退出，不能提供原生关闭前确认，验收缺口保持公开。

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
- `hosts-desktop`：已提供基于上述源码 API 的 gpui-kit 原生窗口、typed Session/Worker 接线和固定路径边界；依赖解析、编译、真实窗口、原生关闭前确认及六目标验证仍待解除环境/API 阻塞。

界面状态测试不能替代真实 GUI 编译或运行。辅助程序构建成功也不表示桌面应用已经完成。详见[设计](superpowers/specs/2026-12-04-hosts-manager-design.md)、[实现计划](superpowers/plans/2026-12-04-hosts-manager.md)和[平台验证](platform-validation.md)。
