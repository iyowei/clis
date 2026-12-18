# ADR 0050: `snap` 极速热待机 (`<= 36ms`)、插件化异步无损队列、原生 SwiftUI 设置与 macOS TCC 宿主指引

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-18
> **决策者**: 沈委
> **标签**: [产品, 性能, 架构, 插件协议, UI/UX, macOS]
> **影响范围**: packages/snap

---

## 上下文与问题 (Context & Problem)

在 [ADR 0049](0049-snap-kernel-plugin-isolation-v6-closed-loop.md) 确立内核/插件隔离与 V6 闭环后, 真实日常使用与裸机烤机 (详数据见 [macOS 唤醒耗时、图像编码器与离线 OCR 实测基准](../designs/macos-latency-and-codec-benchmarks.md)) 暴露了四类结构性体验瓶颈:

1. **快捷键唤醒的 OS 物理底线 (`175-196ms` -> 无法靠纯冷启降到 `<= 36ms`)**: 即使剥离 `xcap` 与 7 遍 `44.5 MB` 全帧拷贝, 裸 ObjC 零抓屏冷启动在 macOS 27.2.1 上仍有 `55.6ms` 的硬物理底线 (`exec` + `NSApplication` WindowServer 握手 + `NSWindow` 显露), 叠加最优 4K 抓屏 (`20.7ms`) 后纯冷启极限为 `~80-90ms`, 无法匹配高频快捷键用户的瞬时手感预期;
2. **重度无损压缩耦合内核且阻塞连续截图**: 数学无损压缩 (`oxipng` / `ravif` / `libwebp`) 属于高耗 CPU 串行熵编码, 既不应常驻在 `minimal` / `--no-plugins` 内核里, 也不应在连续截取多张高清图时无上限打满全部 CPU 核心或阻塞下一次截图唤醒;
3. **手写 AppKit 偏好设置难以匹配现代 macOS 视觉语言**: 旧 `settings_macos.rs` (~3,600 LOC) 以 `NSBox(Custom)`、自绘位图图标、手工坐标与静态色值拼装设置窗, 在 macOS 26/27 Liquid Glass 视觉体系下显得生硬且在缩放与多语种下维护成本极高;
4. **裸 Mach-O CLI 在 macOS TCC 权限界面中不可见导致用户困惑**: `snap` 以单文件 CLI 形态由 Karabiner / Ghostty / Raycast 等宿主 `.app` 拉起, macOS TCC 将其归属到负责启动的宿主 `.app` 而非 `Snap`; 旧实现既不调用 `AXIsProcessTrustedWithOptions(prompt: true)` / `CGRequestScreenCaptureAccess()` 触发系统注册, 也不说明应授权哪个宿主 `.app`, 且切回设置窗时权限状态不自动刷新。

## 放弃掉的替代方案 (Options Considered & Rejected)

**[方案 A: 仅靠优化纯冷启动追求 `<= 36ms`, 坚持完全不留热待机进程]**

放弃理由: 实测已证伪。裸 ObjC 零抓屏冷启本身即耗时 `55.6ms`, 叠加 `4128x2694` 抓屏下限 `~80-90ms` (完整 `winit` + Metal + SwiftUI 冷启基线实测 `181.1-209.3ms`), 在物理学上无法跨过 `<= 36ms` 门槛; 与其违背事实硬压冷启, 不如用 Tier 1 直抓作为零常驻基线兜底, 同时提供默认开启、可控 TTL 自动退出且可在设置页一键关闭的轻量热待机层 (多次 4K 唤醒稳态 `73-74 MB`、`0.0 MB` 唤醒增长、`0.0%` 空闲 CPU、空闲超时自动退出归零)。

**[方案 B: 强行用 Metal GPU 加速 `oxipng` / 无损 AVIF, 或用有损压缩静默替代无损保存]**

放弃理由: 实测 Apple Silicon 仅提供 AV1 硬件解码、无 AV1 硬件编码, `ImageIO` 亦拒绝 `q=1.0` 无损 AVIF, 且 PNG DEFLATE 搜参属串行熵编码无法 GPU 并行。静默降级为有损会破坏「数学 100% 像素无损」契约; 正确路径是将无损压缩彻底抽离为按需插件 `builtin.optimize`, 配合后台有界并发队列与角落非抢焦进度 HUD, 让用户在完全不卡顿的前提下获得真无损输出。

**[方案 C: 继续用纯 Rust `objc2-app-kit` 手写 `NSSplitViewController` + `NSTableView` 仿制系统设置]**

