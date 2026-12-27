# snap (跨平台原生截图 CLI 与产品文档)

> 文档类型: 产品级文档入口 (两级分层规则见[文档分层协议](../../../docs/designs/docs-layering.md) 与 [ADR 0042](../../../docs/adrs/0042-rust-workspace-and-native-cli-ecosystem.md))

`snap` 是基于 Rust 编写的开源跨平台 (macOS / Windows / Linux) 轻量截图与标注 CLI 工具: 通过**全局快捷键或命令行按需启动** (支持可选热待机模式), 默认以**实时透视叠加层** (macOS 透明窗口, 点击 / 框选 / 首次 `Enter` 按需锁帧冻结, 保留 `--freeze` 启动即冻结模式) 配合像素十字准星、窗口自动吸附高亮以及可扩展的双层浮动工具栏插件 (箭头、马赛克、外部 OCR/图床等自定义动作)。

## 技术栈与前置要求 (Prerequisites)

- **macOS 实现技术栈**:
  - Rust 核心引擎: `winit` / `Metal` / `tiny-skia` 与 18 个内置插件, 通过 `objc2` 与原生 FFI 直调 ScreenCaptureKit、CoreGraphics、CoreText、QuartzCore、Accelerate `vImage`、ImageIO、Vision、Accessibility 系统框架 (macOS 零 `xcap`/`fontdue`/`arboard` 依赖);
  - Swift 原生薄壳: `ScreenCaptureKit` 抓屏与全局快捷键桥接 (`SnapMacosBridge.swift`)、SwiftUI 原生偏好设置 (`SnapSettingsUI.swift`) 与 `#[repr(C)]` FFI 驱动的角落导出进度浮窗 (`SnapExportHudUI.swift`), 由 macOS-only `build.rs` 静态编入单一二进制, 运行时零第三方动态库。
- **macOS 运行时最低兼容 (Runtime Prerequisites)**:
  - 核心截图 (`ScreenCaptureKit` `SCScreenshotManager`) / 标注 / CLI / 热待机 / 原生 SwiftUI 偏好设置与导出 HUD: **macOS 14.0 (Sonoma)+** (`arm64` / `x86_64`);
  - 本地离线 OCR (`VNRecognizeTextRequest` Accurate, Vision Revision 3 中英混排): **macOS 14.0+**;
  - 系统权限: 屏幕录制 (**必需**, 授权给实际启动 `snap` 的宿主 `.app`, 如 `Ghostty.app` / `Karabiner-Console-User-Server.app`); 辅助功能 / 设备控制和数据访问 (**可选**, 仅 `Tab` 元素吸附与长截图自动滚动需要)。
- **源码构建依赖 (Build Prerequisites)**:
  - Rust Edition 2024 toolchain;
  - macOS 需安装 Xcode Command Line Tools (`xcrun swiftc` + macOS 14+ SDK, 仅 macOS 构建期调用, Linux / Windows 自动跳过)。

## 包内设计

| 文档                                                                                           | 一句话                                                                                                                                     |
| ---------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------ |
| [系统架构与跨平台后端设计](designs/snap-architecture.md)                                       | 产品定位、双运行模式、冻结全屏引擎、多屏 DPI 坐标、三端 PAL 后端、CLI 命令面与分阶段路线图                                                 |
| [双层 Toolbar 插件协议规范](designs/plugin-protocol.md)                                        | A 层交互画布插件 (`CanvasToolPlugin` / WASM DrawList, 含箭头与马赛克首版规约) 与 B 层外部 CLI 动作协议                                     |
| [macOS 唤醒耗时、图像编码器与离线 OCR 实测基准](designs/macos-latency-and-codec-benchmarks.md) | `<= 36ms` 唤醒耗时瀑布与裸机烤机、`ImageIO` 硬件媒体引擎与无损编码器选型、Apple Vision 4K 瓦片与马克笔像素精修、Rust vs Swift 六项性能压测 |
| [性能、内存稳态与安全加固设计](designs/performance-and-stability-hardening.md)                 | macOS `xzone` 匿名 `mmap` 像素缓冲、有序 GPU/WindowServer 卸载、120Hz 增量合成与多层安全加固                                               |

