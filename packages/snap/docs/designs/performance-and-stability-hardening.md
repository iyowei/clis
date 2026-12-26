# snap 性能、内存稳态与安全加固设计

> 文档类型: 产品级设计
> 适用对象: 本仓维护者与 AI Agent
> 前置: [snap 产品文档入口](../README.md) / [系统架构与跨平台后端设计](snap-architecture.md) / [Rust Workspace 治理与原生 CLI 工程标准](../../../../docs/designs/rust-workspace-governance.md)
> 权威决策: [ADR 0050](../adrs/0050-snap-warm-standby-export-queue-and-native-ui.md) / [ADR 0051](../adrs/0051-snap-rust-core-native-shell-and-c-abi-boundary.md) / [ADR 0053](../adrs/0053-snap-mmap-pixel-buffers-and-incremental-120hz-pipeline.md) / [ADR 0054](../adrs/0054-snap-defense-in-depth-ipc-ffi-and-process-lifecycle.md)
> 实测基准: [macOS 唤醒耗时、图像编码器与离线 OCR 实测基准](macos-latency-and-codec-benchmarks.md)

本文沉淀 `snap` 在 **macOS 内存稳态治理 (`766 MB -> 73-74 MB`, `-90.5%`)**、**120Hz 增量合成与硬件加速管线** 以及 **五维纵深安全与进程生命周期防线** 的权威工程规范。所有设计约束均直接锚定至 `packages/snap/src/` 源码符号与自动化回归测试。

---

## 1. 内存稳态与 macOS `xzone` / GPU / WindowServer 生命周期治理

### 1.1 macOS 26/27 `xzone` `libmalloc` 滞留机理与 `mmap`/`munmap` 分配边界

在 macOS 26/27 (`arm64`) 上, 系统默认 `xzone` `libmalloc` 分配器对大块堆分配 (`Malloc Large`, 如单张 4K 帧 `4128 x 2694 x 4 = 42.42 MiB`) 采用延迟复用的 `Malloc Large (empty)` 缓存池策略。经实机 `vmmap` 与 `footprint` 验证:

- 释放 Rust `Vec<u32>` / `Vec<u8>` 后, 即使立即调用 `malloc_zone_pressure_relief(NULL, 0)`、`malloc_zone_pressure_relief(NULL, 1TB)` 或 `madvise(MADV_FREE_REUSABLE)`, `xzone` 仍不会将已归还的大页立即退还内核;
- 唯有绕过 `libmalloc`, 直接通过匿名私有内存映射 (`libc::mmap` with `MAP_PRIVATE | MAP_ANON`) 申请并在 `Drop` 时执行 `libc::munmap`, 物理页才会在释放瞬间 100% 归零归还操作系统。

为此, `snap` 对所有 `>= 4 MiB` 的长驻或高频像素缓冲建立明确的跨平台分配边界:

| 抽象类型 (`file:symbol`)         | macOS 实现                                                                                          | 非 macOS 实现                            | 覆盖场景与生命周期                                                                                            |
| -------------------------------- | --------------------------------------------------------------------------------------------------- | ---------------------------------------- | ------------------------------------------------------------------------------------------------------------- |
| `render/metal.rs::MmapU32Buffer` | `MAP_PRIVATE \| MAP_ANON`, `Drop` 即 `munmap` (`checked_mul` 防溢出)                                | 仅 `#[cfg(target_os = "macos")]`         | `MetalSurface::staging` (42.5 MiB), `MonitorCanvasCache::orig_argb`, `OverlayScratch::{blur_temp, loupe_src}` |
| `render/metal.rs::MmapU8Buffer`  | `MAP_PRIVATE \| MAP_ANON`, `try_ensure_len` 使用 `checked_next_multiple_of(16 KiB)`                 | 仅 `#[cfg(target_os = "macos")]`         | `OverlayScratch::{pixmap_buf, blur_rgba}`, 导出大缓冲克隆                                                     |
| `compositor.rs::PixelU32Buffer`  | `PixelU32Buffer::Mmap(MmapU32Buffer)` (`zeroed()` 零单线程 `memset`, 按页缺页并由 `rayon` 并行填充) | 透明回退 `PixelU32Buffer::Vec(Vec<u32>)` | `MonitorCanvasCache::orig_argb` (`Arc<PixelU32Buffer>`), `pal/macos.rs::CapturedCgDisplay::to_argb_u32()`     |
| `compositor.rs::ScratchBytes`    | `>= 4 MiB` 走 `MmapU8Buffer`, 失败自动回退 `Vec<u8>` (`EXPORT_MMAP_THRESHOLD_BYTES`)                | 透明回退 `Vec<u8>`                       | 覆盖层临时绘制与 `from_slice_for_export` (Mosaic / Loupe 导出防 `_warm` 驻留 `+44-89 MB` 膨胀)                |

