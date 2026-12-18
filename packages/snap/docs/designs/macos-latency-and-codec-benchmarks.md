# macOS 唤醒耗时、图像编码器与离线 OCR 实测基准

> 文档类型: 产品级设计 / 实测基准
> 适用对象: 本仓维护者与 AI Agent
> 前置: [snap 产品文档入口](../README.md) / [系统架构与跨平台后端设计](snap-architecture.md) / [性能、内存稳态与安全加固设计](performance-and-stability-hardening.md)
> 关联决策: [ADR 0048](../adrs/0048-snap-native-pin-scroll-ocr-and-lossless-formats.md) / [ADR 0049](../adrs/0049-snap-kernel-plugin-isolation-v6-closed-loop.md) / [ADR 0050](../adrs/0050-snap-warm-standby-export-queue-and-native-ui.md) / [ADR 0051](../adrs/0051-snap-rust-core-native-shell-and-c-abi-boundary.md) / [ADR 0053](../adrs/0053-snap-mmap-pixel-buffers-and-incremental-120hz-pipeline.md) / [ADR 0054](../adrs/0054-snap-defense-in-depth-ipc-ffi-and-process-lifecycle.md)

本文沉淀 `snap` 在 macOS Apple Silicon (`arm64`, macOS 27.2.1, 主屏 `4128x2694` 2x Retina) 上的四组底层实测烤机数据与工程选型结论, 作为架构演进与性能回归的长期基线:

1. 快捷键唤醒到全屏冻结帧可见的逐阶段耗时瀑布与 `<= 36ms` 两级架构选型;
2. 图像编码器 (`ImageIO` / `oxipng` / `ravif` / `libwebp`) 与 Apple Silicon GPU / 硬件媒体引擎边界烤机;
3. Apple Vision 离线文字行识别实测规律、4K 瓦片召回率与荧光马克笔像素级精修数学模型;
4. Rust vs Swift 同算法六项性能压测 (CPU / GUI 冷启内存 / FFI 边界 / Metal & vImage 硬件加速) 与混合架构选型定论。

## 1. 唤醒耗时瀑布剖析与 `<= 36ms` 架构烤机

### 1.1 优化前冷启动基线 (Karabiner 极简环境实测)

在剥离登录环境变量的 Karabiner 独立子进程环境 (`PATH=/usr/bin:/bin`) 下, 对冷启动直连版本 (`~/.local/bin/snap`, 实测含 `CGWindowList` 5ms 轮询首窗出现 + `lsappinfo front` 焦点命中) 各预设 3 轮压测结果如下:

| 预设               | 快捷键        | 3 轮首帧耗时 (ms)       | 中位数 (ms) | 焦点与退出验证                                                       |
| ------------------ | ------------- | ----------------------- | ----------: | -------------------------------------------------------------------- |
| `--preset minimal` | `Cmd+Shift+6` | `190.2 / 196.0 / 217.6` |     `196.0` | `layer=1000`, `frontPid == pid`, `Esc` 退出 `25.0-25.3ms` (`rc=130`) |
| `--preset mosaic`  | `Cmd+Shift+7` | `185.7 / 194.3 / 198.6` |     `194.3` | `layer=1000`, `frontPid == pid`, `Esc` 退出 `18.8ms` (`rc=130`)      |
| `--preset full`    | `Cmd+Shift+8` | `174.5 / 175.1 / 175.2` |     `175.1` | `layer=1000`, `frontPid == pid`, `Esc` 退出 `18.1-23.0ms` (`rc=130`) |

逐阶段剖析 `~175-196ms` 耗时的真实分布 (单张 `4128x2694` 32bpp 帧缓冲 = `44.5 MB`):

| 阶段                                                           |             耗时 | 根因定位                                                                                                                                                                                                              |
| -------------------------------------------------------------- | ---------------: | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1. `exec` -> `main()`                                          |           `~5ms` | Mach-O 启动与 dyld 装载 (链接 SwiftUI 在 `main()` 前仅增 `~0.5ms`, 但后续 `NSApplication` 初始化增 `~10ms`)                                                                                                           |
| 2. 单实例锁 + 配置 + 语种 + `CGPreflightScreenCaptureAccess()` |        `~9-11ms` | 冗余 TCC XPC #1 (`CGPreflight` 独占 `6.5-7.2ms`), 紧接着抓屏又发一次 TCC XPC #2                                                                                                                                       |
| 3. `NSApplication` / WindowServer 握手 (`NSScreen::screens`)   |       `~38-40ms` | 裸 `NSApp` 握手 `31-34ms`; 静态链接 SwiftUI 时升至 `38-40ms`                                                                                                                                                          |
| 4. `xcap::Monitor::capture_image()` (`4128x2694`)              |       `~40-50ms` | `CGWindowListCreateImage` 仅占 `20.7ms`, 但 `xcap` 在 CPU 执行 3 遍 `44.5 MB` 全帧拷贝 (`CFData::to_vec` + 行剥离 + BGRA->RGBA 通道翻转)                                                                              |
| 5. `winit` + `MetalSurface` + `MonitorCanvasCache` + 首帧上传  |       `~70-85ms` | 再经历 4 遍 `44.5 MB` 拷贝: `MonitorCanvasCache` 将 RGBA 翻回 ARGB/BGRA、`MetalSurface::new` 分配清零 `staging`、`redraw_all` 暗幕混合、`tex.replaceRegion` 上传 GPU (**首帧前总计 `7 x 44.5 MB = 311 MB` 内存带宽**) |
| **冷启动实测合计**                                             | **`~175-196ms`** | 瓶颈由 OS 握手 (`~40ms`) + 冗余拷贝 (`~110ms`) 共同主导                                                                                                                                                               |

### 1.2 裸机 macOS 27.2.1 物理极限探针烤机

为验证纯冷启动能否突破人眼瞬时阈值 `<= 36ms` (约 2 帧 @ 60Hz), 在同一台 `arm64` 机器 (`4128x2694`) 上运行独立裸 ObjC 探针, 实测结果如下:

| 探针形态                                                                  | 分项实测 (ms)                                                                                              |     总耗时 (ms) | 结论                                                        |
| ------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------- | --------------: | ----------------------------------------------------------- |
| **冷启裸 ObjC, 无 SwiftUI, 零抓屏** (`mode=0`)                            | `exec 4.2` + `NSApp 30.9` + `CGPreflight 7.1` + `NSWindow 13.3`                                            |      **`55.6`** | **纯冷启动不可逾越的 OS 物理底线**                          |
| **冷启裸 ObjC, 链 SwiftUI, 零抓屏** (`mode=0`)                            | `exec 5.2` + `NSApp 40.4` + `CGPreflight 9.2` + `NSWindow 15.0`                                            |      **`69.8`** | 静态链接 SwiftUI 在冷启动路径增加 `+14.2ms`                 |
| **冷启裸 ObjC + `CGWindowListCreateImage` -> 零拷贝 `CALayer.contents`**  | `exec 4.4` + `NSApp 33.9` + `sr 6.7` + `cap 20.7` + `win 23.7`                                             |      **`89.4`** | 纯冷启动 + 4K 抓屏的理论工程最优区间 (`~80-90ms`)           |
| **冷启裸 ObjC + `CGDisplayCreateImage` -> 零拷贝 `CALayer.contents`**     | `cap 40.1`                                                                                                 |      **`93.9`** | `CGDisplayCreateImage` 较 `CGWindowListCreateImage` 慢约 2x |
| **冷启裸 ObjC + `SCScreenshotManager` (ScreenCaptureKit)**                | `cap 91.9`                                                                                                 |     **`152.2`** | SCK 单帧冷启开销过高, 不适合毫秒级截图唤醒                  |
| **热待机 (`8.64 MB` 内存, `0.0%` 空闲 CPU) Unix Socket 触发全帧 4K 冻结** | 客户端 `posix_spawn`+IPC `2.9` + 热态 `CGWindowListCreateImage` `7.87` + `CALayer.contents` 与显露 `19.04` |     **`29.81`** | **稳定低于 `<= 36ms` 目标**                                 |
| **热待机 Unix Socket 两阶段瞬时显露 (暗幕+准星先行)**                     | 客户端 `posix_spawn`+IPC + 服务端 `orderFrontRegardless` (`1.32-3.36ms`)                                   | **`4.29-6.38`** | 瞬时响应级交互反馈                                          |

**物理边界结论**:

- **纯冷启动无法在 macOS 27.2.1 达到 `<= 36ms`**: 即使 10 行裸 ObjC 代码不做任何抓屏, 仅 `exec` + `NSApplication` WindowServer 握手 + `NSWindow` 创建显露就固定消耗 `55.6ms`; 叠加最优 4K 抓屏 (`CGWindowListCreateImage` `20.7ms`) 后物理下限为 `~80-90ms`。
- **热待机是跨过 `<= 36ms` 的唯一架构通道**: 保持已与 WindowServer 握手且隐藏态预热的轻量进程 (`8.64 MB` 物理内存、`0.0%` 空闲 CPU), 经 Unix Domain Socket 唤醒时 `CGWindowListCreateImage` 从 `20.7ms` 降至 `7.87ms`, 端到端全帧 4K 冻结实测 **`29.81ms`**, 瞬时暗幕显露 **`4.29-6.38ms`**。

### 1.3 两级架构落地与终验收实测表

`snap` 按 [ADR 0050](../adrs/0050-snap-warm-standby-export-queue-and-native-ui.md) 采用「Tier 1 零拷贝直抓 + Tier 2 可控 TTL 热待机 (`snap _warm`)」双层架构:

- **Tier 1 (首次冷启与关闭热待机回退路径)**: macOS 绕过 `xcap` 直调 `CGWindowListCreateImage` (`CapturedCgDisplay`), 去掉抓屏前冗余 `CGPreflightScreenCaptureAccess()`, 以单遍 BGRA 拷贝 (`MonitorCanvasCache::from_argb_u32`) 消除 `7 -> 1` 遍全帧拷贝, 并将窗口列表枚举 (`collect_window_rects_only`) 延迟至首帧可见之后 (含 `winit` + Metal + SwiftUI 全量冷启的实测基线为 `minimal 209.3ms` / `mosaic 183.5ms` / `full 181.1ms`)。
- **Tier 2 (`snap _warm` 极速热待机, 默认开启、设置页可一键关闭)**:
  - `main()` 第 1 行快路径在加载配置/语种/AppKit 之前直接探测 `$TMPDIR/snap-warm-<uid>.sock` (`20ms` 连接 / `150ms` 读超时), 校验二进制指纹 `(exe_mtime_ns, exe_len)`, 命中后 `~3ms` 完成派发并退出; 指纹不匹配自动返回 `STALE` 驱逐旧进程并无缝回退 Tier 1;
  - 服务端捕获 `CapturedCgDisplay` (`~8ms`) 后立即通过单次融合 `CATransaction` (`attach_fast_freeze_and_activate_macos_overlay`) 将 `CGImage` 零拷贝绑定到预热 `NSWindow` 的 `CALayer.contents`、叠加暗幕子层并原子显露激活, 随后在后台组装 `orig_argb` / `MetalSurface` / 窗口列表并无感卸下冻结层 (`detach_fast_freeze_layer`);
  - 会话结束后按序执行显式 teardown (先于 `drop(app)` 同步 GPU completion fence + `orderOut` 后 `setFrame_display(1x1, true)` + 释放 `MmapU32Buffer`/`MmapU8Buffer` 绕过 macOS 26/27 `xzone` `libmalloc` 缓存滞留 + `maximumDrawableCount = 2` + `DrawableDirtyTracker` + 空闲清理 `TextEngine` 缓存): 空闲 `phys_footprint` 从修复前 `766 MB` 阶梯压降至 **`73-74 MB` (`-90.5%`, `766 -> 554 -> 160 -> 118 -> 73-74 MB`; `Malloc Large 98 -> 12 MB`, `CoreAnimation 80 KB`, `IOSurface 32 KB`, `~30 MB` 映射体 + `43 MB` SkyLight 固定窗口底账, 连续唤醒 `0.0 MB` 增长, 空闲 CPU `0.0%`)**, 空闲 30 分钟 (`1800s`, 支持 `SNAP_WARM_IDLE_SECS` 覆盖) 自动退出并归零 (`0 MB`)。

**终验收实测数据 (最终收敛版 `target/release/snap`, macOS 27.2.1 `arm64`, `4128x2694`, Karabiner 极简环境)**:

| 验收项                                                     | 实测数据 (`0.5ms` `CGWindowList` 轮询 + `lsappinfo front`)                                                                                                                                                                                                                                                                                                                  | 结论              |
| ---------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------- |
| **热待机三预设端到端唤醒 (`minimal` / `mosaic` / `full`)** | 单次融合 `CATransaction` 显露: 中位数 **`23.7-28.3ms`** (最小 **`16.4-18.8ms`**, `layer=1000`, `focus=100%`, 较优化前 `196-292ms` 降 `-85%` 至 `-91%`); 进程内预设切换 **`2.19-2.26ms`** (`wins=1`, `frontMatch=true`)                                                                                                                                                      | `<= 36ms` 通过    |
| **重度压图并发下的热待机唤醒**                             | 4 个 `1000x700` `oxipng max` 任务并发压缩期间唤醒 `snap --preset minimal`: **`28.20ms`**                                                                                                                                                                                                                                                                                    | `<= 36ms` 通过    |
| **连续 4K 全屏唤醒内存收敛与 TTL 退出**                    | `766 MB -> 554 MB -> 160 MB -> 118 MB ->` **`73-74 MB`** (**`-90.5%`**, `Malloc Large 98 -> 12 MB`, `CoreAnimation=80 KB`, `IOSurface=32 KB`, `0.0 MB/wake` 增长, 空闲 CPU `0.0%`); `SNAP_WARM_IDLE_SECS=2` 自动退出耗时 **`2.21s`** (`rc=0`, 归零 `0 MB`)                                                                                                                  | 零泄漏通过        |
| **后台导出队列 + 角落非抢焦 SwiftUI HUD**                  | `#[repr(C)]` FFI 状态同步 + 4 并发 `oxipng max` 任务: HUD 显露 **`253.1ms`**, `layer=3` (`.floating`, 低于遮罩 `1000`), `stoleFocus=false`, **`4/4`** 合法 PNG 输出、零 spool 残留, 空队列 **`3.19s`** 自动退出 (`rc=0`, `0` 僵尸进程)                                                                                                                                      | 零抢焦/零残留通过 |
| **原生 SwiftUI 设置窗、17 轮安全收敛与发行产物自检**       | Karabiner 极简环境启动 **`447.9ms`**, `AXCloseButton` 真实关闭 **`25.0ms`** (`rc=0`); 单架构 `Non-fat arm64` (**`10,063,888 B` / `9.60 MiB`**), `otool -L` **0 非系统动态库**; 17 轮审计收敛 (`2 P0 + 4 P1 + 18 P2` 清零, 连续 6 轮零缺陷), **`162/162`** Rust 单测 + **`11/11`** `taut` 单测全绿, `verify-release.sh` 与 `taut` 3 包 (`snap`/`taut`/`taut-cli`) 0 告警通过 | 发行级通过        |

### 1.4 macOS 彻底去 `xcap` 行为对撞实测与窗口/元素精准吸附

遵循 [系统架构与跨平台后端设计](snap-architecture.md) 的「PAL 原生优先 + 行为对撞验收 + 100% 稳妥即彻底去兜底」原则, `packages/snap/Cargo.toml` 已将 `xcap = "0.10.1"` 移至 `[target.'cfg(not(target_os = "macos"))'.dependencies]`, macOS 编译链路与二进制实现 **100% 零 `xcap` 依赖** (`cargo tree -p snap` 零命中)。迁移前在 macOS 27.2.1 (`4128x2694` @ 2x, `Display #41065`) 完成全部 3 处剩余调用点的同场景对撞验收:

| 迁移调用点                                              | 原 `xcap` 行为与开销                                                                                                                     | 原生 CoreGraphics 实现与实测对撞结果                                                                                                                                                                                                                                 | 结论                                                                        |
| ------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------- |
| **`list_display_summaries_macos()`** (`pal/mod.rs`)     | `xcap::Monitor::all()` 返回 `{"id":1,"name":"Display #41065","widthLogical":2064,"heightLogical":1347,"scaleFactor":2.0,"primary":true}` | `CGGetActiveDisplayList` + `CGDisplayModelNumber` + `CGDisplayBounds` + `CGDisplayCopyDisplayMode`: 输出 `id=1, name="Display #41065", w=2064, h=1347, scale=2.0, primary=true`                                                                                      | **100% 字节级一致** (纯 ASCII, 规避 `NSScreen.localizedName` 中文 CJK 污染) |
| **`capture_isolated_window_macos(wid)`** (`pal/mod.rs`) | `xcap::Window::all()` + `CGWindowListCreateImage` 直接交换 BGRA->RGBA, **未做反预乘**, 浅底圆角边缘偏暗发灰                              | 直取 `kCGWindowBounds` + `CGWindowListCreateImage(OptionIncludingWindow)` (`Rex` `wid=209274` 精确对齐 `4128x2586` 32bpp) + `convert_row_to_straight_rgba` 对 `0 < a < 255` 精确反预乘 `(c*255 + a/2)/a`                                                             | **同尺寸零偏差且圆角透明通道更干净**, 省去全窗扫描                          |
| **`capture_macos_rect_rgba()`** (`scroll_macos.rs`)     | 每帧 `xcap::Monitor::all()` 抓取整块 4K (`44.5 MB` x 3 = `133 MB/tick`) 再裁剪选区                                                       | 直接按 `self.rect` 抓图: `400x300pt` -> `800x600px` 实测 **`6.87ms`** (`1.9 MB` 缓冲 vs `44.5 MB` = **每帧内存降低 ~23x**), 相对全屏裁剪最大 RGB 差 `<= 1`; 首帧 `OptionOnScreenOnly`, 后续帧 `OptionOnScreenBelowWindow(guide_win)` 严格排除全部 3 个 Snap 滚动浮窗 | **性能提升 ~23x 且防自遮挡**                                                |

同期完成窗口吸附与 `Tab` 元素吸附的像素级精度校准 (`pal/macos.rs`、`theme.rs`、`compositor.rs`、`overlay.rs`):

- **0px 贴边无跳变 + 真实系统圆角**: 移除 `compute_snap_highlight_geometry` 中 `14px` 直边内缩与外侧暗条, 悬停高亮框与点击选区严格 **1:1 对齐 (`0px` 跳变)**; 仅对紧贴屏幕物理圆角的顶点应用同心圆角; 运行期按 `NSProcessInfo.operatingSystemVersion.majorVersion` 动态适配圆角 (macOS >= 26 Liquid Glass **`19pt`** / macOS <= 15 **`10pt`** / `Tab` 元素吸附 **`4pt`**);
- **浮窗/模态层级与跨语种系统过滤**: `collect_visible_windows_macos` 扩展覆盖 `layer 0 | 3 | 8` (普通窗 + 浮动面板/PiP/钉图 + 模态框), 同时按进程 `NSRunningApplication.bundleIdentifier` 过滤本地化中文系统辅助进程 (`通知中心`、`程序坞`、`墙纸`、`控制中心`、`通用控制`、`自动填充`、`TextInputUI`、`inputmethod` 等);
- **AX 元素跨窗裁切与热待机原子快照**: `ui_element_at_logical_pt(pid, pt, clip_to_window)` 校验 `AXWindow` 归属并将返回矩形严格裁切在 `win.rect` 内 (缓存键升级为 `(ts, pos, mon, win.id)` 并保留 `snap_wid`); 热待机唤醒改为先 `order_front_macos_overlay_without_activating` 展现暗幕 -> 原子捕获屏幕与 `windows_z` (`~0.7ms`) -> 再 `activate_macos_overlay_window` 接管焦点, 防止 `hidesOnDeactivate` 浮窗在抓屏前消失或错位。

## 2. 图像编码器与 GPU / 硬件媒体引擎烤机选型