放弃理由: 在 `objc2` 中维护数千行 `unsafe` ObjC 类声明、AutoLayout 约束与多语种动态折行成本高昂, 且仍无法像原生 SwiftUI `.formStyle(.grouped)` 与 `NavigationSplitView` 一样自动承接 macOS Sequoia / Liquid Glass 侧栏材质、工具栏胶囊与系统无障碍语义。

**[方案 D: 为绕过 TCC 宿主归属问题, 强行将 `snap` 改打包为必须驻留 `/Applications/Snap.app` 的重型桌面应用]**

放弃理由: 会破坏极客 CLI (`~/.local/bin/snap` / Homebrew 单二进制) 与脚本化分发模型。主动探测真实 TCC 宿主 `.app` 并明确引导用户授权该已签名宿主应用, 反而比反复手动添加会因重编而失效的 ad-hoc `CDHash` 二进制更稳定。

## 决策与理由 (Decision & Why)

1. **两级低延迟捕获、macOS 彻底去 `xcap` 与 TTL 有界极速热待机 (`src/pal/macos.rs`, `src/scroll_macos.rs`, `src/warm.rs`, `src/overlay.rs`, `src/config.rs`, `Cargo.toml`)**:
   - **Tier 1 (macOS 100% 原生零 `xcap` 捕获与窗口精准吸附)**: 将 `xcap = "0.10.1"` 彻底限定在 `[target.'cfg(not(target_os = "macos"))'.dependencies]`, macOS 全链路 (多屏抓帧 `CapturedCgDisplay`、单窗隔离抓帧 `capture_isolated_window_macos` 含 straight-RGBA 反预乘、显示器摘要 `list_display_summaries_macos` 与滚动长截屏局部直抓 `capture_macos_rect_rgba`) 100% 由原生 CoreGraphics 覆盖并完成与 `xcap` 的同场景输出对撞验收; 同步校准窗口/元素吸附精度 (`0px` 直边内缩零跳变、macOS >= 26 `19pt` / <= 15 `10pt` / 元素 `4pt` 圆角、`layer 0|3|8` 浮窗模态全覆盖、基于 `bundleIdentifier` 排除本地化中文系统辅助进程、AX 跨窗裁切与 `(ts, pos, mon, win.id)` 缓存键);
   - **Tier 2 (`snap _warm` 热待机, `SnapConfig.warm_standby` / `warmStandby` 默认 `true`)**: `main()` 第 1 行快路径在加载配置与 AppKit 前通过 `$TMPDIR/snap-warm-<uid>.sock` (`0o600` + `O_NOFOLLOW` + `flock`) 派发触发请求 (`WarmTriggerRequest`), 校验二进制指纹 `(exe_mtime_ns, exe_len)` 自动驱逐过期实例 (`STALE`); 服务端先捕获屏幕与 `windows_z` (`~0.7ms`, 避免失焦导致浮窗/弹窗消失), 再经单次融合 `CATransaction` (`attach_fast_freeze_and_activate_macos_overlay`) 零拷贝绑定 `CGImage` 瞬时显露并激活焦点 (实测三预设中位数 **`23.7-28.3ms`**, 最小 `16.4-18.8ms`, 进程内预设切换 `2.19-2.26ms`), 随后在后台完成 Metal (`maximumDrawableCount = 2` + `DrawableDirtyTracker`) 准备后无感切换 (`detach_fast_freeze_layer`); 会话结束在 `drop(app)` 前先同步 GPU completion fence、执行 `orderOut` + `setFrame_display(1x1, true)`、释放 `MmapU32Buffer`/`MmapU8Buffer` (`libc::munmap` 绕过 macOS 26/27 `xzone` `libmalloc` 缓存滞留) 并裁剪 `TextEngine` 空闲缓存, 空闲稳态 **`73-74 MB` (`-90.5%` vs 修复前 `766 MB`, `0.0 MB` 唤醒增长)**, 空闲 30 分钟 (`1800s`) 自动退出归零, 用户亦可在设置页随时关闭以退回严格零常驻 Tier 1。
2. **无损压缩插件化与有界并发后台导出队列 (`src/export.rs`, `src/plugin/optimize.rs`, `src/export_queue.rs`, `macos/SnapExportHudUI.swift`)**:
   - 将标准快速导出、Retina 缩图与 1px 边框留在内核 `src/export.rs` (零 `oxipng` 依赖), 将 `oxipng` / `ravif` / `libwebp` 深度无损压缩抽离为第 18 项内置插件 `builtin.optimize` (`ExportOptimizePlugin`, `LoadedPlugins.optimize: Option<OptimizePlugin>`, `minimal` 与 `--no-plugins` 严格零加载并隐藏 `SaveOptimized`);
   - 新增按需拉起、空队列即退出的 `snap _export-queue` 进程 (`$TMPDIR/snap-export-queue-<uid>/`, `0o700`/`0o600`/`O_NOFOLLOW` + `flock` 关停再检防竞态), 通过 `SnapConfig.max_concurrent_exports` (`maxConcurrentExports`, 默认 `3`, 范围 `1..=6`) 与每任务独立 `rayon::ThreadPool` 上限控制 CPU 并发预算, 并通过非抢焦 SwiftUI 浮窗 (`NonActivatingHudPanel`, `canBecomeKey = false`) 在屏幕角落展示实时缩略图进度, 完成后自动淡出退出。
