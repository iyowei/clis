# snap 系统架构与跨平台后端设计

> 文档类型: 产品级设计
> 适用对象: 本仓维护者与 AI Agent
> 前置: [snap 产品文档入口](../README.md) / [Rust Workspace 治理与原生 CLI 工程标准](../../../../docs/designs/rust-workspace-governance.md)
> 关联决策: [ADR 0043](../adrs/0043-snap-frozen-overlay-and-dual-mode.md) / [ADR 0044](../adrs/0044-snap-two-tier-plugin-architecture.md) / [ADR 0045](../adrs/0045-snap-zero-load-presets-and-native-settings.md) / [ADR 0046](../adrs/0046-snap-zero-flicker-raw-pin-handover.md) / [ADR 0047](../adrs/0047-snap-sketch-sticker-annotations-and-loupe-v2.md) / [ADR 0048](../adrs/0048-snap-native-pin-scroll-ocr-and-lossless-formats.md) / [ADR 0049](../adrs/0049-snap-kernel-plugin-isolation-v6-closed-loop.md) / [ADR 0050](../adrs/0050-snap-warm-standby-export-queue-and-native-ui.md) / [ADR 0051](../adrs/0051-snap-rust-core-native-shell-and-c-abi-boundary.md) / [ADR 0053](../adrs/0053-snap-mmap-pixel-buffers-and-incremental-120hz-pipeline.md) / [ADR 0054](../adrs/0054-snap-defense-in-depth-ipc-ffi-and-process-lifecycle.md) / [ADR 0058](../adrs/0058-snap-live-transparent-overlay-and-freeze-on-lock.md)
> 实测基准与专项设计: [macOS 唤醒耗时、图像编码器与离线 OCR 实测基准](macos-latency-and-codec-benchmarks.md) / [性能、内存稳态与安全加固设计](performance-and-stability-hardening.md)

## 1. 产品定位与核心目标

`snap` 填补开源截图工具在**极致轻量化、跨三端一致性与原生可扩展性**之间的空白:

- **极客友好、默认零常驻**: 与 `skhd` / Shortcuts / Raycast / AutoHotkey / Hyprland 等外部热键调度器天然配合, 单次拉起进程、完成截取标注与导出后立刻退出, 平时 0% CPU 与 0 MB 内存占用;
- **三端统一体验**: 在 macOS、Windows 与 Linux (X11 / Wayland) 上提供一致的暗色遮罩、十字准星、窗口自动吸附高亮与浮动标注 Toolbar;
- **人机双面向**: 支持交互式框选与标注, 同时提供完整无头 CLI 参数与确定性 `--json` 信封, 便于脚本、工作流与 AI Agent 组合编排;
- **插件驱动核心与扩展**: 连「画箭头」「马赛克」等常用标注工具也直接构建在统一插件接口之上, 保证核心极简且外部生态可扩展。

## 2. 双运行模式架构

`snap` 用同一套内核逻辑承载两种启动形态:

| 运行模式                                               | 触发方式                               | 生命周期与内存特征                                                            | 适用人群                                 |
| ------------------------------------------------------ | -------------------------------------- | ----------------------------------------------------------------------------- | ---------------------------------------- |
| **单次 CLI 模式 (默认核心)**                           | 终端执行 `snap [--quick]` 或快捷键调用 | 瞬时启动 -> 抓屏 -> 交互/快速直出导出 -> 退出 (平时 0 常驻)                   | 极客用户、快捷键派、脚本与 AI Agent      |
| **独立零常驻子窗口 (`settings` / `history` / `_pin`)** | `snap settings` / `snap history` / Pin | 单次派生独立轻量窗口 (偏好设置 / 历史坞 / 置顶贴图), 关闭即退出 (平时 0 常驻) | 桌面截图钉图对照、历史回溯与即时参数调节 |
| **可选轻守护模式 (`snap daemon`, Phase 4)**            | 用户显式启动 `snap daemon`             | 单进程常驻 (低内存), 内置全局热键监听与可选窗口句柄预热                       | 不想单独配置第三方快捷键工具的桌面用户   |

无头自动化模式 (`--fullscreen` / `--region` / `--window`) 完全跳过 GUI 事件循环, 仅依赖抓屏与图像合成管线, 可在纯命令行或自动化流水线中毫秒级完成。

## 3. 核心交互引擎 (默认实时透视 + 按需锁帧冻结)

自 V8 ([ADR 0058](../adrs/0058-snap-live-transparent-overlay-and-freeze-on-lock.md)) 起, macOS 交互式截图默认采用**实时透视叠加层** (`CaptureMode::Live`, 持久化键 `captureMode`), 在点击、完成框选或悬停态首次按 `Enter` 时才原子锁帧切入冻结编辑画布; 保留 `--freeze` 模式 (及设置页切换 / 悬停 `F` 键原地冻帧) 兼顾右键菜单与 Tooltip 等失焦自动隐藏场景。非 macOS 平台运行时暂保持冻结模式 (`effective_live_preview` 返回 `false`)。

