# ADR 0053: `snap` 采用匿名 `mmap` 像素缓冲、有序 GPU/WindowServer 卸载与 120Hz 增量合成管线

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-18
> **决策者**: 沈委
> **标签**: [产品, 性能, 内存管理, 渲染, macOS]
> **影响范围**: packages/snap

---

## 上下文与问题 (Context & Problem)

在 [ADR 0050](0050-snap-warm-standby-export-queue-and-native-ui.md) 与 [ADR 0051](0051-snap-rust-core-native-shell-and-c-abi-boundary.md) 落地 `<= 36ms` 极速热待机与原生薄壳架构后, 在 macOS 27.2.1 (`4128x2694` 2x Retina) 上的长时间连续压测暴露了三类深层性能与内存稳态瓶颈:

1. **macOS 26/27 `xzone` `libmalloc` 大块缓冲滞留**: 单张 4K 帧缓冲高达 `44.5 MB`, 通过常规堆 `Vec<u32>` / `Vec<u8>` 反复分配与释放时, 即使会话结束已 `drop`, `xzone` 分配器仍将数十至数百 MB 保留在 `Malloc Large` 缓存池中不归还 OS; 叠加隐藏态 `CAMetalLayer` 的 3 份 drawable 与 4K `NSWindow` backing store, 导致 `_warm` 空闲 `phys_footprint` 一度在唤醒后从 `11 MB` 飙升至 `766 MB`、初步治理后仍停留在 `146-149 MB`;
2. **4K 120Hz 拖拽与多屏交互的全屏冗余重绘**: 早期合成器在每次鼠标移动或手柄拖拽时对整幅 `11.1M` 像素全屏重算暗幕并整帧 CPU->GPU 上传, 同时磨砂背衬、4K OCR 裁剪、滚动拼接与异步历史落盘存在大缓冲重复拷贝与无保护重分配;
3. **跨平台维护与收益平衡**: 所有内存与渲染优化必须在不破坏 `<= 36ms` 热唤醒 SLA、不引入 1px 视觉伪影、且保持 Windows / Linux 编译路径零回归的前提下完成。

## 放弃掉的替代方案 (Options Considered & Rejected)

**[方案 A: 仅靠 `malloc_zone_pressure_relief(NULL, 0)` 或 `madvise(MADV_FREE_REUSABLE)` 催促系统回收常规 `Vec` 堆内存]**

放弃理由: 实机 `footprint -p` 烤机证伪。在 macOS 26/27 的 `xzone` `libmalloc` 分配器下, 对常规 `Vec` 大块像素缓冲调用 `malloc_zone_pressure_relief` / `madvise` 实测回收量为 **`0 KB`**, 无法解除 `Malloc Large` 滞留。

**[方案 B: 在隐藏窗口上启用 `NSWindow::setOneShot(true)` 自动销毁 backing store]**

放弃理由: `setOneShot:` 在 macOS 27 上已属废弃 API, 既存在未来系统行为漂移风险, 也无法与预热窗口的确定性 `CAMetalLayer` 生命周期协同。

**[方案 C: 每次会话结束销毁 `NSWindow`、下次热唤醒重新创建窗口]**

放弃理由: 实测破坏 `<= 36ms` 唤醒硬红线 (重新与 WindowServer 建立窗口与图层上下文将把唤醒重新推回 `> 50ms`)。

**[方案 D: 将整个叠加层合成器完全重写为复杂 Metal Compute Shader 管线]**

放弃理由: 实测落地脏矩形增量合成 + `DrawableDirtyTracker` 后, 120Hz 交互帧时间已压入 `< 2ms` 且 6 帧像素 0-bit 偏差; 在此之上全量重写 Metal Shader 边际收益急剧递减, 且会割裂非 macOS 平台的软渲染一致性。

**[方案 E: 对磨砂背衬缓存 (`FrostedBackdropCache`) 采用稀疏网格抽样哈希加速命中]**

放弃理由: 实机回归证实稀疏抽样会漏检 1px 细十字准星或标注边线变化, 造成选区局部脏影; 必须改用全区精确 `u64` 双字哈希保证零视觉失真。

## 决策与理由 (Decision & Why)

1. **匿名 `mmap` 像素大缓冲 (`MmapU32Buffer` / `MmapU8Buffer`, `src/render/metal.rs`, `src/compositor.rs`, `src/export.rs`)**:
   - 对 4K 帧级像素缓冲 (`orig_argb`、`MetalSurface::staging` 与导出大缓冲) 在 macOS (`#[cfg(target_os = "macos")]`) 侧直接经 `libc::mmap(MAP_PRIVATE | MAP_ANON)` 分配、随 `Drop` 立即 `libc::munmap` 硬归还 OS (绕过 `xzone` `libmalloc` `Malloc Large` 缓存池), 非 macOS 平台 (Linux / Windows) 透明回退 `Vec`;
   - 配合 `checked_next_multiple_of` 防页对齐溢出, 将 `Malloc Large` 从 `98 MB` 压至 `12 MB`, 热待机空闲 `phys_footprint` 从 `766 MB -> 554 MB -> 160 MB -> 118 MB -> 73-74 MB` (**`-90.5%`**, `~30 MB` 映射体 + `43 MB` SkyLight 固定窗口底账, 连续唤醒 `0.0 MB` 增长)。