关键边界守卫:

1. **零单线程清零**: `CapturedCgDisplay::to_argb_u32()` 直接写入 `PixelU32Buffer::zeroed(w * h)`, 内核匿名零页由 `rayon` 并行线程首次写入时按需缺页, 相比 `vec![0xFF00_0000; w * h]` 省去一遍 44.5 MB 单线程 `memset` (`-2~3 ms`) 且 `Drop` 后零 `xzone` 残留;
2. **导出路径防 `_warm` 膨胀**: `compositor.rs::composite_crop_rgba` (马赛克) 与 `apply_spotlight_loupes_rgba` (局部放大镜) 均通过 `ScratchBytes::from_slice_for_export(out_rgba)` 复制选区底图, `>= 4 MiB` 自动走 `MmapU8Buffer` 并在导出返回时立刻 `munmap`, 避免长驻 `_warm` 在真实导出后永久攀升 `+44-89 MB`。

### 1.2 热待机卸载严格时序 (WindowServer + Metal IOSurface 零残留)

实机 `vmmap` 证明, 若在 `CAContext` 脱离 `CAMetalLayer` 之前先 `drop(OverlayApp)` / `MetalSurface`, 或在隐藏窗口收缩时使用 `display: false`, SkyLight 会继续持有 `CAMetalLayer` 上一帧提交的 4K IOSurface (`owned unmapped`, 每张 42.42 MiB)。

`WarmStandbyApp::deactivate_session` 与 `WarmStandbyApp::finish_active_if_done` (`overlay.rs`) 物理强制如下卸载时序:

```text
会话结束 / Esc 取消 / 导出投递完成
  |
  v  [Step 1] 脱离冻结层与 WindowServer 隐藏 (CAMetalLayer 必须先于 MetalSurface::drop 摘除)
  +-- pal::macos::detach_fast_freeze_layer(&slot.window)
  +-- pal::macos::hide_macos_overlay_window(&slot.window)     // orderOut(None)
  +-- pal::macos::reset_macos_overlay_layer(&slot.window)
  |     +-- remove_fast_freeze_sublayers + root_layer.setContents(None)
  |     +-- view.setLayer(Some(&idle_dim_1x1))                // 先将 CAMetalLayer 替换为 1x1 纯色层
  |     +-- ns_window.setFrame_display(tiny_1x1, true)        // 已隐藏状态 display=true (0 闪烁), 迫使 SkyLight 释放 4K backing
  |     +-- CATransaction::commit() + CATransaction::flush()
  |
  v  [Step 2] 释放单实例锁与 Rust 侧大像素缓冲
  +-- app.release_instance_lock()
  +-- app.release_session_buffers()                           // 清空 surfaces / monitors / windows_z / scratch
  +-- drop(app)
  |     +-- MetalSurface::drop                                // render/metal.rs
  |           +-- queue.commandBuffer() -> commit() -> waitUntilCompleted()  // GPU 完成栅栏, 确保无在途 drawable 引用
  |           +-- layer.setDrawableSize(1x1) + setContents(None)
  |           +-- layer.removeFromSuperlayer() + setDevice(None)
  |           +-- CATransaction::commit() + CATransaction::flush()
  |           +-- MmapU32Buffer::drop -> libc::munmap (42.5 MiB 归零)
  |
  v  [Step 3] 文本缓存与延迟堆裁剪
  +-- TextEngine::global().clear_cache()                      // 释放 MacComplexLineCache
  +-- schedule_delayed_idle_heap_trim()                       // 400ms 延迟裁剪, 下次唤醒经 IDLE_TRIM_GEN 原子取消
```

### 1.3 内存优化演进与硬件底板归因 (`-90.5%`)

在 macOS 27.2.1 (`arm64`, `4128 x 2694` 2x Retina) 经 15 轮全 4K 唤醒后的实机 `phys_footprint` / `vmmap` 演进曲线:

