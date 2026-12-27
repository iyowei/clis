# ADR 0043: `snap` 采用冻结全屏画布、CPU 2D 矢量软渲染与 CLI 优先双运行模式

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-18
> **决策者**: 沈委
> **标签**: [产品, 架构, 跨平台, 图形渲染]
> **影响范围**: [packages/snap]
> **修订关系**: 「默认启动即冻结全屏」条款已由 [ADR 0058](0058-snap-live-transparent-overlay-and-freeze-on-lock.md) 部分替代 (冻结编辑画布与 `--freeze` 模式仍保留)

---

## 上下文与问题 (Context & Problem)

`snap` 的核心定位是一款面向 macOS、Windows 与 Linux 三端用户的轻量开源截图与标注工具, 需要支撑用户在日常使用中最刚需的一组能力: 全局快捷键唤起、全屏暗色遮罩、像素级十字准星、Z-order 窗口自动吸附高亮、框选以及可插拔标注 Toolbar (画箭头、打马赛克与后处理导出)。

在工程起步阶段, 三端桌面生态在窗口透明度、事件穿透、显卡驱动与运行模型上存在显著分歧, 若早期技术路线选偏, 后续将在三端叠加层错位、右键菜单丢失或常驻内存膨胀上付出高昂返工成本。

## 放弃掉的替代方案 (Options Considered & Rejected)

**[方案 A: 使用 Electron / Tauri WebView 承载选区遮罩与标注画布]**

放弃理由: WebView 冷启动通常在数百毫秒甚至秒级, 单进程常驻或瞬时拉起占用数十至上百 MB 内存, 与「快捷键 + CLI 极致轻快、零常驻」的核心价值相悖; 同时把全屏幕多显示器高分辨率像素帧跨进程传给 JS DOM/Canvas 会引入不必要的内存拷贝延迟与高 DPI 对齐复杂度。

**[方案 B: 在三端构建「真实透明穿透窗口 + 实时底层图像读取」的动态遮罩]**

放弃理由: 实时透明叠加窗口有三大硬伤: ① 用户打开浏览器右键菜单或 Tooltip 悬停状态准备截图时, 鼠标一移动拉起选区就会导致原窗失焦、菜单瞬间消失; ② 画实时马赛克时必须每帧向系统重新抓取底层像素, 帧率与显卡负担高且部分系统 API 会把遮罩自身抓进去造成死循环; ③ Wayland 下客户端不能随意控制透明跨屏绝对坐标, 真透明路线跨三端成本极高。

**[方案 C: 首版直接绑定重型 GPU 框架 (`wgpu` / 复杂 UI 引擎) 作为唯一渲染路径]**

放弃理由: 强依赖 GPU 驱动会在老旧 Linux 虚拟机、无独立加速容器或 Windows 远程桌面环境下暴露设备初始化失败与启动白屏抖动, 且显著拉大静态二进制体积; 对于暗色蒙版、十字准星、马赛克块与几枚矢量标注图元而言, GPU 管线编译与 Surface 预热反而拖慢「100ms 内亮出冻结遮罩」的冷启动体验。

**[方案 D: 仅做常驻后台托盘应用 (`daemon-only`), 不支持单次 CLI]**

放弃理由: 违背本仓「快捷键 + CLI 零常驻、用完即焚」的初衷, 也会丧失与 `skhd`、Raycast、Shortcuts、AutoHotkey 或终端流水线直连组合的极客优势。

## 决策与理由 (Decision & Why)

1. **采用「冻结全屏画布法」统一交互体验**:
   - 按快捷键拉起瞬间, 由平台抽象层原子抓取全部显示器的原始 RGBA 位图与按 Z-order 排序的可见窗口矩形表 `Vec<WindowRect>`;
   - 随即将原图平铺进每台显示器的最高层级无边框全屏窗口, 后续遮罩压暗、窗口高亮吸附、十字准星、放大镜与马赛克局部块采样全部基于这份内存只读冻结帧计算;
   - 顺带彻底解决悬停气泡/右键菜单失焦消失问题, 且屏蔽了系统窗口穿透合成的跨端差异。
2. **渲染与采集栈藏于 Trait 之后, MVP 采用 CPU 2D 矢量软渲染**:
   - 核心引擎通过 `CaptureBackend`、`WindowEnumerator`、`OverlayHost`、`ClipboardBackend` 与 `Renderer` 五组内部 Trait 隔离三端细节;
   - MVP 起步组合锁定为 `xcap` + `arboard` + `winit` + `softbuffer` + `tiny-skia`, 配合底层背景缓存与**局部脏矩形**重绘实现无驱动依赖、极低二进制体积与快速冷启动; 后续可按平台演进在 macOS (`objc2` + `ScreenCaptureKit`)、Windows (`DWMWA_EXTENDED_FRAME_BOUNDS`) 与 Linux (`wlr-screencopy` / `wlr-layer-shell`) 定点替换局部后端而不改上层状态机。
   - 多屏异构 DPI 在类型层面强制区分 `LogicalPt`、`PhysicalPx` 与 `CanvasLocalPt`, 禁止裸数值隐式混算。
3. **确立「默认单次 CLI + 可选轻守护 (`snap daemon`)」双运行模式**:
   - 默认模式 (`snap`) 全程零常驻, 截图完成写入剪贴板/文件后进程立刻销毁;
   - 在 Phase 4 补充可选 `snap daemon`, 为不愿折腾系统全局热键配置的用户提供开箱即用的单一守护选项, 内核完全共享同一套采集与画布引擎。

## 后果与权衡取舍 (Consequences & Trade-offs)

**正面收益**

- **极致冷启动与零后台负担**: 单次模式平时 0 MB 内存、0% CPU, 按下热键毫秒级拉起并稳定冻结当前屏幕现场 (含弹窗与右键菜单);
- **三端手感一致且可逐步精化**: 先靠跨端抽象快速闭环 MVP, 后续每端只针对各自 OS 细节做局部后端强化;
- **兼顾自动化与人工交互**: 同一二进制既能弹全屏画布给人标注, 也能走 `--fullscreen`/`--region`/`--json` 给脚本与 AI Agent 静默抓图。

**代价与风险**

- **不支持动态视频级实时背景透视**: 冻结画布期间屏幕底层正在播放的视频画面处于静止态 (符合绝大多数静态截图与精确标注场景);
- **Linux Wayland 非 wlroots 桌面 (如默认 GNOME) 受安全模型限制**: XDG Desktop Portal 无法提供完整外部窗口 Z-order 栈且可能弹出系统确认窗, 需在 `snap doctor` 中诚实暴露能力集并自动降级为自由框选模式。

## 验证方式与关联引用 (Validation & References)

**后续阶段核验口径**

1. Phase 2 macOS 实机验证: `snap` 从冷启动到铺开冻结遮罩耗时、多屏不同缩放下窗口自动吸附精确度、框选与箭头/马赛克导出进剪贴板与 `Esc` 退 `130` 全链路跑通;
2. Phase 3 跨端验证: Windows 与 Linux (X11 / Wayland) 平台适配器通过单元与集成验证。

**关联引用**

- 产品架构总设计: [系统架构与跨平台后端设计](../designs/snap-architecture.md)
- 同产品配套 ADR: [ADR 0044: 双层 Toolbar 插件架构](0044-snap-two-tier-plugin-architecture.md)
- 仓库级 Rust 生态决策: [ADR 0042](../../../../docs/adrs/0042-rust-workspace-and-native-cli-ecosystem.md)