## 产品 ADR

| 编号                                                                        | 标题                                                                               | 状态   | 日期       |
| --------------------------------------------------------------------------- | ---------------------------------------------------------------------------------- | ------ | ---------- |
| [0043](adrs/0043-snap-frozen-overlay-and-dual-mode.md)                      | 采用冻结全屏画布、CPU 2D 矢量软渲染与 CLI 优先双运行模式                           | 已接受 | 2026-12-18 |
| [0044](adrs/0044-snap-two-tier-plugin-architecture.md)                      | Toolbar 插件拆分为 A 层画布交互接口与 B 层外部 CLI 动作协议                        | 已接受 | 2026-12-18 |
| [0045](adrs/0045-snap-zero-load-presets-and-native-settings.md)             | 预设驱动严格零加载、单实例原生偏好设置与精选 13 语种动态字体机制                   | 已接受 | 2026-12-18 |
| [0046](adrs/0046-snap-zero-flicker-raw-pin-handover.md)                     | 置顶贴图采用 SNAPRGBA 零压缩直传、延迟编码与两阶段 CATransaction 无闪移交          | 已接受 | 2026-12-18 |
| [0047](adrs/0047-snap-sketch-sticker-annotations-and-loupe-v2.md)           | 标注体系采用锚点确定性手绘引擎、贴纸白边阴影、原生 Emoji 缓存与双锚点放大镜        | 已接受 | 2026-12-18 |
| [0048](adrs/0048-snap-native-pin-scroll-ocr-and-lossless-formats.md)        | 多格式无损 (PNG/AVIF/WebP)、真轮廓透明贴图、本地离线 OCR、滚动截长图与原生视觉     | 已接受 | 2026-12-18 |
| [0049](adrs/0049-snap-kernel-plugin-isolation-v6-closed-loop.md)            | 内核/插件严格隔离、V6 闭环流转、独立历史坞与毛玻璃系统设置                         | 已接受 | 2026-12-18 |
| [0050](adrs/0050-snap-warm-standby-export-queue-and-native-ui.md)           | 极速热待机 (`<= 36ms`)、插件化异步无损队列、原生 SwiftUI 设置与 macOS TCC 宿主指引 | 已接受 | 2026-12-18 |
| [0051](adrs/0051-snap-rust-core-native-shell-and-c-abi-boundary.md)         | Rust 跨端确定性核心、平台原生硬件/视觉薄壳与 `#[repr(C)]` 热边界分层架构           | 已接受 | 2026-12-18 |
| [0053](adrs/0053-snap-mmap-pixel-buffers-and-incremental-120hz-pipeline.md) | 匿名 `mmap` 像素缓冲、有序 GPU/WindowServer 卸载与 120Hz 增量合成管线              | 已接受 | 2026-12-18 |
| [0054](adrs/0054-snap-defense-in-depth-ipc-ffi-and-process-lifecycle.md)    | 纵深安全、IPC/FS 隔离、有界 I/O 与长活子进程防僵尸契约                             | 已接受 | 2026-12-18 |
| [0058](adrs/0058-snap-live-transparent-overlay-and-freeze-on-lock.md)       | 默认切换为实时透视叠加层并按需锁帧冻结 (保留 `--freeze` 与悬停 `F` 键冻帧)         | 已接受 | 2026-12-27 |

## 关联入口

- 仓库级: [仓库文档总索引](../../../docs/README.md) / [仓级设计索引](../../../docs/designs/README.md) / [仓级 ADR 索引](../../../docs/adrs/README.md)
- Rust 治理标准: [Rust Workspace 治理与原生 CLI 工程标准](../../../docs/designs/rust-workspace-governance.md)