```text
快捷键触发 snap (默认 Live 模式; 传 --freeze 走启动即冻结)
   │
   ▼  (macOS warm_live 跳过启动抓屏与 4K 缓存分配, 实测 ~18ms)
1. 铺开透明实时透视层 (Hovering / DraggingSelection)
   ├── 仅查询 CoreGraphics 显示器拓扑与可见窗口 Z-order 栈 (悬停期每 350ms 轻量刷新)
   ├── 外部 45% 透明暗幕 (0x7300_0000), 吸附窗 / 框选内部镂空透传 (0x0100_0000, alpha=1/255 拦截点击)
   └── 跳过放大镜与毛玻璃模糊 (保持视频原生 120Hz 流畅度, 按 F 可原地冻帧)
   │
   ▼  (左键单击窗口 / 完成拖拽框选 / 悬停首次按 Enter; 若 --quick 则跳过编辑直接抓帧导出)
2. 原子锁帧冻结 (freeze_live_frame_now)
   ├── ScreenCaptureKit 排除自身窗口抓取干净帧 (Transparent 模式并行缓存 locked_isolated_window)
   ├── 切换 NSWindow / CAMetalLayer 为不透明冻结画布, 恢复放大镜与毛玻璃工具栏
   └── 选区内显示 1:1 清晰锁定帧 + 八向控制柄 + A/B 层插件 Toolbar + Undo/Redo 栈
   │
   ▼  (再次按 Enter 复制 / Shift+Enter 保存 / 触发 B 层动作插件 / Esc)
3. 合成导出与退出
   └── 优先复用锁帧时刻的 locked_isolated_window / 冻结帧 (防止标注期间视频帧漂移) -> 导出并退出
```

> 启动即冻结模式 (`--freeze` / 设置切换 `captureMode: "freeze"`) 仍沿用 [ADR 0043](../adrs/0043-snap-frozen-overlay-and-dual-mode.md) 的原子全屏预抓与 `SnapFastFreezeLayer` 零拷贝显露路径。

### 多屏异构 DPI 严格坐标隔离

三端多显示器混搭不同缩放率 (如 4K 200% 外接屏配 150% 内建屏) 是跨平台叠加层最易错位的根源。架构内部使用强类型新类型 (`Newtype`) 物理隔离三套坐标系, 禁止隐式 `f64`/`i32` 裸算术混用:

- `LogicalPt { x: f64, y: f64 }`: 窗口事件系统与显示器虚拟桌面布局使用的逻辑点坐标;
- `PhysicalPx { x: i32, y: i32 }`: 实际屏幕缓冲区像素索引、裁剪矩形与马赛克采样基准;
- `CanvasLocalPt { x: f32, y: f32 }`: 选区内部标注图元相对坐标 (独立于窗口缩放, 支持撤销与无损重绘)。

每个显示器在采集阶段同时锁定自身 `scale_factor` 与 `origin_logical` / `origin_physical`, 所有窗口吸附命中测试均先归一化到同一桌面虚拟坐标系后再映射到对应显示器局部缓冲。

## 4. 平台抽象层 (PAL) 与三端后端策略

所有操作系统差异被严格封装在核心 `pal` 模块的四个 Trait 边界之内, 上层选区状态机、Toolbar 调度与图像合成引擎不含任何 `#[cfg(target_os)]` 分支泄漏:

```text
+-------------------------------------------------------------------+
|               核心交互与插件引擎 (OS 无关纯 Rust)                  |
|  SelectionState / AnnotationHistory / ToolbarLayout / Compositor  |
+----+--------------------+--------------------+--------------------+
     |                    |                    |
     ▼                    ▼                    ▼
CaptureBackend      WindowEnumerator     OverlayHost / ClipboardBackend
```

### Rust 核心 vs 平台原生壳层职责边界 ([ADR 0051](../adrs/0051-snap-rust-core-native-shell-and-c-abi-boundary.md))