| 阶段                                            | 热待机稳态 `phys_footprint` | 关键变化与实测归因                                                                                                                                                                                             |
| ----------------------------------------------- | --------------------------: | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 初始基线 (`#138`)                               |                    `766 MB` | `fontdue` 全字库 + `xcap` 多份拷贝 + 三缓冲未释放 + `OverlayApp` 缓存滞留                                                                                                                                      |
| 零 `fontdue` / 原生抓屏 (`#143`)                |                    `554 MB` | 移除 macOS `fontdue`, 切至 AppKit/CoreText 原生光栅化与 `CGWindowListCreateImage`                                                                                                                              |
| 热待机按需释放 + 双缓冲 (`#233`)                |                    `160 MB` | `maximumDrawableCount = 2`, 隐藏时释放 `OverlayApp`, 仍滞留 2 份 `xzone` `Malloc Large` (`98 MB`) 与 2 份 `owned unmapped`                                                                                     |
| Round 1 `MetalSurface::staging` `mmap` (`#253`) |                    `118 MB` | `staging` 迁至 `MmapU32Buffer` (`-42 MB`), `Malloc Large` 降至 `55 MB`, `owned unmapped` 降至 `1` 份 (`43 MB`)                                                                                                 |
| Round 2-3 全 `mmap` + 有序卸载 (`#285`)         |   **`73-74 MB`** (`-90.5%`) | `to_argb_u32()` 迁至 `PixelU32Buffer::Mmap`, `OverlayScratch` 全 `mmap`, `reset_macos_overlay_layer` 先于 `drop(app)` + GPU 栅栏; 15 轮唤醒 `Wake #10 -> #15` 增长 **`0.0 MB`**, 30 分钟空闲 TTL 后归零 `0 MB` |

最终 `73-74 MB` 的 `vmmap` 物理构成已触达 OS/硬件底板:

- **`~30 MB` 进程映射内存**: `Malloc Large = 12 MB` (3 个苹果 `AGXMetal`/`AppKit`/`CoreGraphics` 运行时区域, 0 字节 `snap` 自有像素缓冲), `CoreAnimation = 80 KB`, `IOSurface = 32 KB`, 其余为可执行代码段与基础运行时;
- **`43 MB` `owned unmapped` (1 个区域)**: SkyLight 为常驻复用的 1 个 `WarmWindowSlot` 保留的恒定单窗体核态底板。实测证明若在空闲时销毁重建 `NSWindow` 以回收此 `43 MB`, 唤醒中位数会从 `23-28 ms` 退化至 `55-90 ms`, 破坏 `<= 36 ms` SLA, 因此显式保留该单一常驻窗体槽位并停止继续优化。

---

## 2. 120Hz 增量合成、硬件加速与零拷贝管线

### 2.1 120Hz 增量脏区合成与毛玻璃缓存

在 4K Retina (`4128 x 2694`) 下, 全屏暗幕混合与回拷单帧即消耗 `89 MB` 内存读写带宽。`snap` 通过五层协同机制将 120Hz 悬停与选区拖拽的稳态 CPU 耗时压至 `< 2 ms`:

1. **增量脏区合成 (`compositor.rs::BufBaseState` + `render/parallel.rs::blit_dimmed_with_reveal_subrect`)**:
   - 按 `(buf_ptr, cache_ptr, mon_w, mon_h)` 与 8 点边界哨兵 (`sample_buf_sentinel`) 追踪持久暂存区基线状态;
   - 仅还原上一帧记录的叠加层脏矩形 (`overlay_rects`) 与选区揭示对称差条带 (`push_rect_diff(prev_reveal XOR cur_reveal)`), 当累计脏面积超过屏幕 `65%` 时自动回退全帧并行 blit;
   - `blit_dimmed_with_reveal_subrect` 对面积 `>= 65_536` 的块走 `rayon` 并行, 对细长条带走零调度开销紧致串行循环, 单测 `incremental_overlay_render_matches_full_frame_bit_exact_across_hover_drag_and_toolbar` 证明连续 6 帧状态切换与全帧渲染 **0-bit 像素误差**。
2. **精确全区毛玻璃背板缓存 (`compositor.rs::FrostedBackdropCache`)**:
   - 8 槽 LRU 缓存位于 `OverlayScratch`, 键包含 `(cache_ptr, rect, rad_bits, blur_radius, tint, bg_fingerprint)`;
   - `fingerprint_frosted_bg` 采用全区域双像素 `u64` 步进哈希 (`600 x 40` 工具栏 `< 8 us`), 取代早期稀疏网格采样 (稀疏采样在实测中漏检穿过毛玻璃背后的 1px 十字准星线), 确保任意单像素变化均精确失效, 静态工具栏/提示条完全跳过 `vImage`/CPU 模糊。
3. **跨换页脏区上传与多屏脏掩码**:
   - `render/metal.rs::DrawableDirtyTracker` 按 `MTLTexture` 指针追踪双缓冲 (`maximumDrawableCount = 2`) 各自的累积脏矩形并集, 避免子区域 `replaceRegion` 在前后台纹理轮换时产生残影;
   - `overlay.rs::MonitorDirtyMask` 仅重绘实际受影响的显示器表面, 避免多屏环境下副屏陪跑。
