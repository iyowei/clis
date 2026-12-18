# ADR 0051: `snap` 采用「Rust 跨端确定性核心 + 平台原生硬件/视觉薄壳 + `#[repr(C)]` 热边界」分层架构

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-18
> **决策者**: 沈委
> **标签**: [产品, 架构, 性能, FFI, 跨平台, macOS]
> **影响范围**: packages/snap

---

## 上下文与问题 (Context & Problem)

随着 `snap` 在 macOS 上引入 SwiftUI 设置窗与角落导出 HUD (`build.rs` + `macos/*.swift`)、Metal 渲染、CoreGraphics 零拷贝直抓与 Apple Vision 离线 OCR ([ADR 0050](0050-snap-warm-standby-export-queue-and-native-ui.md)), 团队面临一个根本性技术栈抉择:

> 应当坚持 **纯 Rust (`objc2` 手写平台 UI)**、倒向 **纯 Swift (单端重写)**, 还是正式确立 **Rust + 原生平台薄壳 (Swift/Apple SDK 等) 混合架构**, 以及跨语言边界如何划分才不付出性能与维护代价?

为避免主观争论, 我们在 Apple M5 Max (`ARM64_T6050`, macOS 27.2.1 `arm64`) 上完成了 6 组覆盖像素带宽、模糊/抗锯齿、滚动拼接/OCR 聚类、PNG/LZ77 比特流、GUI 冷启/体积/物理内存与 FFI/硬件加速的同算法压测 (全部通过 64 位 FNV-1a 比特校验和验证, 完整数据见 [macOS 唤醒耗时、图像编码器与离线 OCR 实测基准 §4](../designs/macos-latency-and-codec-benchmarks.md#4-rust-vs-swift-同算法六项性能压测与混合架构选型定论)):

1. **安全 CPU 算力**: 惯用安全 Rust 在全部 CPU 负载上领先安全 Swift **`1.25x-2.73x`** (即便对比手写 `UnsafeBufferPointer` 的 Unsafe Swift, 像素与模糊循环仍领先 **`1.80x-1.87x`**);
2. **零混编运行时税**: 混合 `Rust staticlib + SwiftUI` 与 `纯 SwiftUI` 的空闲 `phys_footprint` (`12.29 MB` vs `12.29 MB`) 与首窗可见延迟 (`92.29ms` vs `92.43ms`) 误差为 **`0 KB` / `0 ms`**;
3. **破除纯 Rust 启动迷思**: 因 Swift 运行时与 SwiftUI 预链接在 macOS `dyld shared cache`, 纯 Rust AppKit (`385.2 KB`, `99.00ms` 显露, `9.19 MB`) 相对纯 Swift AppKit (`57.2 KB`, `102.43ms`, `9.14 MB`) **无冷启、无内存、无体积优势**;
4. **FFI 边界天壤之别**: `#[repr(C)]` 扁平结构体 C-ABI FFI 仅 **`7.5 ns/次`** (与纯原生 Swift `7.9 ns/次` 持平), 而 `JSON-over-C-FFI + JSONDecoder` 耗时 **`26,040.5 ns/次` (`26.0 us`)**, 慢 **`3,296x`**;
5. **硬件加速压倒任意单线程 CPU**: 同一 4K 像素核在 Metal GPU 上仅 **`0.157ms` 纯核 / `0.361ms` 端到端同步** (较单线程 CPU Rust 快 **`21.1x-48.6x`**); `1200x800` 3 遍均值模糊在 Apple `vImageBoxConvolve_ARGB8888` 上仅 **`1.558ms`** (较 CPU Rust 快 **`2.81x`**)。

## 放弃掉的替代方案 (Options Considered & Rejected)

**[方案 A: 纯 Rust (`objc2-app-kit` 手写全部 macOS UI 与像素逻辑)]**

放弃理由: W5 实测证伪「零 Swift 运行时启动更快/内存更小」假设; 用 `unsafe` `objc_msgSend` 手工拼装 `NSBox`/`NSTableView`/AutoLayout 既无法原生承接 Liquid Glass 视觉演进, 又导致单文件膨胀至数千行且零用户可见收益。

**[方案 B: 纯 Swift 重写全部 `snap` 核心引擎]**

放弃理由: 若工具仅面向单端 macOS, 纯 Swift + Metal/`vImage`/Vision 确是最优解; 但 `snap` 定位为跨平台 (macOS / Windows / Linux) 原生 CLI 与统一标注引擎, 纯 Swift 将彻底失去 Windows/Linux 共享核心、`oxipng`/`ravif`/`tiny-skia` 确定性跨端生态以及安全代码 `1.25x-2.73x` 的 CPU 算力优势。

**[方案 C: Rust + Swift 混合, 但所有跨语言通信统一走 JSON 字符串]**

放弃理由: W6 实测证明 JSON-over-FFI 每次往返消耗 `26.0 us` (较 `#[repr(C)]` 慢 `3,296x`), 用于低频设置页变更无妨, 一旦渗入 `60/120Hz` 悬停/拖拽/轮询渲染路径将造成显著 CPU 抖动与堆分配垃圾。

## 决策与理由 (Decision & Why)

正式确立 `snap` 的三段式跨语言分层架构, 作为后续所有平台演进与重构的最高准绳:

1. **Rust 跨端大脑与确定性核心**:
   - 统一承载全部平台无关逻辑: CLI 解析与 `--json` 契约、微内核状态机与预设裁剪、18 项内置插件与外部插件隔离协议、标注场景图与不可变 Undo/Redo 命令栈、13 语种 i18n 单一真源、有界并发导出队列调度、OCR 视觉行聚类与等高归一化算法、滚动长截屏拼接算法、以及 Windows/Linux 跨端算法回退路径;
   - 保持安全 Rust 零 `unsafe` 业务代码的内存安全、确定性单测与三端共享能力。
2. **平台原生硬件与视觉薄壳 (macOS 侧优先 Swift / Apple SDK, 未来 Windows/Linux 对称演进)**:
   - macOS 侧将系统级视觉与硬件加速能力直接委托给苹果原生技术栈: SwiftUI 原生界面 (`SnapSettingsUI.swift` / `SnapExportHudUI.swift`)、CoreGraphics 零拷贝采集与窗体隔离、Metal GPU 与 `Accelerate` (`vImage` NEON+AMX) 像素计算、Vision 离线 OCR、以及 `ImageIO` / 硬件媒体引擎编解码;
   - 未来 Windows (DXGI / WGC / DWM / WinUI 或 Direct2D) 与 Linux (Wayland `wlr-screencopy` / `xdg-desktop-portal` / X11 `XShm`) 对称遵循同一「PAL 原生优先、去跨端兜底依赖」原则;
   - Rust 端只负责调度、状态持有、数据承载与回调接收, 不再手写冗长平台 UI, 也不在单线程 CPU 上重复造已被 GPU/NEON 碾压的像素轮子。
3. **跨语言边界铁律 (`#[repr(C)]` 热路径 vs JSON 低频路径)**:
   - **`60/120Hz` 交互、渲染与高频轮询路径**: 一律采用 **`#[repr(C)]` 扁平结构体 / 固定容量栈缓冲或只读借用指针 C-ABI** (`~7.5 ns/次`), 配合单调递增 `state_version` / 脏标志跳过无变更刷新, 严禁序列化/反序列化 JSON;
   - **低频设置交互与一次性配置快照**: 允许保留 JSON-over-FFI (`catch_unwind` 守卫), 以换取复杂嵌套字段 (13 语种标签、插件列表、权限诊断) 的开发简洁性;
   - **单二进制纯净边界**: Swift 静态库仅在 `CARGO_CFG_TARGET_OS == "macos"` 经 `build.rs` 编译并链接 `libclang_rt.osx.a` 与 Apple 系统框架 (`otool -L` 严格 0 第三方动态库), Linux/Windows 零编译成本。

## 后果与权衡取舍 (Consequences & Trade-offs)

**正面收益**

- **算力、硬件与视觉三赢**: 跨端 CPU 逻辑保留安全 Rust `1.25x-2.73x` 优势, macOS 4K 像素与模糊获得 Metal (`21x-48x`) / `vImage` (`2.81x`) 硬件跃升, 界面原生承接 Apple SwiftUI 与 Liquid Glass;
- **零运行时税与极低边界成本**: Rust `staticlib` 混编 0 KB / 0 ms 额外开销, `#[repr(C)]` 热边界 `7.5 ns/次` 等价同语言调用;
- **三端架构对称清晰**: Rust 核心与平台薄壳边界明确, 后续落地 Windows/Linux 原生壳层无需改动核心状态机与插件协议。

**代价与风险**

- **须维护 `#[repr(C)]` 结构体在 Rust 与 Swift/C 侧的布局对齐**: 通过配套 C 头文件 / 单测显式断言结构体字段、大小与枚举值, 并用 `catch_unwind` 守卫全部 `extern "C"` 入口防止 panic 跨 FFI 传播;
- **macOS 源码构建依赖 Xcode Command Line Tools (`xcrun swiftc`)**: 已由 `build.rs` 的 `CARGO_CFG_TARGET_OS == "macos"` 守卫隔离, 非 macOS 平台零影响。

## 验证方式与关联引用 (Validation & References)

- 6 项同算法压测原始数据、FNV-1a 校验和与硬件加速对比见 [macOS 唤醒耗时、图像编码器与离线 OCR 实测基准 §4](../designs/macos-latency-and-codec-benchmarks.md#4-rust-vs-swift-同算法六项性能压测与混合架构选型定论);
- 职责边界矩阵见 [系统架构与跨平台后端设计 §4](../designs/snap-architecture.md), 内存稳态与纵深安全配套设计见 [性能、内存稳态与安全加固设计](../designs/performance-and-stability-hardening.md) 及 [ADR 0053](0053-snap-mmap-pixel-buffers-and-incremental-120hz-pipeline.md) / [ADR 0054](0054-snap-defense-in-depth-ipc-ffi-and-process-lifecycle.md);
- 物理发布门禁 `packages/snap/scripts/verify-release.sh` 与 `taut` (`packages/snap`/`packages/taut`/`packages/taut-cli`, 0 告警) 联合强制校验二进制新鲜度、单架构 (`lipo -info`, `10,063,888 B` / `9.60 MiB`)、`otool -L` 100% 纯 Apple 系统框架链接、英文契约零 CJK 及内核零 `oxipng` 泄漏;
- 已落地对撞实证: 导出进度 HUD (`export_queue.rs <-> SnapExportHudUI.swift`) 迁至 `#[repr(C)]` FFI; macOS 全部移除 `xcap`、`fontdue` 与 `arboard` 并精简 4 项 `objc2-*` feature (剪贴板走原生 `NSPasteboard`, 模糊/缩放走 `Accelerate/vImage`, 4K 快速 PNG 走 `ImageIO` `73.4ms` / `-35%` 体积), 每次迁移均通过同场景输出/像素/内存对撞验收与 **`162/162`** Rust 单测。