### 2.1 Apple `ImageIO` 与 CPU 无损编码器实测对比

在同一台 Apple Silicon (`arm64`, macOS 27.2.1) 上对典型 `2000x1200` 桌面截图进行编码器烤机实测 (含硬件加速能力验证):

| 编码器 / 格式                                            |                                                                    实测耗时 |                                          输出体积 |      相对 PNG 体积 | 硬件引擎与数学无损属性                                                                                                            |
| -------------------------------------------------------- | --------------------------------------------------------------------------: | ------------------------------------------------: | -----------------: | --------------------------------------------------------------------------------------------------------------------------------- |
| `ImageIO` PNG (标准快速)                                 |                                                                    `25.0ms` |                                          `494 KB` |      基线 (`100%`) | CPU zlib 标准 DEFLATE, 数学无损, 零深度搜参                                                                                       |
| `ImageIO` HEIC `q=1.0`                                   |                                                                    `48.6ms` |                                          `245 KB` |         **`-50%`** | **Apple Silicon 硬件媒体引擎 (HEVC)**, 视觉极高保真                                                                               |
| `ImageIO` HEIC `q=0.9`                                   |                                                                    `26.9ms` |                                           `91 KB` |         **`-82%`** | **Apple Silicon 硬件媒体引擎 (HEVC)**, 视觉近无损                                                                                 |
| `ImageIO` AVIF `q=1.0` (无损)                            |                                                                        失败 |                                             `0 B` |                  - | **Apple `ImageIO` 明确拒绝无损 AVIF**; Apple Silicon 仅支持 AV1 硬件解码 (`VTIsHardwareDecodeSupported=1`), **无 AV1 硬件编码器** |
| `ImageIO` AVIF `q=0.9` (有损)                            |                                                                   `136.7ms` |                                           `59 KB` |         **`-88%`** | Apple 原生 AV1 软件/混合编码器, 较 CPU `ravif` 无损 `Max` 快约 100x, 但非比特无损                                                 |
| `ImageIO` WebP                                           |                                                                      不支持 |                                                 - |                  - | Apple `ImageIO` 不提供 WebP 写入器                                                                                                |
| `oxipng` / `ravif` / `libwebp` (`builtin.optimize` 插件) | 视格式与档位 (`Balanced`/`Max`, PNG 毫秒-秒级, `ravif` Max 可达数秒-数十秒) | 实测 `200x200` PNG `116.6 KB -> 65.2 KB` (`-44%`) | 像素 100% 比特无损 | 纯 CPU 数学无损 (`oxipng` DEFLATE 搜参 / `libwebp` VP8L exact / `ravif` Identity YUV444)                                          |

### 2.2 硬件边界结论与异步导出队列设计

1. **为什么数学比特无损 PNG / AVIF 不能用 GPU 加速**:
   - PNG 无损优化 (`oxipng`) 的核心耗时在串行 LZ77 滑动窗口与 Huffman 熵编码搜参, 存在强数据依赖, 无法在 Metal GPU 上获得有效加速;
   - Apple Silicon 硬件媒体引擎 (Media Engine) 具备 H.264 / HEVC / ProRes 硬件编解码及 AV1 **硬件解码**, 但**不包含 AV1 硬件编码器**, 且 `ImageIO` 拒绝 `q=1.0` 无损 AVIF;
   - GPU (Metal) 在截图链路中的正确发力点是**显示合成、模糊背衬、Retina 缩图等像素并行预处理**, 而非串行熵编码。
2. **因此 `snap` 确立了清晰的「快传内核 + 插件化无损 + 有界并发后台队列」边界**:
   - **内核 (`src/export.rs`) 零 `oxipng` 依赖 + macOS 原生硬件加速**: 常规复制 (`Enter` / `Cmd+C`) 与快速保存 (`Save` / `S`) 在 macOS 优先直调 Apple `ImageIO` (`CGImageDestination`, 4K 快速 PNG 实测 **`73.4ms`**, 体积较默认 `PngEncoder` 降 **`-35%`**) 与 `Accelerate/vImage` (`vImageScale_ARGB8888` 预乘 Alpha Retina Lanczos 缩放 + `vImageBoxConvolve_ARGB8888` 模糊); 历史记录落盘异步化不阻塞主流程;
   - **数学无损压缩抽离为可选插件 (`builtin.optimize`, `src/plugin/optimize.rs`)**: `minimal`、`mosaic` 与 `--no-plugins` 严格不实例化该插件且隐藏 `SaveOptimized` (`Shift+S`) 按钮, 内部复用缓存 `rayon` 线程池避免反复建池开销;
   - **后台有界并发队列 (`snap _export-queue`) + 角落非抢焦进度 HUD (`SnapExportHudUI.swift`)**: 重度无损保存立即卸载遮罩释放锁并落盘队列任务 (`$TMPDIR/snap-export-queue-<uid>/`, `0o700` 目录 + `0o600`/`O_NOFOLLOW` + `flock` 互斥防竞态), 通过设置项 `maxConcurrentExports` (`1..=6`, 默认 `3`) 与单任务 `rayon::ThreadPool` 线程预算上限限制总 CPU 占用, 进度 HUD 经 `#[repr(C)]` FFI 高频零分配同步; 任务全部清空后 HUD 淡出、队列进程自动退出 (零常驻);
   - **后续硬件加速演进预留**: 若未来需要 20x-100x 硬件加速体积压缩, 可基于上述烤机数据以独立选项/插件引入 `ImageIO` 硬件 HEIC (`27-49ms`, `-50%` 至 `-82%`) 或视觉无损快速 AVIF (`~137ms`, `-88%`), 与严格比特无损的 `builtin.optimize` 明确区分。

## 3. Apple Vision OCR 实测规律与马克笔像素精修基准

本节沉淀在真实暗色/亮色终端与 IDE 截图上反复烤机暴露的 5 条 Apple Vision 底层行为规律, 及 `src/ocr.rs` + `src/plugin/marker.rs` 的零字符硬编码解决方案。

### 3.1 `VNDetectTextRectanglesRequest` vs `VNRecognizeTextRequest`

| 维度               | 旧方案: 灰度 `VNDetectTextRectanglesRequest`                                                                 | 现方案: RGB `VNRecognizeTextRequest` (`Accurate = 0`)                                                                             |
| ------------------ | ------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------- |
| 底层机制           | macOS 10.13 启发式边缘/MSER 几何框探测, 无字符识别                                                           | 神经文字识别, 显式传 `recognition_language_tags(locale)` (禁用 `automaticallyDetectsLanguage` 规避 20s 冷启)                      |
| 色彩鲁棒性         | Rec.601 灰度 (`(77R+150G+29B)>>8`) 严重压碎暗底蓝/青/红语法高亮                                              | 全通道 RGB 直喂 (`kCGImageAlphaNoneSkipLast`), 边沿中位色去 Alpha 失真 + `16px` 边缘补白 + 小图 (`min_dim < 120`) 2x 双线性上采样 |
| 暗底代码与标点表现 | 下划线路径常在 `g` 下伸部截断 (如 `plugin/marker.rs` 被切为 `in/marker.rs)`), 紧邻行易纵向溢出且无置信度过滤 | `usesLanguageCorrection = false` + `minimumTextHeight = 0.0`, 实测单次调用约 `60-120ms`, 空白/分割线零误报                        |