4. **单次融合 `CATransaction` 唤醒 (`pal/macos.rs::attach_fast_freeze_and_activate_macos_overlay`)**:
   - 将零拷贝 `CGImage` 冻结层挂接 (`attach_fast_freeze_layer_in_txn`) 与窗口置顶激活 (`orderFrontRegardless` + `activateWithOptions` + `makeKeyAndOrderFront`) 融合进单次无动画 `CATransaction::begin()/commit()/flush()`, 省去唤醒关键路径上 1 次同步 WindowServer 往返, 实测 Karabiner 极简环境 15 轮热唤醒中位数 **`23.7-28.3 ms`** (`--preset full` 最低 `17.53 ms`, 15/15 `focus` 与 `layer=1000` 命中)。

### 2.2 全链路硬件加速与零拷贝模块矩阵

| 子系统                 | 核心符号 (`packages/snap/src/`)                                         | 工程机制与实测收益                                                                                                                              |
| ---------------------- | ----------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------- |
| **4K 快速 PNG 编码**   | `pal/macos.rs::encode_fast_png_macos`, `export.rs`                      | 直接调用 Apple `ImageIO` (`CGImageDestination`), 4K 无损编码中位数 **`73.4 ms`** (快于纯 Rust 编码且输出体积小 `~35%`), 不透明图直出 24-bit RGB |
| **缩放与模糊加速**     | `pal/macos.rs` (`vImageScale_ARGB8888`, `vImageBoxConvolve_ARGB8888`)   | 调用 `Accelerate/vImage` NEON + AMX 硬件卷积与 Lanczos 缩放, 2x Retina 缩图前后正确执行预乘/解预乘避免暗边                                      |
| **4K 离线 OCR 零拷贝** | `ocr.rs::RgbView` (`RgbView::ArgbCrop`), `prepare_view_tile_for_vision` | 直接在 `MonitorCanvasCache::orig_argb` 上零拷贝切片并融合瓦片填充, 省去 `44.5 MB` 全帧 RGBA 副本 + `~39 MB` 6 瓦片中间缓冲 (`~83.5 MB`/次触发)  |
| **滚动长截图拼接**     | `scroll.rs::ScrollStitcher`                                             | 连续预分配 slab 内存 + 并行行特征签名计算, 消除逐帧重分配与主线程卡顿                                                                           |
| **桌面置顶贴图**       | `pin_macos.rs::SnapPinHudView`, GPU `CALayer`                           | 主图直接绑定 `CALayer.contents = CGImage` 零 `drawRect` 拷贝; `mouseMoved:` 仅在 `hover_zone` 变化时触发 HUD 重绘                               |
| **历史异步持久化**     | `history.rs::record_capture_async`, `HISTORY_IO_LOCK`                   | 图像与缩略图编码在锁外后台线程完成, `HISTORY_IO_LOCK` 仅串行化 `index.json` FIFO 裁剪与原子替换, 退出主路径零阻塞                               |
| **有界线程池复用**     | `plugin/optimize.rs::cached_bounded_pool`                               | 复用按并发度缓存的 `Arc<rayon::ThreadPool>`, 避免高并发导出队列反复创建销毁 OS 线程                                                             |

---

## 3. 纵深安全与稳定性防御矩阵

经 17 轮增量专项审计与连续 6 轮零发现收敛 (`2 P0 + 4 P1 + 18 P2` 全部闭环清零), `snap` 在 5 大攻击面与故障边界上建立不可退化的物理防线:

| 防御维度                               | 强制不变式                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         | 源码符号锚点 (`packages/snap/src/`)                                                                                                                                                                                                                                                                                                                                                                              | 自动化回归测试锚点                                                                                                                                                                           |
| -------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **1. FFI 与 `unsafe` 自包含边界**      | 4/4 `extern "C"` 回调全部 `catch_unwind(AssertUnwindSafe(...))` + 指针判空; 所有进入 C/ObjC 的缓冲尺寸在 `unsafe` 前自包含校验 (`validate_rgba_dimensions` / `validate_vision_rgbx_bounds` / `NSBitmapImageRep` 宽高与 `bytesPerRow` 核验); 非 AppKit 线程 ObjC 分配必包 `autoreleasepool`; `mmap` 对齐采用 `checked_next_multiple_of` 防溢出                                                                                                                                                                                      | `export_queue.rs::{poll_state_cb, on_card_click_cb}`, `settings_macos.rs::{on_swift_action, free_rust_cstring}`, `export.rs::{validate_rgba_dimensions, encode_avif_preset}`, `ocr.rs::validate_vision_rgbx_bounds`, `pal/macos.rs::copy_image_to_clipboard_macos`, `render/emoji.rs::rasterize_emoji_pixmap`, `render/metal.rs::MmapU8Buffer::try_ensure_len`                                                   | `encode_avif_preset_rejects_zero_short_and_overflow_buffers`, `validate_vision_rgbx_bounds_rejects_zero_overflow_and_short_buffers`, `mmap_u8_buffer_rejects_overflow_and_allocates_cleanly` |
| **2. 本地 IPC 与文件系统隔离**         | Unix 套接字与锁文件强制 `0o600` + `O_NOFOLLOW` + `flock`; `accept()` 后强制 `libc::getpeereid` 同 UID 鉴权; 私有目录在 `set_permissions(0o700)` **之前**先验 `symlink_metadata` (`!is_symlink && is_dir && uid == geteuid()`); 临时与原子写使用 `create_new(true)` + `0o600` + `O_NOFOLLOW`; Spool 孤儿清扫与 `.thumb.png` 缺失优雅降级 (回退 SF Symbol 不中止导出); 外部命令路径参数统一 `--` 隔离防参数注入                                                                                                                      | `warm.rs` (`getpeereid`, `0o600`), `lock.rs`, `config.rs::{ensure_private_dir, write_private_atomic}`, `history.rs::{ensure_private_dir, write_private_file}`, `export_queue.rs::{read_regular_file_nofollow, safe_optional_spool_thumb_path}`, `pal/macos.rs::{write_temp_clipboard_image, reveal_in_finder}`, `pin_macos.rs::{verified_pin_registry_dir, register_pin_pid}`, `overlay.rs::external_and_finish` | `write_private_file_refuses_to_follow_symlink`, `read_regular_file_nofollow_enforces_size_cap`, `optional_thumb_path_degrades_on_missing_but_rejects_escape_and_symlinks`                    |
| **3. 有界 I/O 与输入防 DoS**           | 4/4 `BufReader` 管道/套接字读取严格上限 (`warm.rs` 服务端 `16 KiB` / 客户端 `1 KiB`, `_pin` 与 `scroll_macos` `stdout` `64 KiB`); 配置与语种读取上限 `2 MiB` (`MAX_CONFIG_BYTES`); Spool/Pin 像素文件上限 `256 MiB` (`read_regular_file_nofollow` 采用 `take(max + 1)`); `_pin`/`_scroll` 浮点参数强制有限且有界 (`NaN`/`inf`/超限返回 `rc=2`); `_pin` 退出清理仅删除规范 `temp_dir()` 下 `snap-pin-` 内部交接文件 (绝不误删用户原图); `install-snap.sh` 严格校验 `VERSION`/`REPO` 正则、强制 `.sha256` 校验与解压后非符号链接核验 | `warm.rs::read_bounded_line`, `i18n.rs::read_bounded_utf8_file`, `config.rs`, `cli.rs::{parse_finite_f64, parse_bounded_dim}`, `pin.rs::is_internal_pin_handoff_file`, `export_queue.rs::read_regular_file_nofollow`, `packages/snap/scripts/install-snap.sh`                                                                                                                                                    | `read_regular_file_nofollow_enforces_size_cap`, `is_internal_pin_handoff_file` 单测, CLI 边界输入黑盒验收                                                                                    |
| **4. 长驻进程零僵尸生命周期**          | 长驻进程 (`snap _warm`, `snap settings`, `snap history`, `snap _export-queue`) 派生脱离式子进程严禁 `std::mem::forget(child)` 或丢弃未回收句柄, 全部经 `reap_detached_child` (`snap-reaper` 零轮询 `child.wait()`) 异步回收; **严禁**修改全局 `SIGCHLD = SIG_IGN` 以免破坏 `config.rs` 外部插件同步 `child.wait()`                                                                                                                                                                                                                 | `export_queue.rs::reap_detached_child` (覆盖 `export_queue.rs` 1 处 + `overlay.rs` 3 处 + `settings_macos.rs` 1 处 + `history_macos.rs` 2 处, 共 7/7 脱离派生点)                                                                                                                                                                                                                                                 | `reap_detached_child_reaps_short_lived_process_without_zombie` (`libc::kill(pid, 0) == -1 && ESRCH`)                                                                                         |
| **5. 跨 OS `#[cfg]` 纯净与零冗余依赖** | 全部 `objc2-*` / `Accelerate` / `ImageIO` / `Vision` / `mmap` 代码严格隔离于 `#[cfg(target_os = "macos")]`; macOS 零 `xcap` / `fontdue` / `arboard` 回退依赖; 剪枝未使用 `objc2-*` 特性保持 release 产物 `~10.06 MB` 单架构纯净 (`0` 非系统动态库); `oxipng` 严格封装在 `plugin/optimize.rs` 内                                                                                                                                                                                                                                    | `packages/snap/Cargo.toml`, `packages/snap/src/pal/`, `packages/snap/src/plugin/optimize.rs`                                                                                                                                                                                                                                                                                                                     | `verify-release.sh` (7 项产物与隔离闸门), `taut` 静态探针                                                                                                                                    |

