# ADR 0058: `snap` 默认切换为实时透视叠加层并按需锁帧冻结

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-27
> **决策者**: 沈委
> **标签**: [产品, 架构, macOS, 图形渲染]
> **影响范围**: [packages/snap]
> **修订关系**: 部分替代 [ADR 0043](0043-snap-frozen-overlay-and-dual-mode.md) 中「默认启动即冻结全屏」条款 (冻结编辑与 `--freeze` 能力保留)

---

## 上下文与问题 (Context & Problem)

[ADR 0043](0043-snap-frozen-overlay-and-dual-mode.md) 早期将交互式截图设为「触发即抓取单帧全屏图像并铺满不透明叠加层」, 这在静态屏幕与保留右键菜单/Tooltip 场景表现稳定, 但在播放视频场景下存在明显违背直觉的问题:

1. 用户通过快捷键唤起 `snap` 准备吸附视频窗口并等待目标画面出现时, 触发瞬间整个屏幕即被静态帧覆盖, 视频画面肉眼完全静止, 无法卡点抓取目标帧;
2. 悬停吸附态 (`Hovering`) 下直接按 `Enter` 无响应, 必须先点击一次窗口才能导出;
3. 在默认 `WindowBackgroundMode::Transparent` 模式下, 锁帧标注完成后导出阶段若再次调用 `capture_isolated_window`, 会重新抓取此刻的新视频帧, 导致箭头/文字标注与画面错位。

## 决策与理由 (Decision & Why)

1. **默认采用实时透视模式 (`CaptureMode::Live`, `config.json` 字段 `captureMode`)**:
   - macOS 启动时跳过全屏抓屏与 `SnapFastFreezeLayer`, 直接使用透明 `CAMetalLayer` (`setOpaque(false)`) 与透明 `NSWindow` 渲染外部 45% 暗幕 (`0x7300_0000`) 与内部镂空透传像素 (`0x0100_0000`, `alpha = 1/255` 肉眼不可见但保证 WindowServer 拦截点击而不穿透暂停底层视频);
   - 悬停期间不分配 4K 像素缓存、不显示放大镜 (保持 120Hz 原生流畅度与零额外抓帧开销), 并每 350ms 轻量刷新 `CGWindowListCopyWindowInfo` 窗口 Z-order 栈;
   - 悬停实时态仍保持正常激活叠加层, 确保无需辅助功能权限即可 100% 吞掉 `Enter` / `Esc` 不透传给底层应用。
2. **点击/框选/悬停 `Enter` 即锁帧冻结进编辑, 二次 `Enter` 导出**:
   - 悬停态按 `Enter` 与左键单击吸附窗口行为一致: 默认 (`open_editor = true`) 并行抓取当前显示器干净帧 (排除自身进程) 与可选的独立透明窗口像素 `locked_isolated_window`, 原子切换为不透明冻结画布停留在选中编辑态, 再按一次 `Enter` 复制退出;
   - 仅当开启 `--quick` 或关闭 `open_editor` 时, 悬停态按 `Enter`/点击直接隐藏叠加层并抓取实时帧导出 (含 `pin` 时先锁帧复用同一流水线);
   - `compose_final_export_rgba` 优先复用锁帧时刻同步捕获的 `locked_isolated_window`, 避免编辑标注后导出重抓导致视频帧漂移。
3. **保留冻结模式作为一等备选**:
   - 提供 `--live` / `--freeze` CLI 覆盖旗标 (同步透传 `WarmTriggerRequest.captureMode`)、偏好设置页 `默认捕获模式` 开关以及悬停态 `F` 键即时冻帧, 满足截取右键菜单/Tooltip 等 `hidesOnDeactivate` 场景。
   - 非 macOS 平台暂未实现透明叠加层合成, 运行时自动保持冻结模式 (`effective_live_preview` 返回 `false`)。

## 后果与权衡取舍 (Consequences & Trade-offs)

**正面收益**

- 播放视频时唤起 `snap` 即可实时观看动态画面并在目标帧出现的瞬间点击或按 `Enter` 抓帧;
- 实时等待期跳过 `replayd` / `ScreenCaptureKit` 抓屏与 4K 缓冲分配, 唤起更快、空闲功耗更低;
- 修复了视频窗口锁帧标注后导出重抓导致标注错位的隐患, 同时完整保留冻结模式与标注/马赛克/OCR 能力。

**代价与风险**

- 默认实时模式下激活覆盖层会令失焦自动隐藏的系统右键菜单/Tooltip 收起, 此时需改用设置页切换或 `--freeze`;
- 实时悬停期不显示放大镜 (按下 `F` 冻帧或点击锁帧后恢复);
- 受 macOS 系统 DRM 保护的视频内容仍受 `ScreenCaptureKit` 限制而呈黑屏。

## 关联引用

- 前置决策: [ADR 0043: 冻结全屏画布与双运行模式](0043-snap-frozen-overlay-and-dual-mode.md)
- 产品设计: [系统架构与跨平台后端设计](../designs/snap-architecture.md)