### 3.2 4K / 5K Retina 大图零检出陷阱与并行 2D 瓦片召回

在 `arm64` macOS 27.2.1 上对标准 12pt @ 2x Retina (`24px` 字高) 暗色终端截图进行分辨率阈值烤机, 实测揭示 Apple Vision 会按 `max(w, h)` 缩放内部探测网格:

| 输入尺寸与形态                        |       字高 | `VNRecognizeTextRequest` 检出框数 |    耗时 | 结论                                     |
| ------------------------------------- | ---------: | --------------------------------: | ------: | ---------------------------------------- |
| 整帧 `3840x2160`                      |     `24px` |                           **`0`** |  `27ms` | 全屏 4K 直接喂给 Vision 会彻底失明       |
| 下采样 `2560x1440`                    |     `16px` |                           **`0`** | `121ms` | 全局下采样无法挽救 12pt 代码召回率       |
| 窄条 `2560x520`                       |     `16px` |                           **`0`** |  `19ms` | 只要长边 `> ~2000px`, 内部缩放即压灭小字 |
| **4K 2x2 瓦片 (`1960x1120`)**         | **`24px`** |              **`17` (100% 召回)** | `154ms` | 切分至 `<= 1600px` 瓦片即可全量召回      |
| **`2560x1440` 2x2 瓦片 (`1320x760`)** | **`16px`** |               **`9` (100% 召回)** | `167ms` | 1x/降采样密排小字同样 100% 召回          |

**工程解法 (`src/ocr.rs`)**: 当 `width > 1800 || height > 1800` 时, 自动切分为带 `96px` 重叠的 `<= 1600px` 2D 瓦片网格 (`compute_vision_tile_rects`), 基于零拷贝 **`RgbView`** (4K 每次触发省 **`~83.5 MB`** 冗余缓冲) 通过 `rayon` 并行在独立 `autoreleasepool` 中执行 Vision 识别 (零跨线程 ObjC 共享), 坐标回映后以 `IoU > 0.55 || containment >= 0.85` 去重并经 `merge_same_line_fragments` 无缝拼合跨瓦片长行; `recognize_text_macos_vision` (`O` 快捷键取字) 在大图整帧结果为空时亦自动回退同一瓦片管线。

### 3.3 Vision 置信度离散量化、运算符断行与行尾标点裁切

实测真实终端行 `zeTextRequest (Accurate = 0 + 显式 recognition_language_tags` 与 `clippy -D warnings、cargo test --workspace 全绿)。` 揭示了三大通用现象:

1. **Revision 3 离散置信度分桶 (`{0.30, 0.50, 1.00}`)**: 合法运算符与中英混排短段常落入 `0.30` 分桶; 单独过滤单符号 `conf < 0.45` 或 `h < 6px` 会丢弃 `=`、`+`、`-` 等运算符, 导致左右两段之间出现 `2.8-4.0x` 行高的空洞。
   - **解法**: 两级碎片留存 (`strong` + `bridgeable`, `conf >= 0.20, w >= 3, h >= 3`), 仅用 `strong` 片段确立行基线与高度, 无 `strong` 的孤立弱噪声全部丢弃; 同行间隙在 `(2.4 * ref_h ..= 6.0 * ref_h]` 时检查局部中位背景下的真实前景墨迹 (`has_text_ink_in_gap_*`, RGB 差值阈值 `26` / 灰度 `24` 以覆盖暗淡注释), 并剔除纵向连续占满 `> 90%` 扩展窗口的侧栏分割线与 `> 75%` 实心色块。
2. **行首尾任意符号裁切 (如 `。`, `.`, `,`, `;`, `)`, `•`, `...`)**: 即使 `Accurate` 模式也会把低位标点 `。` (`mid_y + 0.46*h`) 切在识别框外; 且若整行采样背景色, 带底色行内代码胶囊会污染外侧真实背景。
   - **解法 (零字符硬编码)**: 归一化后执行 `extend_boxes_to_adjacent_ink_*`, 左右分别在独立局部延伸窗口 (`max_ext = 2.0 * h`) 采样中位背景并逐列外扩 (桥接 `<= 0.65 * h` 字间距), 同时识别并阻断紧邻文字的虚线/实线分隔符 (连续薄横线 `cols >= 1.2 * h` 或对齐薄短横连串 `>= 3-4` 段, 触达 `max_ext` 截断边界自动回退至最后一个真字形), 严格止步于同栏相邻盒与垂直分割线。
3. **交互层视觉行兜底 (`src/plugin/marker.rs`)**: `order_by_visual_rows` 按视觉基线聚类并保证行内严格从左到右 (根除浮点 `mid_y` 倒置), 同视觉行拖拽无论中间是否存在 OCR 拆分均强制合并为**单一连续 `MarkerStroke`**, 跨行拖拽按 `row_id` 逐行输出连续高亮条并排除远侧分栏; 默认智能吸附模式下无文字区严格返回 `ToolOutput::None` / `Discard` (`CursorIcon::Default`, 零红点、零手绘回退、零撤销栈污染)。

### 3.4 Vision 下偏基准误差与 `>= 字形 + ~1mm` 留白校准

对真实终端截图 (`2000x1090`) 逐像素测量暴露了马克笔条偏矮且切字顶的精确根因:

- **真实字形墨迹高度 (`glyph_h`)**: `17.0-18.0px`;
- **真实连续行距 (`pitch`)**: `20.3-22.1px` (中位数 `21.5px`, 行间暗缝仅 `~3.5px`, `glyph_h / pitch ≈ 0.84`);
- **Apple Vision 原始框偏差**: Vision 返回的原始框高达 `23.3-29.5px` (中位 `26.4px`), 且其中心 `mid_y` **系统性偏低 `2.5-4.2px`** (因 Vision 在基线下方额外填充空白下伸区); 叠加早期 `p15` 行距与 `0.84` 上限后, `TextLineBox.h` 被压至 `14.7px`, 最终高亮条仅 `16.0-17.0px` 且下移 `2-3px`, 导致汉字顶部露出高亮条外。

**两层解耦数学模型**:

1. **OCR 层负责还原「真实字形墨迹盒」 (`src/ocr.rs`)**:
   - `refine_line_vertical_ink_*` 以实时 `lines` 为上邻边界 (已精修上行的真实 `bottom()` 防止下偏中点误切下一行字顶), 通过 `primary_vertical_ink_run` 在 `>= 3px` 行间空隙处分段 (允许 `<= 2px` 如 `i`/`j` 字内点隙), 将每行 `y`/`h` 精准贴齐真实墨迹 `[ink_top..=ink_bot]`, 彻底消除 `2.5-4.2px` 下偏;
   - `normalize_line_heights` 采用同字号队列 `p80` 字高与单倍行距中位数 `p50 * 0.96` 安全顶, 同栏异字号近邻 (如 `46px` 标题 + `24px` 正文) 采用非对称净空 `2.0 * (dy - nb_h * 0.57)` 保全标题自然高度。
2. **马克笔层负责统一「`>= 字形` 硬底线 + 上下各约 `1mm` 呼吸留白」 (`src/plugin/marker.rs`)**:
   - `ResolvedLineMetric` 持久化 `(row_id, center_y, canon_h, pitch_limit)` (在队列建立后按 `cohort_id` 分离同字号 `p50` 行距与异字号非对称净空 `2.0 * (dy - hj * 0.65)`), 保证同字号队列 0px 高度方差;
   - 运行期按实时显示器倍率 `s = scale.max(1.0)` 动态计算高亮带高度:
     ```text
     pad_total = clamp(canon_h * 0.32, 6.0 * s, 14.0 * s)   // 上下各约 3pt (~1mm)
     target_h  = canon_h + pad_total
     min_gap   = clamp(0.75 * s, 1.0, 2.0)                  // 相邻行细缝
     bar_h     = clamp(min(target_h, max(pitch_limit - min_gap, canon_h)), 8.0 * s, 240.0 * s)
     ```
   - 典型实测落点: 紧凑 9pt@2x 终端 (`glyph_h=18, pitch=21.5`) 得 `20.0px` (上下各 `+1.0px`, 保留 `1.5px` 行缝, 绝不切字); 常规 12pt@2x (`glyph_h=22, pitch=32`) 得 `30.5px` (上下各 `+4.25px`); 宽松文档 (`glyph_h=24, pitch=42`) 得 `36.0px` (上下各 `+6.0px / 3pt ≈ 1mm`); 同时 `scene/annotation.rs` 收紧吸附态命中盒 (`pad = 2.0`, 垂直命中 `pad_y = tol.min(1.0)`), 避免紧邻行互相抢焦。

## 4. Rust vs Swift 同算法六项性能压测与混合架构选型定论

为以实测数据而非主观直觉回答「原生 macOS 截图工具应选 **Rust + Swift 混合**、**纯 Swift** 还是 **纯 Rust**」, 我们在同一台 Apple Silicon 机器上以相同算法、相同计时器与 **64 位 FNV-1a 比特级校验和**完成 6 组横向压测。

### 4.1 测试环境与方法学

- **硬件与系统**: Apple M5 Max (`ARM64_T6050`, 18 核 `6P + 12E`, `36 GB` 统一内存), macOS 27.2.1 (Build `26B8132`, Darwin 27.2.0 `arm64`);
- **编译器与参数**:
  - Rust: `rustc 1.100.0 (0ef1bc386 2026-11-09)`, `-C opt-level=3 -C target-cpu=native` (并设 `-C opt-level=3` 通用对照组排除 `-C target-cpu=native` 偏置);
  - Swift: `Apple Swift 6.4.2 (swiftlang-6.4.2.1.9 clang-2100.4.1.1)`, `xcrun swiftc -O -whole-module-optimization`;
- **计时与校验**: 统一采用 `clock_gettime_nsec_np(CLOCK_UPTIME_RAW)`、`getrusage(RUSAGE_SELF).ru_maxrss` 与 `footprint -p`; 预热 3 轮后取样 (`N=15` 用于 W1-W4/W6, `N=20` 用于 W5 `exec`, `N=7` 用于 W5 首窗可见, 10 轮循环用于 W5 `phys_footprint`), W1-W4 及 W6 Metal 全部通过 **64 位 FNV-1a 比特完全一致校验** (排除死代码消除误差)。

### 4.2 W1-W4: 单线程 CPU 算力与算法热路径 (`N=15`)

| 负载                                                                   | 实现形态                                         |              中位数 (ms) |             p95 (ms) | 最小 / 最大 (ms)     |        峰值 RSS (KB) |             相对安全 Rust | FNV-1a 校验和        |
| ---------------------------------------------------------------------- | ------------------------------------------------ | -----------------------: | -------------------: | -------------------- | -------------------: | ------------------------: | -------------------- |
| **W1** 4K (`4128x2694`, `44.5 MB`) BGRA 反预乘 + 42% 暗幕 + 2x 缩图    | **Rust 惯用安全** (`chunks_exact`)               |              **`7.624`** |              `9.788` | `7.564 / 9.788`      |             `56,384` |               **`1.00x`** | `0xa2e4993373a99a5d` |
| W1 (通用对照)                                                          | Rust 通用 (`-C opt-level=3`)                     |                  `7.721` |              `9.193` | `7.620 / 9.193`      |             `56,384` |                   `0.99x` | `0xa2e4993373a99a5d` |
| W1                                                                     | Swift Unsafe (`UnsafeBufferPointer` + `&+`/`&*`) |                 `14.256` |             `14.479` | `13.937 / 14.479`    |             `56,512` |       **Rust 快 `1.87x`** | `0xa2e4993373a99a5d` |
| W1                                                                     | Swift 惯用安全 (`[UInt8]`)                       |                 `20.814` |             `21.406` | `20.497 / 21.406`    |             `56,512` |       **Rust 快 `2.73x`** | `0xa2e4993373a99a5d` |
| **W2** `1200x800` 3 遍均值模糊 (`r=15`) + 12 抗锯齿圆角 + 8 贝塞尔笔触 | **Rust 惯用安全**                                |              **`7.282`** |              `8.891` | `7.230 / 8.891`      |             `13,392` |               **`1.00x`** | `0xe0901492a6ce4da7` |
| W2 (通用对照 / 拆解)                                                   | Rust 通用 / 仅 3 遍模糊子项                      |        `7.549` / `4.383` |   `18.429` / `7.331` | `7.445` / `4.353`    |             `13,392` | `0.96x` (标注约 `2.90ms`) | `0xe0901492a6ce4da7` |
| W2                                                                     | Swift Unsafe (`UnsafeMutableBufferPointer`)      |                 `13.078` |             `13.544` | `12.856 / 13.544`    |             `13,536` |       **Rust 快 `1.80x`** | `0xe0901492a6ce4da7` |
| W2                                                                     | Swift 惯用安全 (`[UInt8]`)                       |                 `18.820` |             `19.745` | `18.591 / 19.745`    |             `13,536` |       **Rust 快 `2.58x`** | `0xe0901492a6ce4da7` |
| **W3a** 滚动拼接 (30 帧 `1600x900` 行哈希 + Top-16 NCC)                | **Rust 惯用** vs Swift 惯用                      | **`34.289`** vs `42.771` | `34.875` vs `43.911` | `33.888` vs `42.154` | `55,264` vs `55,392` |       **Rust 快 `1.25x`** | `0x31ed8238749bfaa4` |
| **W3b** OCR 行聚类 (`2,000` 含 `String` 框 x 20 轮)                    | **Rust 惯用** vs Swift 惯用 (ARC/CoW)            |   **`2.878`** vs `4.915` |   `4.890` vs `5.813` | `2.771` vs `4.830`   |   `3,808` vs `3,696` |       **Rust 快 `1.71x`** | `0xd6b464a6bbd0d669` |
| **W3** 合计 (滚动拼接 + OCR 聚类)                                      | **Rust 惯用** vs Swift 惯用                      | **`37.282`** vs `48.354` | `38.703` vs `51.848` | `36.491` vs `47.407` | `56,528` vs `56,752` |       **Rust 快 `1.30x`** | `0x68efacda3cbd2057` |
| **W4** 4K PNG Paeth + CRC32 + Adler32 + `16 MB` LZ77 哈希链            | **Rust 惯用安全**                                |            **`127.295`** |            `129.285` | `126.039 / 129.285`  |             `89,264` |               **`1.00x`** | `0x5e9f21221a378f2d` |
| W4                                                                     | Swift Unsafe (裸指针 + `&+`/`&*`)                |            **`126.731`** |            `128.744` | `125.195 / 128.744`  |             `89,424` |          **`1.00x` 持平** | `0x5e9f21221a378f2d` |
| W4                                                                     | Swift 惯用安全 (`[UInt8]`)                       |                `181.135` |            `184.574` | `177.887 / 184.574`  |             `89,424` |       **Rust 快 `1.42x`** | `0x5e9f21221a378f2d` |