3. **采用正统 Apple SwiftUI SDK 构建 macOS 设置窗与进度浮窗 (`packages/snap/build.rs`, `packages/snap/macos/*.swift`, `src/settings_macos.rs`)**:
   - 新增仅在 `CARGO_CFG_TARGET_OS == "macos"` 执行的 `build.rs`, 调用系统 `xcrun swiftc` 将 `macos/SnapSettingsUI.swift` 与 `macos/SnapExportHudUI.swift` 编译为静态库并链接系统 `SwiftUI`/`AppKit`/`Foundation` (单架构体积仅增 `~47-80 KB`, `otool -L` 100% 纯 Apple 系统框架, 对 Linux/Windows CI 零影响, 无新增 Cargo 依赖);
   - Rust 保持配置持久化、13 语种 i18n、插件目录与权限查询的单一真源, SwiftUI 仅作纯视图层 (`NavigationSplitView` + `.listStyle(.sidebar)` + `Form.formStyle(.grouped)` + 原生 `.toolbar` 与语义 `Color`), 经 JSON 快照与 `catch_unwind` 守卫的 C-FFI 双向同步, `settings_macos.rs` 从 ~3,600 LOC 精简至数百行且彻底消灭手绘伪控件;
   - 该「Rust 跨端核心 + 薄原生 Swift/SwiftUI 壳层」路线已由六项同算法性能压测量化证实 (详见 [macOS 唤醒耗时、图像编码器与离线 OCR 实测基准 §4](../designs/macos-latency-and-codec-benchmarks.md#4-rust-vs-swift-同算法六项性能压测与混合架构选型定论)): Rust `staticlib` 混编至 SwiftUI 带来 `0 KB` / `0 ms` 零运行时税, 同时保留安全 Rust `1.25x-2.73x` CPU 算力优势与三端共享核心, 且明确将 JSON-over-FFI (`26 us/次`) 严格限于低频设置/一次性命令 (高频热路径改用 `#[repr(C)]` `7.5 ns/次`, 4K 像素/模糊持续下沉 Metal / `vImage`)。
4. **macOS TCC 宿主 `.app` 自动识别、真实注册与实时刷新 (`src/pal/mod.rs`, `src/pal/macos.rs`, `src/main.rs`, `src/scroll_macos.rs`)**:
   - 基于公开 `libproc` (`proc_pidpath` + `proc_pidinfo(PROC_PIDTBSDINFO)`) 与 `SNAP_TCC_HOST_APP` / `SNAP_TCC_HOST_PATH` 环境变量接力实现 `detect_tcc_host_app()`, 精准解析 Karabiner / Ghostty / Raycast 等实际受 TCC 管控的宿主 `.app`;
   - 授权动作升级为 `open_accessibility_permission_flow()` (先调 `AXIsProcessTrustedWithOptions({ kAXTrustedCheckOptionPrompt: true })` 再打开隐私面板) 与 `open_screen_recording_permission_flow()` (先调 `CGRequestScreenCaptureAccess()`), 提供一键「定位应用」(`reveal_in_finder`) 与「复制路径」, 在设置窗聚焦与缺失态定时轮询中实时刷新授权状态, 并在 `snap doctor` (`--json` 与人类输出) 及滚动长截屏引导条中明确标示权限范围与宿主 `.app`。

## 后果与权衡取舍 (Consequences & Trade-offs)

**正面收益**

- **体感瞬时与可控内存**: 热待机突破 macOS 冷启 `55.6ms` 物理壁垒进入 `<= 36ms` 区间 (实测三预设中位数 **`23.7-28.3ms`**, 最小 `16.4-18.8ms`, 4 并发重度无损压图期间仍仅 `28.20ms`), 同时保留二进制指纹防旧、30 分钟 TTL 自动退出与一键开关, 兼顾极速体验与零常驻自由;
- **重计算零阻塞与真内核隔离**: `builtin.optimize` 彻底退出内核, 连续重度无损导出不再拖慢后续截图或打满全核 CPU, 角落 HUD 非抢焦反馈清晰直观;
- **原生苹果视觉与零困惑授权**: SwiftUI 原生分组表单与 Liquid Glass 侧栏自动跟随系统演进; TCC 宿主 `.app` 精准提示、真实系统注册弹窗与实时状态刷新彻底消除「系统设置里找不到 Snap」的困惑。

**代价与风险**

- **macOS 构建依赖系统 Xcode / Command Line Tools `swiftc`**: `macos-latest` CI 与本地 macOS 开发机均内置 `xcrun swiftc`; Linux 与 Windows 通过 `build.rs` 早退完全跳过 Swift 编译, 零额外依赖;
- **热待机开启期间保留一个隐藏窗口进程 (最多 30 分钟)**: 经 `MmapU32Buffer`/`MmapU8Buffer` 与 GPU fence + `1x1` 窗口收缩治理后, 连续多次 4K 全屏唤醒稳定在 **`73-74 MB`** (`~30 MB` 映射体 + `43 MB` SkyLight 窗口底账, `-90.5%` vs 修复前 `766 MB`, `0.0 MB` 唤醒增长)、空闲 CPU `0.0%`、超时自动退出归零; 若用户偏好绝对零常驻可在设置中关闭 `warmStandby` 退回 Tier 1 (`181-209ms`)。

## 验证方式与关联引用 (Validation & References)

- 完整耗时瀑布、编码器烤机数据与 Apple Vision 4K/马克笔精修模型见 [macOS 唤醒耗时、图像编码器与离线 OCR 实测基准](../designs/macos-latency-and-codec-benchmarks.md), 内存稳态与纵深安全细则见 [性能、内存稳态与安全加固设计](../designs/performance-and-stability-hardening.md) 及后续演进决策 [ADR 0053](0053-snap-mmap-pixel-buffers-and-incremental-120hz-pipeline.md) / [ADR 0054](0054-snap-defense-in-depth-ipc-ffi-and-process-lifecycle.md);
- `warm.rs` 单测验证热待机 Unix Socket 往返派发、二进制指纹不匹配自动 `STALE` 驱逐、显式关闭与 TTL 空闲退出;
- `export_queue.rs` 与 `plugin/optimize.rs` 单测验证 `maxConcurrentExports` (`1..=6`) 有界并发、单任务线程预算、`0o700`/`0o600` 队列目录隔离及零残留清理, `minimal` / `--no-plugins` 隔离由黑盒 headless 实测确认零 `oxipng` 介入;
- `pal/mod.rs`、`pal/macos.rs`、`main.rs` 与 `i18n.rs` 单测验证 `extract_app_bundle_from_exe_path`、`ProcBsdInfo` 136B 内核 ABI 布局、`snap doctor --lang en --json` 零 CJK 与全 13 语种权限引导;
- `settings_macos.rs` 单测与 `xcrun swiftc` 校验 Rust/Swift DTO 与 Action 全量对齐及 `warmStandby` / `maxConcurrentExports` 持久化, `lipo -info` 与 `otool -L` 守卫单架构且 100% 纯 Apple 系统框架链接;
- Release 黑盒终验收 (`target/release/snap`, `10,063,888 B` / `9.60 MiB`, macOS 27.2.1 `arm64`, `4128x2694`, Karabiner 极简环境): 热待机唤醒中位数 **`23.7-28.3ms`** (最小 `16.4-18.8ms`, `focus=100%`, 进程内切换 `2.19-2.26ms`, 4 并发 `oxipng max` 压图期间 `28.20ms`), 空闲内存稳态 **`73-74 MB`** (`-90.5%` vs `766 MB`, `Malloc Large 98 -> 12 MB`, `CoreAnimation=80 KB`, `IOSurface=32 KB`, `0.0 MB` 增长), `SNAP_WARM_IDLE_SECS=2` 于 `2.21s` 自动退出; 导出队列 HUD `253.1ms` 显露 (`layer=3`, `stoleFocus=false`, `4/4` 输出, `3.19s` 自动退出); SwiftUI `snap settings` `447.9ms` 启动、`25.0ms` 退出; 17 轮安全收敛 (`2 P0 + 4 P1 + 18 P2` 清零), **`162/162`** Rust 单测 + **`11/11`** `taut` 单测全绿;
- macOS 零兜底依赖对撞与发布物理闸门: `xcap`、`fontdue` 与 `arboard` 全部移出 macOS 依赖 (`cargo tree -p snap` 零命中), 每次交付由 `packages/snap/scripts/verify-release.sh` 与 `taut` 3 包 (`snap`/`taut`/`taut-cli`, `0` findings) 联合守卫二进制新鲜度、单架构/系统库纯净度、英文零 CJK 与内核零 `oxipng` 隔离。