---

## 4. 验证门禁、体检闭环与反漂移纪律

任何涉及 `packages/snap` 性能、渲染、IPC、FFI 或进程生命周期的改动, 交付前必须串联通过以下 5 道门禁:

1. **Rust 静态与单测全绿**: `bun scripts/lint-rust.ts --check` (`rustfmt --edition 2024`, `clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `snap` 单测当前 `201/201` PASS);
2. **Release 新鲜构建与 7 项交付校验**: `cargo build --release -p snap` + `packages/snap/scripts/verify-release.sh` (默认全跑、**禁止 `--skip-mtime`**, 校验新鲜度、单架构 `arm64`、0 非系统 dylib、`--version`、`--lang en` 零 CJK、`builtin.optimize` 识别与内核 `0` `oxipng` 泄漏);
3. **跨栈体检闭环 (`taut`)**: `bun packages/taut-cli/src/cli.ts packages/snap --only copy,artifact --lang en --json` 返回 `passed: true` 且 `0` findings;
4. **全仓工程闸门**: `bun run ci -- --only <step>` (逐项执行 `lint:tools` / `lint:deps` / `lint:cli` / `lint:platform` / `lint:lockfile` / `lint:refs`);
5. **实机黑盒验收基线**:
   - Karabiner 极简环境 (`PATH=/usr/bin:/bin`) 下 `minimal`/`mosaic`/`full` 热唤醒中位数 `<= 36 ms`, `focus` 与 `layer=1000` 100% 命中;
   - 10-15 轮全 4K 唤醒后 `phys_footprint` 稳定于 `~73-74 MB` (`0 MB` 增量泄漏);
   - 缺失 `.thumb.png` 的并发导出任务正常完成且 Export HUD 无抢焦点、完成后自动退出零僵尸;
   - 非法 CLI 参数 (`NaN`/`inf`/超界) 干净退出 `rc=2`, 损坏或 `> 2 MiB` 配置文件安全回退, `_pin` 绝不误删用户原生 PNG, 验收结束后 0 遗留测试进程与临时目录。

**反漂移收敛判据**: 后续仅在实机观测到 `> 10%` 端到端耗时退化、`> 10 MB` 稳态内存上涨或明确安全/正确性缺陷时才开启新一轮优化; 对于 `< 5%` 收益的微调 (如全 Metal Compute Shader 改写或自研等宽 ASCII 字形图集) 显式标记为边际收益递减, 避免破坏已验证的稳定性基线。

### 4.1 本地性能观测与 `snap perf` 自查闭环

为持续定位唤醒、渲染、编码与内存回归, `snap` 内置零网络、零 PII 的本地性能指标采集与查询模块 (`src/perf.rs` + `src/telemetry.rs`):

- **覆盖指标**: 热/冷唤醒全链路耗时与热唤醒完整分阶段拆分 (`ipc` / `capture` / `freeze` / `prep` / `queue_wait` / `surface` / `redraw`, 消除未计量盲区)、每会话 `FramePerfAccumulator` 512 槽定容水塘采样 (零堆分配统计总耗时与 `cpu`/`present` 拆分、`upload_avg_kb`、`>8.3ms`/`>16.7ms`/增量占比)、`AxPerfAccumulator` (`Tab` 元素吸附查询耗时与命中率)、`marker_ocr`、`isolated_window`、`history_io`、零 PII `external_plugin`、无头捕获与交互导出/快传的 `compose`/`encode` 拆分、异步导出队列 (`queue_wait_ms` / `threads` / 压缩率)、本地 OCR 与长图 (`frames_captured` / `frames_stitched` / `capture_avg_ms`)、以及 macOS `proc_pid_rusage(RUSAGE_INFO_V2)` `phys_footprint` 物理内存足迹;
- **自动诊断闭环 (`insights`)**: `snap perf` (人类输出与 `--json`) 自动对标预算阈值 (`<= 36ms` 热唤醒、`<= 8.3ms/16.7ms` 帧预算、`< 20%` 未计量空洞、`>= 70%` 增量占比、`<= 220 MB` 活跃峰值、`ax_snap` `>= 50ms`、`marker_ocr` `>= 400ms`), 标出主导阶段占比与 `cpu-bound`/`present-bound` 归因;
- **热路径零抖动**: 唤醒与 120Hz 渲染期间仅在内存队列缓冲 (`MAX_PENDING_RECORDS = 256`), 在会话卸载/退出、`export_queue` 任务完成或进程收尾时一次原子追加;
- **有界存储与隔离**: 落盘于 `<config_dir>/perf/events.jsonl` (`0o700` 目录 / `0o600` 文件 / `O_NOFOLLOW` / 属主 UID 校验), 单文件 `1 MiB` + 单份 `events.prev.jsonl` 轮转 (磁盘硬顶 `<= 2 MiB`, 聚合窗口上限 `2000` 条), 损坏行自动跳过; 只读查询 (`snap perf` / `doctor` / `lang` / `--help` / `--version`) 零写入;
- **一键查询与开关**: `snap perf [show] [--limit <n>] [--since <dur>] [--event <filter>] [--json]` 汇总 `p50`/`p95`/`max`/`avg`、诊断建议与按格式分布; `snap perf clear` 安全清理日志; `snap perf enable|disable` 持久化切换 `config.json::recordPerfMetrics` (且始终服从 `SNAP_NO_TELEMETRY=1`)。

**首轮数据驱动优化闭环记录 (2026-12-23, macOS 27.2.1 `arm64`, `4128x2694` @ 120Hz)**:

- 经 `snap perf` 真实采样定位并落地四项改造: (1) 热待机后台预热 `ScreenCaptureKit` (`snap_sck_warmup`) 与缓存 `SCShareableContent`/`SCContentFilter(excludingApplications:)`; (2) 主线程单例缓存 `MTLDevice` (`render/metal.rs::cached_metal_device`); (3) 毛玻璃缓存扩容至 `524_288 px` 并全部迁至匿名 `MmapU32Buffer`/`MmapU8Buffer` (`compositor/buffer.rs`、`pal/macos/imaging.rs::clear_blur_scratch`, 根除 `xzone` `Malloc Large` `70 MB` 滞留); (4) `render/parallel.rs::dim_slice` 特化 50% 暗幕位移快路径;
- 实测收益: 热唤醒 `p50` `163 ms -> 81 ms` (`-50%`, `capture` `91 ms -> 42 ms`, `surface` `0 ms`, `redraw` `30 ms -> 14 ms`, 未计量空洞 `34 ms -> 0 ms`); 多帧悬停 `p50` `16.47 ms -> 4.85 ms` (`-70.6%`, `3.4×` 加速); 闲置 `_warm` 内存稳定回落至 **`60 MB`** (`0` `Malloc Large` 区域)。

- **第二轮数据驱动优化闭环 (2026-12-23, 同机 6 轮多帧悬停隔离基准)**: (1) 将 `collect_window_rects_only` 移出抓屏关键路径至 `snap-warm-prep` 后台线程; (2) 消除 `warm_macos.rs` 中提前 `NSApp.activate()` 触发的 `winit` 事件队列往返, 改为抓屏后立即并行起 `snap-warm-prep` + 无激活 `attach_fast_freeze_layer` 并通过 `Mutex`+`Condvar` 80ms 直收结果 (超时自动回退异步 `WarmEvent::PrepReady`), 首帧 `redraw_all()` 完毕后仅激活一次; (3) 将 `MetalSurface` 单包围盒脏上传升级为最多 24 槽的 `DirtyRectBatch` 多矩形批次上传 (`render/mod.rs`、`render/metal.rs`、`compositor/frame.rs`), 保留十字准星横竖条分离而不合并为全屏 4K 上传;
- 实测收益: `queue wait` **`20 ms (p95 48 ms) -> 0 ms (p95 0 ms)`**, `freeze` **`2 ms -> 0 ms`**, 热唤醒 `p95` **`254 ms -> 125 ms`** (6 轮 `p50` `87 ms`, 最佳 `63 ms`); 悬停 `incrementalPct` **`0% -> 82%`** (5/6 会话 `84%`, 稳态 11/11 帧全增量), 平均 GPU `replaceRegion` 上传量 **`~43.4 MB -> 9.3 MB/frame`** (含首两帧全量初始化; 稳态悬停约 `~3.0 MB/frame`), `present/upload` 均值 **`9,156 us -> 1,430 us` (`-84.4%`)**, `>16.7ms` 掉帧率 **`29% -> 2.6%` (`2/78`)**; 闲置 `_warm` 内存维持 **`60.4 MB`** (`0` `Malloc Large` 区域)。

- **第三轮根因修复 (macOS 27 `replayd` 同 inode 冲突, 2026-12-24)**: 经 15 行 Swift 独立复现证实, 只要同可执行 inode 上存在任一曾调用 `SCShareableContent` 或 `SCScreenshotManager` 的存活进程 (如 `snap _warm`), 其他进程 (含硬链接/软链接/`argv[0]` 改写、`captureImage`/`captureSampleBuffer`/`captureImage(in:)`) 调用 `SCScreenshotManager` 均在 `replayd` 内 100% 超时 (`SCShareableContent` 仍 `15-18ms` 返回); 通过将 `snap capture` 全显示器抓屏与 `snap _scroll` 9Hz 矩形抓屏统一经 `warm.sock` 代理给唯一 `ScreenCaptureKit` 宿主 `snap _warm` (`src/warm.rs`、`src/pal/mod.rs`、`src/pal/macos/capture.rs`, 零落盘直传 `UnixStream`, `STALE` 自动等 `warm.lock` 释放后本地回退), 消除 3s 超时并让无头抓屏复用预热过滤缓存.
- **滚动截长图像素保真与四向拼接修复 (2026-12-24)**: 实机像素对撞证实 macOS 27 `ScreenCaptureKit` 会对非整数逻辑点 `cfg.sourceRect` 取整并触发双线性重采样拉伸 (`2x` 屏 `MAD=2.19..3.34`, `1x` 副屏 `MAD=8.71..11.42, max=236`), 导致滚动文字逐字变形; 在 `macos/SnapMacosBridge.swift::snapSckCaptureRect` 将 `sourceRect` 向外对齐整数逻辑点并经 out 指针回传精确物理像素裁剪矩形, 在 `src/pal/macos/capture.rs::capture_macos_rect_rgba_local_into` 单遍直拷裁剪子区, 实测双屏全部分数坐标回归至 **`MAD=0.0000, max=0`**; 同期修复 `src/scroll_macos.rs::FinishAction::Pin` 非等比宽高钳制 (`1065×2247 @ 2x` 曾被压扁为 `532.5×760.0`) 并在 `src/pin_macos.rs` 强制 `fit_rect_preserving_aspect` + `kCAGravityResizeAspect` + `kCAFilterTrilinear`, 同步将 `src/scroll.rs::ScrollStitcher` 与 `src/scroll_macos.rs` 扩展为四向 (`↓`/`↑`/`→`/`←`) 双向拼接 (支持固定顶/底/左右边栏剔除、有符号回滚去重、按 `(mad, ov_mad)` 择优防周期纹理反方向抢占、`Manual` 无偏全向自动识别、`MAX_SCROLL_WIDTH_PX` 字节预算与 HUD 四枚方向胶囊按钮).

---

## 5. 修订记录

| 日期       | 变更摘要                                                                                                                                                                                                                                                                                                                                                                                                                                                                                | 关联决策                                                                                                                                                             |
| ---------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 2026-12-18 | 首版建立: 完整沉淀 `snap` macOS `xzone`/`mmap` 内存稳态 (`766 MB -> 73-74 MB`)、120Hz 增量合成与毛玻璃缓存、硬件加速零拷贝管线、五维纵深安全防御矩阵及 5 道交付验证门禁                                                                                                                                                                                                                                                                                                                 | [ADR 0053](../adrs/0053-snap-mmap-pixel-buffers-and-incremental-120hz-pipeline.md) / [ADR 0054](../adrs/0054-snap-defense-in-depth-ipc-ffi-and-process-lifecycle.md) |
| 2026-12-23 | 新增 §4.1 本地性能观测与 `snap perf` 自动诊断闭环 (`src/perf.rs`), 落地首轮 (SCK/MTLDevice/`mmap` 毛玻璃/暗幕特化) 与二轮 (`queue wait -> 0ms` 并行唤醒、窗口枚举离主路、`DirtyRectBatch` 多矩形悬停上传) 优化并扩展 6 类性能事件, 同步 `snap` 单测计数至 `196/196`                                                                                                                                                                                                                     | [snap-architecture.md](snap-architecture.md)                                                                                                                         |
| 2026-12-24 | 修复 macOS 27 `replayd` 同 inode 多进程 `SCScreenshotManager` 超时 (`snap capture` 与 `snap _scroll` 经 `warm.sock` 代理给唯一 `ScreenCaptureKit` 宿主 `snap _warm`, 零落盘直传字节流, `STALE` 安全等待释放后回退), 修复 `snapSckCaptureRect` 分数逻辑点 `sourceRect` 重采样变形 (`MAD=0.0000`) 与 `Pin` 非等比拉伸 (`fit_scroll_pin_size` + `kCAGravityResizeAspect` + `kCAFilterTrilinear`), 并落地四向 (`↓`/`↑`/`→`/`←`) 双向 `ScrollStitcher` 与 HUD 方向选择, 单测计数至 `201/201` | [snap-architecture.md](snap-architecture.md)                                                                                                                         |