**CPU 压测核心结论**: 安全惯用 Rust 在全部 CPU 负载上领先安全 Swift **`1.25x-2.73x`**; 即便面对手写 `UnsafeBufferPointer` + `&+`/`&*` 的 Unsafe Swift, Rust 仍凭借 `noalias` 切片语义、`chunks_exact` 越界消除与更优的 LLVM 自动向量化在 W1/W2 像素与光栅循环中领先 **`1.80x-1.87x`** (`target-cpu=native` 对照差仅 `1.3%-3.7%`); 仅在分支密集的标量比特流 (W4 LZ77/CRC32) 上 Unsafe Swift 与安全 Rust 达成 **`1.00x` 持平**。

### 4.3 W5: 四种 macOS GUI 形态冷启、体积与 `phys_footprint`

4 组最小 macOS GUI 二进制执行完全一致的 `NSApplication.shared(.accessory)` + `CGWindowListCreateImage` + `400x300` 无边框 `NSWindow` `orderFrontRegardless` + `CATransaction.flush()` + WindowServer 可见性确认 (`7/7` 全部命中):

| 二进制架构形态                                        |  Strip 后体积 | 依赖动态库数 | 冷启 `exec -> exit` (`20x` 中位 / p95 / 最小) | 冷启 `exec -> WS 可见` (`7x` 中位 / p95 / 最小) | 空闲 `phys_footprint` (轮次 `1 -> 5 -> 10`)  |
| ----------------------------------------------------- | ------------: | -----------: | --------------------------------------------- | ----------------------------------------------- | -------------------------------------------- |
| **(A) 纯 Swift (`AppKit`)**                           | **`57.2 KB`** |         `23` | `42.09 / 65.07 / 33.13ms`                     | `102.43 / 131.84 / 90.45ms`                     | `8.96 -> 9.06 ->` **`9.14 MB`** (`+176 KB`)  |
| **(B) 纯 Rust (`AppKit`, 0 Swift 运行时)**            |    `385.2 KB` |      **`6`** | `39.77 / 50.73 / 33.35ms`                     | `99.00 / 154.20 / 93.51ms`                      | `9.04 -> 9.17 ->` **`9.19 MB`** (`+144 KB`)  |
| **(C) 混合 Rust `staticlib` + SwiftUI (`snap` 形态)** | **`63.4 KB`** |         `25` | `45.08 / 72.73 / 33.56ms`                     | **`92.29`** `/ 151.67 / 88.34ms`                | `12.29 -> 12.29 ->` **`12.29 MB`** (`+0 KB`) |
| **(D) 纯 SwiftUI (无 Rust 对照组)**                   | **`63.3 KB`** |         `25` | **`37.37`** `/ 58.29 / 32.03ms`               | **`92.43`** `/ 96.72 / 89.33ms`                 | `12.29 -> 12.29 ->` **`12.29 MB`** (`+0 KB`) |

**破除「零 Swift 运行时启动更快」迷思**: 现代 macOS 将 Swift 运行时与 SwiftUI 预链接在 **dyld shared cache** 中, 纯 Rust `AppKit` (6 动态库) 在冷启动 (`39.77` vs `37.37-42.09ms`)、首窗可见 (`99.00` vs `92.29-102.43ms`)、空闲内存 (`9.19` vs `9.14 MB`) 与体积 (`385.2` vs `57.2 KB`) 上均**无优势**; 同时对比 (C) 与 (D) 证明 Rust `staticlib` 混编到 SwiftUI 带来的启动与空闲内存税严格为 **`0 KB` / `0 ms`** (`12.29 MB` vs `12.29 MB`, `92.29ms` vs `92.43ms`; SwiftUI 相对裸 AppKit 固定多 `~3.1 MB`)。

### 4.4 W6: FFI 跨边界开销与 Apple 硬件加速框架对比

**Part A: 状态更新跨边界开销 (16 矩形叠加层载荷, `N=15`)**

| 调用模式                                       |    批次数 | 中位数 (ms) |  p95 (ms) |                      单次延迟 |               相对成本 |
| ---------------------------------------------- | --------: | ----------: | --------: | ----------------------------: | ---------------------: |
| **Rust `#[repr(C)]` 扁平结构体 C-ABI FFI**     | `100,000` | **`0.745`** |   `0.769` |             **`7.5 ns / 次`** | **`0.95x` (近似免费)** |
| **纯原生 Swift** (结构体 + `[Rect]`)           | `100,000` | **`0.785`** |   `5.422` |             **`7.9 ns / 次`** |     **`1.00x` (基线)** |
| **Rust JSON-over-C-FFI + Swift `JSONDecoder`** |   `5,000` |   `130.202` | `140.275` | **`26,040.5 ns` (`26.0 us`)** |       **慢 `3,296x`!** |