2. **有序 WindowServer / Metal 卸载时序与双缓冲脏区跟踪 (`src/overlay.rs`, `src/pal/macos.rs`, `src/render/metal.rs`, `src/text.rs`)**:
   - 会话退出在 `drop(app)` 之前严格按序执行: `detach_fast_freeze_layer` -> `hide_macos_overlay_window` (`orderOut`) -> `reset_macos_overlay_layer` 卸载旧 `CAMetalLayer` 并执行 `setFrame_display(1x1, true)` 释放 4K 窗体像素背板 -> `MetalSurface::drop` 同步 GPU completion fence 并收缩 `drawableSize(1x1)` 与 `setDevice(None)` -> 释放会话 `MmapU32Buffer` 并裁剪 `TextEngine` 空闲缓存;
   - 将 `CAMetalLayer.maximumDrawableCount` 从 `3` 降至 `2` 并引入 `DrawableDirtyTracker` 按 drawable 索引合并跨帧脏矩形, 兼顾零三帧陈旧像素残留与立省 `44.5 MB` 活跃显存。
3. **120Hz 增量合成、零拷贝管线与原生硬件加速 (`src/compositor.rs`, `src/render/parallel.rs`, `src/ocr.rs`, `src/export.rs`, `src/scroll.rs`, `src/pin_macos.rs`, `src/history.rs`, `src/plugin/optimize.rs`)**:
   - **增量合成**: 引入 `BufBaseState` + `blit_dimmed_with_reveal_subrect` 局部更新暗幕与高亮区, 叠加多屏 `MonitorDirtyMask` 与全区精确 `u64` 双字哈希 `FrostedBackdropCache`, 经 6 帧 0-bit diff 验证无损且支撑 120Hz 丝滑拖拽;
   - **零拷贝 4K OCR 与硬件编解码**: `src/ocr.rs` 引入 `RgbView::ArgbCrop` 消除 4K OCR 每次触发 `~83.5 MB` 拷贝; `src/export.rs` 在 macOS 优先直调 Apple `ImageIO` (`CGImageDestination`, 4K 快速 PNG `73.4ms`, 体积降 `-35%`) 与 `Accelerate/vImage` (`vImageScale_ARGB8888` / `vImageBoxConvolve_ARGB8888`);
   - **子系统全链路去抖动**: `ScrollStitcher` (`src/scroll.rs`) 采用 slab 分段画布消除中途 `realloc` 掉帧并并行化行签名; `PinHudView` (`src/pin_macos.rs`) 改由 GPU `CALayer` 承载贴图实现零 CPU 悬停缩放; 历史落盘由 `HISTORY_IO_LOCK` (`src/history.rs`) 异步串行化; `builtin.optimize` 经 `cached_bounded_pool` (`src/plugin/optimize.rs`) 复用有界 `rayon` 线程池。

## 后果与权衡取舍 (Consequences & Trade-offs)

**正面收益**

- **热待机内存稳态跨越式收敛**: 空闲 `phys_footprint` 从 `766 MB` 降至 `73-74 MB` (`-90.5%`), `CoreAnimation = 80 KB`, `IOSurface = 32 KB`, 多次 4K 连续唤醒 `0.0 MB` 增长, 同时保持 `23.7-28.3ms` (`min 16.4-18.8ms`, `focus=100%`) 的 `<= 36ms` 瞬时唤醒体验;
- **端到端低延迟与高帧率**: 120Hz 增量拖拽零卡顿、4K 快速 PNG 降为 `73.4ms` (`-35%` 体积)、4K OCR 每次省 `~83.5 MB` 内存拷贝、长截屏与钉图零主线程卡顿;
- **跨平台代码整洁**: `MmapU32Buffer` / `MmapU8Buffer` 封装在单一抽象后, 非 macOS 平台 (Linux / Windows) 零侵入自动回退 `Vec` 标准实现。

**代价与风险**

- **封装少量受控 `unsafe` 系统调用 (`libc::mmap`/`munmap`) 与 Metal 生命周期顺序约束**: 必须在 `MmapU32Buffer`/`MmapU8Buffer` 内部通过 `checked_next_multiple_of`、零长度守卫与 `Drop` 单测严格封装, 且任何修改 `_warm` 退出路径的改动必须保持「先卸载图层与 GPU fence, 再 `drop(app)`」顺序, 否则会导致 `IOSurface` 重新驻留;
- **SkyLight 43 MB 固定窗口底账不可进一步消除**: 保留预热 `NSWindow` 句柄是换取 `<= 36ms` 唤醒的物理代价, 用户若追求 `0 MB` 常驻可关闭 `warmStandby` 或依赖 30 分钟空闲 TTL 自动退出归零。

## 验证方式与关联引用 (Validation & References)

- 完整架构时序图、内存分层归因与符号级契约见 [性能、内存稳态与安全加固设计](../designs/performance-and-stability-hardening.md);
- 实测烤机数据与收敛曲线见 [macOS 唤醒耗时、图像编码器与离线 OCR 实测基准](../designs/macos-latency-and-codec-benchmarks.md);
- 关联决策: [ADR 0050](0050-snap-warm-standby-export-queue-and-native-ui.md) / [ADR 0051](0051-snap-rust-core-native-shell-and-c-abi-boundary.md) / [ADR 0054](0054-snap-defense-in-depth-ipc-ffi-and-process-lifecycle.md);
- 自动化校验: `cargo test --workspace` (`162/162` PASS, 含 `MmapU32Buffer` / `DrawableDirtyTracker` / 6 帧 0-bit diff / `ScrollStitcher` / `cached_bounded_pool` 回归单测)、`packages/snap/scripts/verify-release.sh` 与 `taut` 3 包 (`0` findings) 及实机 `footprint -p` 多轮压测。