基于 Apple M5 Max 六项同算法压测 ([实测基准 §4](macos-latency-and-codec-benchmarks.md#4-rust-vs-swift-同算法六项性能压测与混合架构选型定论)), `snap` 明确划分跨端 Rust 核心与平台原生硬件/视觉薄壳的边界:

| 分层                       | 负责职责                                                                                                                                  | 技术栈与实测依据                                                                                                              | 严守边界                                                                                     |
| -------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------- |
| **Rust 跨端核心 (大脑)**   | CLI 契约、微内核状态机、18 插件隔离协议、标注场景图/Undo 栈、13 语种 i18n、并发队列调度、OCR 行归一化、长截图拼接、Windows/Linux 跨端算法 | 安全 Rust (`1.25x-2.73x` 于安全 Swift, 混编 `staticlib` 零 `0 KB / 0 ms` 运行时税)                                            | 保持零平台 `#[cfg]` 泄漏; 不再手写冗长原生 UI 或低效单线程 4K CPU 像素轮子                   |
| **平台原生硬件与视觉薄壳** | 原生设置窗与浮窗 UI、屏幕与单窗采集、4K 暗幕/模糊/缩图硬件加速、离线 OCR、系统级编解码与 TCC/窗口元数据                                   | macOS 优先 Swift / SwiftUI / CoreGraphics / Metal (`21x-48x`) / `vImage` (`2.81x`) / Vision / ImageIO; Windows/Linux 对称演进 | 仅做薄视图与硬件执行, 不复制业务状态与 i18n 真源; `otool -L` 100% 纯系统框架                 |
| **跨语言 FFI 边界**        | 高频 `60/120Hz` 交互/渲染/进度轮询状态同步 vs 低频设置快照                                                                                | **热路径一律 `#[repr(C)]` 扁平结构体/借用缓冲 (`7.5 ns/次`) + `state_version` 跳过**; 低频配置/命令可走 JSON (`26 us/次`)     | 严禁在 `60/120Hz` 热路径使用 `JSON-over-FFI`; 全部 `extern "C"` 入口须经 `catch_unwind` 守卫 |

### PAL 原生优先与去兜底演进原则

1. **PAL 原生优先**: 各平台热路径与核心采集能力 (macOS CoreGraphics / Metal / Vision / SwiftUI、Windows DXGI / WGC + `DWMWA_EXTENDED_FRAME_BOUNDS`、Linux Wayland `wlr-screencopy` / `xdg-desktop-portal` 与 X11 `XShm`) 第一优先用平台原生 API 实现;
2. **`xcap` 仅作跨端兜底**: 仅在尚未完成原生适配或碎片化桌面环境下临时兜底, 不得反向约束热路径性能与系统特性;
3. **100% 稳妥原生即彻底去兜底 + 行为对撞验收**: 只要某平台已能 100% 稳妥用原生实现覆盖 (不再需要 `xcap` 做最后兜底), 就通过 `[target.'cfg(...)'.dependencies]` 将该平台从 `xcap` 依赖中彻底移除; 每次从 `xcap` 迁移至原生前, 须对同一输入场景与 `xcap` 的最终输出行为 (像素、透明度、坐标、多屏元数据) 进行对撞比对, 确保等价或更优。

### 三端实现矩阵与演进路径

| 平台                | 屏幕像素抓取 (`CaptureBackend`)                                                               | 窗口列表与 Z-order (`WindowEnumerator`)                                                        | 置顶全屏遮罩 (`OverlayHost`)                                                                            | 关键边界与坑位                                                                                                 |
| ------------------- | --------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------- |
| **macOS**           | CoreGraphics `CGWindowListCreateImage` 热路径零拷贝直抓 (`ScreenCaptureKit` 仅作特定场景备选) | `CGWindowListCopyWindowInfo` (过滤透明系统层、桌面与自身进程)                                  | `winit` + `objc2` 调 AppKit: 设 `CGShieldingWindowLevel`, 加 `canJoinAllSpaces` + `fullScreenAuxiliary` | 首次须授「屏幕录制」权限 (`snap doctor` 自检并引导跳转系统设置); 刘海屏与全屏 Space 覆盖需依赖 AppKit 层级标志 |
| **Windows**         | `Windows.Graphics.Capture` (WGC) / `DXGI Desktop Duplication` (`windows` crate)               | `EnumWindows` + `DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)`                           | `winit` 无边框透明/置顶窗口, 显式开启 Per-Monitor DPI Awareness v2                                      | 必须用 `DWMWA_EXTENDED_FRAME_BOUNDS` 替换 `GetWindowRect` 消除 Windows 10/11 隐形阴影边框偏差                  |
| **Linux (X11)**     | `x11rb` + `MIT-SHM` 共享内存快速抓帧                                                          | `_NET_CLIENT_LIST_STACKING` + `_NET_WM_FRAME_EXTENTS`                                          | `winit` Override-Redirect 无边框全屏窗口                                                                | 需妥善处理多显示器 XRandR 偏移与合成器 (picom 等) 状态                                                         |
| **Linux (Wayland)** | wlroots 系优先 `wlr-screencopy`; GNOME/KDE 通用通道经 `ashpd` (XDG Desktop Portal)            | wlroots 系经混成器协议扩展; 通用 Portal 环境受隐私模型限制可能缺完整窗口栈, 自动降级为自由框选 | 优先 `wlr-layer-shell` (`overlay` 层锚定全输出边缘); 非 wlroots 桌面回退全屏提示窗口                    | Wayland 禁止客户端自行定位全局坐标或跨应用枚举窗口, `snap doctor` 明确报告当前会话能力集 (支持度分级)          |

**MVP 技术选型收敛原则**:

1. **三路并行采集与字体预加载 (`std::thread::scope`)**: 同步并发抓取全部显示器像素缓冲、可见窗口 `Z-order` 列表及按目标语种按需加载系统字体 (规避冷启动阻塞);
2. **先隐后显零抖动原子启动**: 全屏叠加窗口以 `with_visible(false)` 创建并在隐藏态完成无动画配置 (`NSWindowAnimationBehavior::None` + 目标屏幕尺寸), 待首帧 pixels `present()` 就绪后统一 `reveal` 置前, 消除 y 轴跳动与白屏闪烁;
3. **局部光学聚焦与精确控制**: 悬停窗口高亮沿用系统圆角半径 (`10pt`) 与柔光描边; 框选与拖动手柄期间实时维持光标角像素放大镜; Toolbar 支持按 `--preset` 动态裁剪与按需激活插件, 次级属性条提供 `Free` 滚轮无级尺寸控制与实时图标反馈;
4. **可插拔数学无损压缩管线 (`builtin.optimize`, `src/plugin/optimize.rs`)**: 内核 (`src/export.rs`) 仅保留 `OutputFormat`、Retina 2x->1x、1px 边框与零压缩标准快速编码; 启用 `builtin.optimize` 后按 `ExportOptimizePlugin` 契约调用 `oxipng` / `libwebp` / `libavif-sys` 执行数学无损优化 (`Balanced` / `Max`, 配置存于 `~/.config/snap/config.json`), 未启用时自动回退至内核标准直出;
5. **精选 13 语种零环境变量国际化与动态系统字体发现**: 聚焦 UN 五常、港澳繁体、日韩朝与中东共 13 个精选语种 (`Locale::ALL`; `system` 默认通过 `NSLocale.preferredLanguages()` 直读操作系统首选语言, 独立于无环境变量的快捷键拉起环境), `TextEngine` 运行时动态检索 `AssetData/PingFang.ttc` 等系统字体确保零缺字方块。

## 5. 渲染引擎与性能预算

| 指标                            | 目标基线                                   | 架构保障手段                                                                                                                            |
| ------------------------------- | ------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------- |
| 冷启动到首帧冻结遮罩呈现        | `< 100ms` (macOS / Windows 本机实测)       | 原生单二进制无解释器启动; `capture + window + font` 三路并发; 隐藏态完成第 0 帧渲染后原子显露                                           |
| 拖动十字准星 / 框选 / 标注帧率  | `>= 60fps` 无掉帧 (4K 悬停 `~1.6ms / 0 B`) | `CursorMoved` 合并为 VSync `request_redraw()`; 单遍 46% 暗幕直写 + 滑动窗口均值模糊 (`O(W*H)`) + 微 `subrect` 与字符字形缓存 (零堆分配) |
| 闲置常驻内存 (CLI / Pin / 设置) | `0 MB`                                     | 用完即焚退出 (`snap`, `snap settings` 与 `snap _pin` 均在关闭后立即退出进程)                                                            |
| 产物二进制体积 (Strip 后)       | `< 12 MB` (MVP)                            | 严控重型依赖, 不引入浏览器引擎、Qt/GTK 或脚本虚拟机                                                                                     |

为保持长期演进弹性, 绘制管线封装在独立 `Renderer` Trait 后, 未来若出现大规模实时高斯模糊或高刷动画特效需求, 可平滑增加 `wgpu` / `vello` 后端而不影响状态机与插件协议。

## 6. CLI 命令面与公共契约 (对齐 ADR 0028 / ADR 0031)

`snap` 从第一行代码起严格遵守仓内全部跨 CLI 公共契约:

| 命令形态                                                                               | 语义                                                                               | 支持 `--json`                                                                                           | 备注                                                                                                     |
| -------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------- |
| `snap [--live\|--freeze] [--preset <name>] [--plugins <csv>] [--no-plugins] [--quick]` | 启动交互式实时透视框选与标注流程 (`--freeze` 启动即冻结; `--quick` 跳过编辑器直出) | 否 (若误在非交互环境带 `--json` 调用且未给无头模式旗标, 立即报错返回 `NON_INTERACTIVE_UNSUPPORTED`)     | 兼容 `snap capture` 别名; 内置 `minimal` / `mosaic` / `full`; 悬停 `Enter` 锁帧进编辑, 二次 `Enter` 复制 |
| `snap settings`                                                                        | 拉起独立零常驻偏好设置窗口 (单实例前置复用、6 栏导航、视觉预览、权限检测)          | 否                                                                                                      | 交互界面中亦可经 `Cmd+,` 或右下角 `⌘,` 胶囊呼出                                                          |
| `snap history`                                                                         | 拉起独立零常驻毛玻璃截屏历史坞 (30 条 FIFO, Copy / Pin / 访达定位 / Delete)        | 否                                                                                                      | 仅当开启 `save_capture_history` 时写入磁盘, 交互窗内支持 `⌘H` 快速呼出                                   |
| `snap --fullscreen` / `--region x,y,w,h` / `--window <id>`                             | 无头静默抓屏并按所选预设/插件输出或复制 (启用 `builtin.optimize` 时执行无损压缩)   | 是 (`{ ok: true, mode, width, height, losslessPng, optimizePlugin, pngBytes, outputPath?, clipboard }`) | 零 GUI 窗口弹出, 适合脚本与 AI Agent                                                                     |
| `snap preset <list\|show <name>\|set <name> <csv>>`                                    | 查看或修改预设及其启用插件列表                                                     | 是                                                                                                      | 单一真源持久化至 `~/.config/snap/config.json`                                                            |
| `snap plugin <list\|inspect <id>\|enable\|disable>`                                    | 列出、审计并按预设启用/禁用内置与外部插件                                          | 是                                                                                                      | 便于用户按需激活或保持极简启动                                                                           |
| `snap perf [show\|clear\|enable\|disable]`                                             | 查看、清理或开关本地有界性能数据与瓶颈诊断 (`~/.config/snap/perf/`)                | 是 (`{ ok: true, enabled, totalRecords, summary, memory, breakdownByFormat, insights, recent }`)        | 零网络、零隐私, 硬顶 `<= 2 MiB`; 支持 `--limit`/`--since`/`--event` 过滤                                 |
| `snap doctor`                                                                          | 诊断屏幕录制权限、Wayland/X11 会话能力、剪贴板可用性与插件健康状态                 | 是                                                                                                      | 只读诊断, 返回结构化诊断项                                                                               |
| `snap lang [<code>\|system]`                                                           | 查看或切换持久化语言偏好 (13 语种 + `system`)                                      | 是 (`{ ok: true, locale, ... }`)                                                                        | 遵循 `--lang` > `SNAP_LANG` > `CLIS_LANG` > `config.json` > 系统首选语言                                 |
| `snap daemon` (Phase 4)                                                                | 启动可选轻守护监听全局热键                                                         | 视子命令 (`status` 支持)                                                                                | 前台或后台守护可选                                                                                       |
| `snap --version` / `-V` / `--help` / `-h`                                              | 输出版本与帮助 (80 列内、退出码表、`NO_COLOR=1` 零 ANSI)                           | 是 (`{ ok: true, version }` / `{ ok: true, help }`)                                                     | `--help` ≡ `-h`; 英文模式零 CJK                                                                          |

### 退出码约定

| 退出码 | 语义                                                          | `--json` `stderr` 错误码示例                             |
| ------ | ------------------------------------------------------------- | -------------------------------------------------------- |
| `0`    | 截取、复制、保存或查询成功                                    | (走 `stdout` 输出 `{ ok: true, ... }`)                   |
| `1`    | 运行期失败 (无屏幕录制权限、抓屏失败、写入失败、外部插件异常) | `PERMISSION_DENIED` / `CAPTURE_FAILED` / `PLUGIN_FAILED` |
| `2`    | 命令行参数或 `--region` 坐标非法                              | `INVALID_ARGUMENT`                                       |
| `130`  | 用户在交互中按 `Esc`、右键取消或收到 `SIGINT` 中断            | `CANCELLED`                                              |

## 7. 分阶段实施路线

| 阶段               | 核心范围                                                                                                           | 验收里程碑                                                                                                                                                                                           |
| ------------------ | ------------------------------------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Phase 1 (当前)** | 仓级 Rust ADR/Governance 文档 + `snap` 架构设计、插件协议与产品 ADR                                                | 全仓 `lint:refs` 与 `lint:examples` 绿灯, 零孤儿文档与排版违规                                                                                                                                       |
| **Phase 2**        | 仓根 `Cargo.toml` + Rust 门禁 (`scripts/lint-rust.ts` / `ci.ts` / `lefthook.yml`) + `packages/snap` macOS 交互 MVP | macOS 下 `snap` 启动冻结全屏遮罩 -> 十字准星 + 窗口自动吸附 -> 框选 -> 浮动 Toolbar 选「画箭头」与「马赛克」-> 复制进剪贴板/存 PNG 退出; 公共 CLI 契约 (`--help`/`--version`/`--lang`/`--json`) 全绿 |
| **Phase 3**        | 跨平台后端加固与外部插件宿主落地                                                                                   | Windows (WGC + DWM 边界) 与 Linux (X11 + Wayland 降级/layer-shell) 跑通三端 CI 构建与真机交互; B 层外部 CLI 插件协议与 A 层 WASM 画布插件沙箱上线                                                    |
| **Phase 4**        | 可选 `snap daemon` 轻守护与三端原生分发上线                                                                        | `tools.manifest.json` 接入原生二进制发布通道 (GitHub Releases 6 目标归档 + `SHA256SUMS` + Homebrew 原生 Formula + `install.{sh,ps1}`), 可选 `snap daemon` 热键常驻支持                               |

### V3 渲染引擎与架构演进 (`render/` 与 `scene/`)

- **GPU + 多核并行管线 (`src/render/`)**: macOS 优先直连 Metal `CAMetalLayer` (`BGRA8Unorm`, 三重缓冲 `maximumDrawableCount = 3`), 首帧启用 `presentsWithTransaction` 并在 `CATransaction::setDisableActions(true)` + `NSWindowStyleMask::Borderless` + `setMovable(false)` 约束下原子展现, 根除冷启动闪屏与窗口误拖拽; 非 Metal 平台与回退通道统一经 `DisplaySurface` 对接 `softbuffer`, 核心像素变换由 `rayon` 多核并行完成;
- **场景图与多形状透明通道 (`src/scene/`)**: `SceneHistory` 以命令模式 (`Add` / `Delete` / `Replace`) 统一管理标注生命周期, 支持 `Select` 工具 (`V`) 单选、Shift 多选、框选多选 (`Marquee`)、成组拖拽、Arrow 起止手柄拖拽及 `Backspace`/`Delete`/`Cmd+A`; `SelectionShape` 支持 `Rect` / `RoundedRect` / `Ellipse` / `Cloud` / `Stamp` / `Text` 裁剪并保留完整 PNG Alpha 透明通道;
- **原生视觉规范与快捷导出**: 交互背景采用纯中性黑 50% 半透明暗幕与 4pt 黑白交替虚线选区边框, `Space` 键支持拖拽框选实时平移, `Enter` 无损复制剪贴板、`Shift + Enter` 保存至系统默认 `Pictures` 目录;
- **严格的 macOS 单架构分包 (`scripts/package-macos.sh`, `scripts/install-snap.sh`)**: Apple Silicon (`aarch64-apple-darwin`) 与 Intel (`x86_64-apple-darwin`) 独立打包并通过 `lipo -info` 强制校验非 Universal 二进制。

### V4 体验精细化演进 (零加载预设、无闪移交与手绘贴纸引擎)

- **严格零加载运行时与原生 AppKit 偏好设置 ([ADR 0045](../adrs/0045-snap-zero-load-presets-and-native-settings.md))**: `LoadedPlugins` 对 10 项内置插件全部按需懒实例化 (`builtin.crosshair` 默认不开启) 并支持预设精确裁剪; macOS 偏好设置采用纯原生 `objc2-app-kit` 可自由缩放窗体 (`NSVisualEffectView` 侧边栏、`FlippedView`、`CreateNew` 内联预设页、切换语种保持滚动偏移)、`SettingsInstanceLock` 单实例复用与基于 `main_config_mtime()` 的实时热生效; 互动层通过 `WindowEvent::Ime` 与级别调整 (`level 100`) 支持 13 语种完整系统输入法与 CoreText RTL 渲染.
- **`SNAPRGBA` 硬件圆角无闪置顶贴图 ([ADR 0046](../adrs/0046-snap-zero-flicker-raw-pin-handover.md))**: `builtin.pin` 写入零压缩 `SNAPRGBA` 原始像素临时文件并仅在用户复制/落盘时延迟无损 PNG 编码; macOS 经两阶段 `CATransaction` (透明清底 + `kCACornerCurveContinuous` 连续圆角裁剪与 `invalidateShadow`) 与零动画显露后向父遮罩回传 `SNAP_PIN_READY` 再撤离遮罩, 根除卡顿、闪屏与直角漏角.
- **手绘贴纸标注、独立全量 Emoji 选择器与即时交互光标 ([ADR 0047](../adrs/0047-snap-sketch-sticker-annotations-and-loupe-v2.md))**: 新增 `render/sketch.rs` 锚点确定性手绘引擎 (纯白模切外描边 + 阴影) 与 `render/emoji.rs` (`AppleColorEmoji` 分桶缓存), 将 `builtin.sticker` (`K`) 与全量 Unicode Emoji 选择器 `builtin.emoji` (`E`, `emojis` 9 分类 + 搜索) 拆分独立; 次级工具条全量升级为纯矢量图标且绘图期间常驻可见, 所有标注支持边界缩放手柄与鼠标悬停即时 `Pointer`/`Grab`/方向性 `Resize` 光标切换.

### V5 多格式无损、真轮廓透明 Pin、离线 OCR 与滚动长截屏 ([ADR 0048](../adrs/0048-snap-native-pin-scroll-ocr-and-lossless-formats.md))

- **三格式无损优化与 Retina 2x->1x (`src/optimize.rs`)**: 支持 `PNG` (默认)、`AVIF` (`libavif-sys` Identity YUV444) 与 `WebP` (`libwebp` VP8L exact lossless) 三种数学 100% 像素级无损输出 (`--format <png|avif|webp>` 及设置面板全局配置), 并提供 `"将 Retina 2x 图自动缩为 1x"` 预乘 Alpha Lanczos3 导出重采样;
- **macOS 原生真轮廓透明 Pin (`src/pin_macos.rs`, `SNAPRGB2`)**: 非矩形镂空裁剪零底框、按透明通道实时计算系统真实轮廓阴影 (`invalidateShadow()`), 支持悬停右下/右上独立 `×` 关闭、未激活状态下滚轮居中缩放 (`0.25x..4.0x`) 与 `Shift`/`Option + 滚轮` 调透明度 (`0.15..1.0`) 及严格非级联 `Esc` 关闭;
- **100% 本地离线 OCR 与滚动长截屏 (`src/ocr.rs`, `src/scroll.rs`, `src/scroll_macos.rs`)**: 扩展至 12 项内置插件, 新增本地 Apple Vision `VNRecognizeTextRequest` 离线 OCR (`O`) 与支持固定顶底栏消除的滚动长图拼接 (`L`), 外置 8pt 穿透导框确保截取像素零污染;
- **Apple Squircle 图标、系统设置 `< | >` 导航与 HiDPI 圆角适配**: 新增渐变 Squircle `NSImage` 应用图标、双色梯度 SF Symbol 徽章、顶部 `< | >` 历史分段胶囊、笔记本物理圆角/安全区自适应窗口吸附框、`Highlight` 连续圆角滑块与 Skitch 旋转指向徽章 (`CalloutSticker`).

### V6 内核/插件严格隔离、闭环流转与原生毛玻璃体验 ([ADR 0049](../adrs/0049-snap-kernel-plugin-isolation-v6-closed-loop.md))

- **Strict Kernel-vs-Plugin 边界与 18 项内置插件 (`src/config.rs`, `src/export.rs`, `src/plugin/`)**: 选区 L 形圆角拐角 + 边中点胶囊手柄、1px 自适应对比边框 (`apply_1px_border_rgba`)、零压缩标准快速导出 (`encode_standard_image`)、`WindowBackgroundMode::Transparent` 默认窗口背景剔除 (`capture_isolated_window`) 以及 `AfterCaptureConfig` + `--quick` 批量快速流转归属轻量内核; 比例尺 (`builtin.aspect`)、图标边缘贴边 (`builtin.pixel_snap`, `F`)、实心/空心切换形状 (`ShapeAnnotate::filled`)、荧光马克笔 (`builtin.marker`, `D`)、自动递增序号贴纸 (`builtin.counter`, `N`)、背景虚化/渐变背衬 (`builtin.backdrop`, `W`) 与数学无损压缩保存 (`builtin.optimize`, `Shift+S`, `ExportOptimizePlugin`) 全部作为插件按需装载;
- **Pin 全量控制闭环与滚动权限主动引导 (`src/pin_macos.rs`, `src/scroll_macos.rs`)**: `PinWindow` 悬停展示顶部单关闭 `×`、居中缩放胶囊、右上透明切换与底部 `Copy` 按钮 (复制后保留 Pin 不消失), `$TMPDIR/snap-pins-<uid>/<pid>` 注册支持 `Esc` 一键关闭全部在屏 Pin; 滚动截长图启动即主动核验屏幕录制/辅助功能权限并弹出可交互毛玻璃引导条及「不再提示」持久化;
- **可选零磁盘历史坞与 6 栏毛玻璃系统设置 (`src/history.rs`, `src/history_macos.rs`, `src/settings_macos.rs`)**: `save_capture_history` 默认 `false` (关闭态零磁盘 I/O), 开启后按 30 条 FIFO 队列落盘并经 `snap history` (`⌘H`) 展平横向历史坞; `settings_macos.rs` 顶部铺设半透明 `NSVisualEffectMaterial::HeaderView` 浮于滚动内容之上, 新增 `After Capture` 流程页、`About` 权限页、1px 边框开关与窗口背景透明/壁纸对比预览卡。

### V7 极速热待机、后台无损队列、原生 SwiftUI 设置、内存稳态与纵深安全 ([ADR 0050](../adrs/0050-snap-warm-standby-export-queue-and-native-ui.md) / [ADR 0053](../adrs/0053-snap-mmap-pixel-buffers-and-incremental-120hz-pipeline.md) / [ADR 0054](../adrs/0054-snap-defense-in-depth-ipc-ffi-and-process-lifecycle.md), 详设见 [性能、内存稳态与安全加固设计](performance-and-stability-hardening.md))

- **macOS 零跨端兜底依赖 (`xcap`/`fontdue`/`arboard` 全撤出 macOS)、120Hz 增量渲染与 `<= 36ms` 极速热待机 (`Cargo.toml`, `src/pal/macos.rs`, `src/render/metal.rs`, `src/compositor.rs`, `src/scroll_macos.rs`, `src/warm.rs`, `src/overlay.rs`)**: `xcap`、`fontdue` 与 `arboard` 全部移至 `[target.'cfg(not(target_os = "macos"))'.dependencies]` 并精简 4 项冗余 `objc2-*` feature (macOS 剪贴板 100% 原生 `NSPasteboard`, 采集 100% CoreGraphics, 模糊/缩放 100% `Accelerate/vImage`, 快速 PNG 走 `ImageIO` `73.4ms`); 渲染层落地 120Hz 增量脏矩形合成 (6 帧 0-bit diff) + 精确磨砂背衬 LRU + 多屏 `MonitorDirtyMask` + `MmapU32Buffer`/`MmapU8Buffer` (`libc::mmap`/`munmap` 绕过 macOS 26/27 `xzone` `libmalloc` 缓存滞留) + `maximumDrawableCount = 2` + `DrawableDirtyTracker` + GPU `CALayer` Pin 窗; 热待机单次融合 `CATransaction` 显露实测中位数 **`23.7-28.3ms`** (`min 16.4-18.8ms`, `focus=100%`), 空闲内存收敛至 **`73-74 MB` (`-90.5%` vs `766 MB`, `0.0 MB` 唤醒增长)**;
- **插件化无损、缓存线程池与 `#[repr(C)]` 后台导出队列 (`src/export.rs`, `src/plugin/optimize.rs`, `src/export_queue.rs`, `macos/SnapExportHudUI.swift`)**: `builtin.optimize` 彻底抽离出内核并复用缓存 `rayon` 线程池 (由 `packages/snap/scripts/verify-release.sh` 静态守卫内核零 `oxipng` 泄漏), 历史记录落盘异步化, 后台队列 `snap _export-queue` 与 `NonActivatingHudPanel` (`canBecomeKey = false`, `.floating` `layer=3`, `stoleFocus = false`) 经 `#[repr(C)]` FFI 高频同步;
- **正统 Apple SwiftUI SDK 设置窗、macOS TCC 宿主指引与 17 轮安全加固 (`build.rs`, `macos/SnapSettingsUI.swift`, `src/settings_macos.rs`, `src/pal/macos.rs`, `src/pin_macos.rs`, `src/config.rs`)**: `build.rs` (macOS-only) 调 `xcrun swiftc -emit-library -static` 链接 `libclang_rt.osx.a` 与纯 Apple 系统框架 (`otool -L` 0 第三方动态库), 遵循 `0pt` 零布局跳变契约; 全仓经 17 轮审计收敛清零 `2 P0 + 4 P1 + 18 P2` (全路径 `O_NOFOLLOW` + `create_new(0o600)` + `symlink_metadata` 先于 `chmod`、有界配置/尺寸校验、子进程防僵尸回收与 AVIF/缓冲越界守卫, `162/162` Rust 单测 + `taut` 3 包 0 告警);
- **零拷贝 `RgbView` 4K OCR、无分配 `ScrollStitcher` 与防驱逐 `TextEngine` (`src/ocr.rs`, `src/scroll.rs`, `src/text.rs`, `src/plugin/marker.rs`)**: 大图 (`> 1800px`) 基于零拷贝 `RgbView` (`~83.5 MB`/次) 并行 2D 重叠瓦片识别并配视觉行合并与 `>= 字形 + ~1mm` 马克笔校准; `ScrollStitcher` 采用 slab 无中途重分配画布与并行行签名; `TextEngine` 隔离静态/动态缓存并在热待机空闲时自动裁剪。

### V8 默认实时透视叠加层与按需锁帧 ([ADR 0058](../adrs/0058-snap-live-transparent-overlay-and-freeze-on-lock.md))

- **透明实时透视层 (`src/config.rs`, `src/render/parallel.rs`, `src/render/metal.rs`, `src/compositor/`, `src/pal/macos/window.rs`, `src/overlay/warm_macos.rs`)**: `CaptureMode::Live` 设为默认 (持久化字段 `captureMode`, 命令行 `--live` / `--freeze` 互斥覆盖并经 `WarmTriggerRequest.captureMode` 透传); macOS 启动跳过抓屏与 `SnapFastFreezeLayer`, 以透明 `NSWindow` / `CAMetalLayer` 绘制 `0x7300_0000` 暗幕与 `0x0100_0000` (`alpha = 1/255`) 镂空透传区并每 350ms 轻量刷新窗口栈, 实测 `warm_live` 唤醒 **`18ms`** (`cap=0ms`), 悬停态跳过放大镜与模糊保持视频原生流畅;
- **锁帧冻结、悬停 `Enter` 一致性与防漂移 (`src/overlay/actions.rs`, `src/overlay/input.rs`)**: 悬停态首次按 `Enter` 与左键单击窗口一致, 默认 (`open_editor = true`) 调用 `freeze_live_frame_now` 并行抓取干净帧与 `locked_isolated_window` 后切入不透明编辑态, 二次 `Enter` 复制退出; `--quick` 或关闭 `open_editor` 时走 `capture_live_target_and_export` 直接导出; `compose_final_export_rgba` 优先复用 `locked_isolated_window` 避免标注后重抓导致视频帧漂移; 悬停态按 `F` 可原地冻帧, 按 `C`/`P`/`R`/`,`/`.`/`Cmd+A` 按需先锁帧; 设置页 (`src/settings_macos.rs`, `macos/SnapSettingsUI.swift`) 新增「默认捕获模式」切换。

## 8. 修订记录

| 日期       | 修订                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| ---------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 2026-12-18 | 初稿: 确立 `snap` 产品定位、双运行模式、冻结全屏引擎、多屏 DPI 隔离、三端 PAL、CLI 契约与分阶段路线 (对应 [ADR 0043](../adrs/0043-snap-frozen-overlay-and-dual-mode.md))                                                                                                                                                                                                                                                                                                                                |
| 2026-12-18 | V2 演进: 补充三路并发冷启动与隐藏首帧渲染、`oxipng` 无损压缩链路 (剪贴板+落盘)、31 语种零环境国际化、独立零常驻 `settings` / `pin` 窗口与 preset 动态插件裁剪契约                                                                                                                                                                                                                                                                                                                                       |
| 2026-12-18 | V3 演进: 引入 Metal `CAMetalLayer` + `rayon` 并行像素流水线、`NSWindow` 不可拖拽锁与零抖动首帧、纯黑暗幕/4pt 虚线选区、多形状透明 PNG 裁剪、标注多选命令历史、`builtin.highlight` 与单架构 macOS 分包                                                                                                                                                                                                                                                                                                   |
| 2026-12-18 | V4 演进: 沉淀 [ADR 0045](../adrs/0045-snap-zero-load-presets-and-native-settings.md)–[0047](../adrs/0047-snap-sketch-sticker-annotations-and-loupe-v2.md), 覆盖 10 项内置插件零加载 (`builtin.sticker` 与全量 `builtin.emoji` 拆分)、13 语种 IME 与 CoreText RTL、原生 AppKit 设置、硬件连续圆角无闪 Pin 移交、手绘纯图标工具条与标注缩放悬停光标                                                                                                                                                       |
| 2026-12-18 | V5 演进: 新增 [ADR 0048](../adrs/0048-snap-native-pin-scroll-ocr-and-lossless-formats.md), 交付 PNG/AVIF/WebP 比特无损优化、Retina 2x->1x 缩图、真轮廓透明 `Pin` (`SNAPRGB2`)、100% 本地离线 Vision OCR (`O`)、滚动长截屏 (`L`)、HiDPI 圆角适配、Skitch 指向贴纸与 Apple 原生设置图标/历史导航对齐                                                                                                                                                                                                      |
| 2026-12-18 | V6 演进: 新增 [ADR 0049](../adrs/0049-snap-kernel-plugin-isolation-v6-closed-loop.md), 落盘 18 项内置插件严格隔离 (含将无损压缩保存抽离为 `builtin.optimize` 插件与 `src/export.rs` 标准快传内核)、L 形/胶囊拖柄、`aspect`/`pixel_snap`/`marker`/`counter`/`backdrop` 与实心形状、透明窗口背景、1px 边框、`--quick` 与捕捉后动作、Pin 单清/Copy/Esc全关、滚动权限主动引导、默认关闭的 30 条 FIFO `snap history` 坞及 6 栏毛玻璃系统设置                                                                 |
| 2026-12-23 | 新增本地有界性能指标模块 (`src/perf.rs`) 与 `snap perf [show\|clear\|enable\|disable]` 命令, 采集热/冷唤醒分阶段耗时 (`ipc`/`capture`/`freeze`/`prep`/`queue_wait`/`surface`/`redraw`)、120Hz 帧耗时水塘采样与上传量 (`upload_avg_kb`)、`AxSnapStats`/`marker_ocr`/`isolated_window`/`history_io`/零 PII `external_plugin`、导出队列 (`queue_wait_ms`/`threads`) 与长图 (`frames_captured`/`frames_stitched`/`capture_avg_ms`) 及 macOS `phys_footprint` 内存足迹 (零网络、零 PII、`<= 2 MiB` 滚动限额) |
| 2026-12-24 | `warm.sock` 扩展 `capture_displays` 与 `capture_rect` 零落盘字节流代理协议 (`src/warm.rs`), 解决 macOS 27 `replayd` 同 inode 多进程 `SCScreenshotManager` 死锁/超时并让无头 `snap capture` 与 `snap _scroll` 共享单一预热 `ScreenCaptureKit` 宿主; 同期修复 `snapSckCaptureRect` 分数逻辑点 `sourceRect` 重采样变形 (`MAD=0.0000`) 并升级 `ScrollStitcher` 与 `scroll_macos.rs` 支持四向 (`↓`/`↑`/`→`/`←`) 双向拼接 (固定顶/底/左右栏剔除、有符号回滚去重与 `(mad, ov_mad)` 择优)                       |
| 2026-12-18 | V7 演进: 新增 [ADR 0050](../adrs/0050-snap-warm-standby-export-queue-and-native-ui.md) 与 [macOS 唤醒耗时、图像编码器与离线 OCR 实测基准](macos-latency-and-codec-benchmarks.md), 沉淀 Tier 1 零拷贝直抓 + Tier 2 `<= 36ms` 热待机、`snap _export-queue` 有界并发后台无损队列、正统 Apple SwiftUI 设置/HUD、macOS TCC 宿主自动识别及 4K 瓦片 OCR 与马克笔像素精修基准                                                                                                                                   |
| 2026-12-18 | PAL 治理补齐: 在第 4 节固化「PAL 原生优先 / `xcap` 仅作跨端兜底 / 100% 稳妥原生即按 `target.'cfg(...)'` 彻底移除 `xcap` 并执行像素/透明度/坐标/多屏元数据行为对撞验收」原则, 并在 V7 补录 macOS 100% 零 `xcap` 落地、窗口/元素精准吸附校准、`build.rs` 链接 `libclang_rt.osx.a`、SwiftUI `0pt` 零布局跳变、`NonActivatingHudPanel` 与 `verify-release.sh` 契约                                                                                                                                          |
| 2026-12-18 | 新增 [ADR 0051](../adrs/0051-snap-rust-core-native-shell-and-c-abi-boundary.md) 与第 4 节「Rust 核心 vs 平台原生壳层职责边界」表, 正式固化跨端 Rust 大脑 + 原生硬件/视觉薄壳 + `#[repr(C)]` 热边界分层架构                                                                                                                                                                                                                                                                                              |
| 2026-12-18 | 终验收收敛同步: V7 补齐 macOS 零兜底依赖 (`xcap`/`fontdue`/`arboard` 全撤出 macOS + 4 项 `objc2-*` 精简)、`MmapU32Buffer`/`MmapU8Buffer` 热待机 `73-74 MB` (`-90.5%`) 与 `23.7-28.3ms` 唤醒、120Hz 增量合成、`vImage`/`ImageIO`/`RgbView`/slab `ScrollStitcher`、`#[repr(C)]` HUD FFI 及 17 轮安全收敛 (`162/162` 单测 + `taut` 0 告警)                                                                                                                                                                 |
| 2026-12-27 | V8 演进: 新增 [ADR 0058](../adrs/0058-snap-live-transparent-overlay-and-freeze-on-lock.md), macOS 默认切换为实时透视透明叠加层 (`CaptureMode::Live` / `--live` / `--freeze` / 悬停 `F` 键冻帧, 实测 `warm_live` 唤醒 `18ms`), 悬停态首次 `Enter` 改为锁帧进编辑、二次 `Enter` 复制退出, 并以 `locked_isolated_window` 消除视频标注导出帧漂移 (`219/219` 单测全绿)                                                                                                                                       |