**Part B: Apple 硬件加速框架 (`Metal` / `vImage` / `ImageIO`) vs 单线程 CPU Rust (`N=15`, `ImageIO` `N=10`)**

| 负载                                    | 执行引擎                               |   中位数 (ms) |  p95 (ms) | 最小 (ms) |  相对 CPU Rust | 备注                                            |
| --------------------------------------- | -------------------------------------- | ------------: | --------: | --------: | -------------: | ----------------------------------------------- |
| **W1 4K** 反预乘+暗幕+2x 缩图           | **Metal GPU (M5 Max) 纯核**            |   **`0.157`** |   `0.200` |   `0.143` | **快 `48.6x`** | 校验和 `0xa2e4993373a99a5d` 比特完全一致        |
| **W1 4K** 反预乘+暗幕+2x 缩图           | **Metal GPU 端到端同步** (统一内存)    |   **`0.361`** |   `1.000` |   `0.278` | **快 `21.1x`** | `.storageModeShared` 零拷贝                     |
| **W1 4K** 反预乘+暗幕+2x 缩图           | **Rust 单线程融合单遍**                |   **`7.624`** |   `9.788` |   `7.564` |        `1.00x` | 单遍读写带宽优于 3 次串行 `vImage`              |
| **W1 4K** 反预乘+暗幕+2x 缩图           | Apple `vImage` (3 步串行)              |       `9.288` |  `11.822` |   `8.984` |     慢 `0.82x` | 3 遍 `44.5 MB` 内存往返抵消 SIMD 收益           |
| **W2** `1200x800` 3 遍均值模糊 (`r=15`) | **Apple `vImageBoxConvolve_ARGB8888`** |   **`1.558`** |   `4.517` |   `1.058` | **快 `2.81x`** | Apple 手调多线程 NEON/AMX                       |
| **W2** `1200x800` 3 遍均值模糊 (`r=15`) | Rust 单线程 CPU                        |       `4.383` |   `7.331` |   `4.353` |        `1.00x` | -                                               |
| **W4** 4K PNG 全量编码                  | Apple `ImageIO` (`CGImageDestination`) | **`129.519`** | `131.132` | `126.434` |              - | 输出 `5.50 MB` 合法 PNG (硬件 zlib + SIMD 滤波) |

### 4.5 客观架构选型定论与两条硬工程红线

1. **纯 Rust (`objc2` 手写 AppKit UI) 不推荐用于 macOS GUI**: 实测证实零 Swift 运行时在冷启、可见延迟、内存与体积上均无优势, 却付出高昂的 `objc_msgSend` 与 UI 维护成本;
2. **若工具仅面向单端 macOS**: **纯 Swift + Metal / vImage / Vision / CoreGraphics** 是最优解 (零 FFI 复杂度, `Metal` `0.36ms` 与 `vImage` `1.56ms` 远超任意语言单线程 CPU, 余下 CPU 路径用 Unsafe Swift 即可贴近 Rust);
3. **若工具面向跨平台 (macOS + Windows + Linux) 或共享复杂 CPU 核心 (`snap` 当前定位: CLI / 无头管线 / 跨端标注与撤销栈 / `oxipng` / `ravif` / `tiny-skia` / 滚动拼接 / OCR 行聚类)**: **「Rust 跨端核心 + 薄原生 Swift/SwiftUI 壳层」是客观最优解**, 兼得安全 Rust `1.25x-2.73x` CPU 优势、三端单一真源与实测 **`0 KB` / `0 ms`** 的 `staticlib` 零混编税, 但必须严守两条不可妥协的工程红线:
   - **热路径禁止 JSON-over-FFI**: `60/120Hz` 交互、拖拽与渲染状态同步必须走 `#[repr(C)]` 扁平结构体 / 借用缓冲 (`7.5 ns/次`), JSON (`26.0 us/次`, 慢 `3,296x`) 严格限定在低频设置页与一次性命令;
   - **硬件可加速路径必须下沉 Apple 硬件框架**: 抓屏、4K 实时暗幕/缩放预览、模糊卷积与离线 OCR 持续交由 CoreGraphics / Metal (`21x-48x`) / `vImage` (`2.81x`) / Vision 执行, 不在单线程 CPU 上重复造轮子。

## 5. 修订记录

| 日期       | 修订                                                                                                                                                                                                                                                                                                                                                       |
| ---------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 2026-12-18 | 初稿: 沉淀 macOS 27.2.1 `arm64` 唤醒耗时瀑布与 `<= 36ms` 裸机烤机、`ImageIO` 硬件媒体引擎与无损编码器实测对比、Apple Vision 4K 瓦片与马克笔像素精修基准 (对应 [ADR 0050](../adrs/0050-snap-warm-standby-export-queue-and-native-ui.md))                                                                                                                    |
| 2026-12-18 | 回填终验收黑盒实测数据: 热待机三预设中位数 `28.89 / 32.41 / 30.62ms` (进程内切换 `2.19-2.26ms`、并发压图期间 `28.20ms`)、20 次 4K 唤醒内存平坦稳态 (`11 MB -> 146-149 MB`, `0 MB/wake` 增长)、导出队列 HUD (`253.1ms`, `3.19s` 自动退出) 与 SwiftUI 设置窗 (`447.9ms`)                                                                                     |
| 2026-12-18 | 补录 §1.4 macOS 100% 彻底去 `xcap` 三处实测对撞数据 (`list_display_summaries_macos` 100% 一致、`capture_isolated_window_macos` 精确反预乘、`scroll_macos` `6.87ms` / 降 ~23x 内存) 与窗口/元素精准吸附校准 (`0px` 内缩、`19pt`/`10pt`/`4pt`、`layer 0\|3\|8`、Bundle ID 过滤、AX 裁切与热待机原子快照)                                                     |
| 2026-12-18 | 新增 §4 Rust vs Swift 六项同算法压测报告 (M5 Max / macOS 27.2.1 / FNV-1a 校验和全一致): CPU `1.25x-2.73x`、GUI 混编 `0 KB / 0 ms` 零税、`#[repr(C)]` `7.5 ns` vs JSON `26 us`、Metal `21x-48x` & `vImage` `2.81x` 与混合架构选型定论                                                                                                                       |
| 2026-12-18 | 终验收收敛定稿: 回填热待机内存 `766 -> 73-74 MB` (`-90.5%`, `MmapU32Buffer`/`MmapU8Buffer` + GPU fence + `1x1` 收缩 + `maximumDrawableCount=2`)、热唤醒 `23.7-28.3ms`、4K `ImageIO` PNG `73.4ms` (`-35%` 体积)、零拷贝 `RgbView` OCR (`~83.5 MB`/次)、`10,063,888 B` (`9.60 MiB`) 发行包、`162/162` Rust 单测与 17 轮安全收敛 (`2 P0 + 4 P1 + 18 P2` 清零) |
