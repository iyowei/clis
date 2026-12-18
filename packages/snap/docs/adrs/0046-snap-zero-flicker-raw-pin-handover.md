# ADR 0046: `snap` 置顶贴图采用 `SNAPRGBA` 零压缩直传、延迟编码与两阶段 `CATransaction` 无闪移交

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-18
> **决策者**: 沈委
> **标签**: [产品, 架构, 性能, 图形渲染, macOS]
> **影响范围**: packages/snap

---

## 上下文与问题 (Context & Problem)

`builtin.pin` 将截图选区从全屏冻结遮罩移交到一个独立、零常驻的置顶浮动窗口 (`snap _pin`). 初代实现采用「主进程将选区无损编码为完整 PNG 文件落盘 -> 拉起子进程读取并解码 PNG -> 主进程立刻退出 -> 子进程创建 `winit` 窗口并显示」的串联流程, 在实际 macOS 使用中暴露出两类显著缺陷:

1. **首次 Pin 启动明显卡顿**: 主进程同步执行 `oxipng` 无损压缩再由子进程解压, 消耗几十至数百毫秒 CPU; 同时子进程启动首帧阶段如果同步探测并加载系统字体库, 进一步拉长用户按键到见图之间的体感延迟.
2. **屏幕明显闪一下 (黑帧/白屏真空期)**: 叠加层父进程在子进程窗口尚未完成首帧像素 `present()` 前先行退出, 或窗口显示过程中触发 AppKit 隐式过渡动画与窗口级别切换竞态, 肉眼可感知一次剧烈闪烁.

## 放弃掉的替代方案 (Options Considered & Rejected)

**[方案 A: 仅靠主进程延时 `sleep` 数百毫秒再退出, 内部仍传 PNG]**

放弃理由: 固定延时在高负载机器上依然可能失手导致闪屏, 而在高性能机器上又白白浪费等待时间; 且并未解决「写盘 PNG 再读盘解码 PNG」的无效双端压缩计算瓶颈.

**[方案 B: 使用平台专有共享内存 / Mach Port 直接传递堆指针]**

放弃理由: 实现复杂度高、需要跨平台维护 Windows Section Object 与 POSIX `shm_open` 清理逻辑, 对本地短生命的一次性贴图进程而言收益远不及紧凑二进制原始像素文件高且稳妥.

## 决策与理由 (Decision & Why)

1. **`SNAPRGBA` 零压缩原始像素直传格式 (`src/pin.rs`)**:
   - 父进程不再在移交路径中预先压缩 PNG, 而是通过 `write_pin_raw_rgba` 写入紧凑的零压缩直传文件: `b"SNAPRGBA"` (8 字节魔数) + `u32 width` + `u32 height` (小端) + `u8 lossless_level_tag` + 原始 RGBA 像素字节;
   - `PinApp` 经 `read_pin_input` (自动同时兼容 `SNAPRGBA` 与外部直接传入的标准 PNG) 毫秒级读入像素并立即删除临时文件, 彻底跳过首次 Pin 阶段的编解码损耗.
2. **延迟按需 PNG 编码与首帧后文本引擎懒加载**:
   - 仅当用户在 Pin 浮窗实际触发复制 (`Cmd+C` / 双击) 或落盘 (`Cmd+S`) 时, 才由 `PinApp::ensure_png_bytes` 按用户配置的 `lossless_png` 档位 (`Balanced` / `Max` / `Off`) 现场无损编码并缓存结果;
   - 首次绘制纯粹复制或 `rayon` 并行双线性缩放像素, 跳过字体探测 (状态提示文字直到需要闪烁提示时才触发加载), 消除多余像素框线计算, 把首帧上屏时间压至最低;
   - macOS 经 `setOpaque(false)` + `NSColor::clearColor()` 与 `contentView.layer()` 开启硬件级连续圆角 (`kCACornerCurveContinuous`、`masksToBounds = true`、`0.75pt` 细腻半透白边) 与 `invalidateShadow()`, 彻底根除直角像素漏角问题并在窗口缩放时同步刷新圆角与投影.
3. **两阶段 `CATransaction` 窗口准备/显露 + `SNAP_PIN_READY` 同步握手 (`src/pal/macos.rs`, `src/pin.rs`, `src/overlay.rs`)**:
   - **隐藏态预对齐 (`prepare_macos_pin_window`)**: 以 `with_visible(false)` 创建浮窗, 并在 `CATransaction::setDisableActions(true)` + `NSWindowAnimationBehavior::None` 下精确校准逻辑坐标与尺寸, 同时将窗口层级设为高电平 (`1001`) 以稳定压在冻结遮罩之上;
   - **零动画显露 (`reveal_macos_pin_window`)**: 在 `PinApp::redraw()` 把完整首帧提交至 `softbuffer` 表面之后, 关闭动画并执行 `makeKeyAndOrderFront` 与 `CATransaction::flush()` 立即上屏;
   - **父子握手退场**: 确认首帧已完整可见后, 子进程向标准输出写入一行 `PIN_READY_TOKEN` (`SNAP_PIN_READY`); 父进程遮罩读取到该信号 (或极短超时兜底) 后再销毁全屏冻结遮罩窗口并退出, 彻底消除视觉空窗期;
   - **平滑落位**: 叠加层撤离 `120ms` 后, 子进程通过 `set_macos_pin_window_level(..., 3)` 将 Pin 浮窗平稳落回标准浮动层 (`NSFloatingWindowLevel = 3`).

## 后果与权衡取舍 (Consequences & Trade-offs)

**正面收益**

- **首帧零等待**: 彻底规避无谓的「PNG 无损压缩 -> PNG 解码 -> 字体初始化」开销;
- **零闪屏交替**: 冻结遮罩下方的选区与 Pin 浮窗在完全相同的逻辑坐标、尺寸与首帧像素下无缝接管, 视觉无任何跳动或闪黑/闪白;
- **向后兼容**: `read_pin_input` 同时识别 `SNAPRGBA` 与标准 PNG, 不影响调试或命令行直接传入 PNG 文件测试 `snap _pin`.

**代价与风险**

- **短时磁盘临时文件体积略增**: 4K 区域原始 RGBA 约十余至三十 MB, 但在本地 SSD 上瞬时顺序读写与即读即删 (`fs::remove_file`) 几乎无感知, 显著快于多线程 `zlib`/`oxipng` 计算.

## 验证方式与关联引用 (Validation & References)

- `raw_rgba_handover_round_trips_losslessly_and_quickly` 单元测试验证 `SNAPRGBA` 头校验、`LosslessLevel` 标签与 RGBA 像素 1:1 往返无损性;
- 关联实现: `write_pin_raw_rgba` / `read_pin_input` / `PIN_READY_TOKEN` (`packages/snap/src/pin.rs`)、`prepare_macos_pin_window` / `reveal_macos_pin_window` (`packages/snap/src/pal/macos.rs`)、`overlay.rs` Pin 派生与 stdout 握手逻辑.
