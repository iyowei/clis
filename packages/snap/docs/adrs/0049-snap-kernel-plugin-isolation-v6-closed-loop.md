# ADR 0049: `snap` 内核/插件严格隔离、V6 闭环流转、独立历史坞与毛玻璃系统设置

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-18
> **决策者**: 沈委
> **标签**: [产品, 架构, 插件协议, UI/UX, 隐私]
> **影响范围**: packages/snap

---

## 上下文与问题 (Context & Problem)

随着 `snap` 功能逐步丰富 (尺寸控制、贴边吸附、荧光马克笔、序号标注、背景美化、置顶控制、滚动引导与捕捉后流转), 若继续把新增交互塞入核心状态机或让未启用功能隐式占位, 会直接违背极客用户「核心与插件严格边界、未激活插件运行时零加载、零后台常驻」的设计初心。V6 需要统一解决六大闭环问题:

1. **选区操控精度与辅助边界不清**: 缺少现代截图器标志性的圆角 L 形拐角与边中点药丸拖柄, 以及浮动 `W x H` 宽高编辑器、宽高互换、固定比例下拉预设与「贴边吸附至主体/图标最外缘像素」辅助工具;
2. **标注闭环缺口与核心隔离要求**: 形状标注仅支持空心线框而缺少实心填色模式; 缺少半透明荧光马克笔 (`D`)、自动递增序号贴纸 (`N`) 与背景虚化/渐变美化 (`W`), 同时这些能力全部必须严格属于插件域, 未激活时对极简模式零污染;
3. **滚动截屏权限摩擦**: 首次触发滚动长截屏若尚未开启「屏幕录制」或「辅助功能」权限, 缺少主动式状态检测与非阻塞浮动引导, 新手认知门槛较高;
4. **多 Pin 浮窗精细流转**: 缺少悬停 `复制 (不关闭 Pin)`、`单张关闭 ×` 与 `Esc 键关闭全部在屏 Pin 贴图` 的清晰双层语义;
5. **窗口背景剔除、1px 边框与快速批量模式**: 吸附抓取窗口应默认剔除桌面壁纸露出纯净透明背景 (`WindowBackgroundMode::Transparent`), 并支持 1px 自适应对比边框、捕捉后自定义动作流 (`AfterCaptureConfig`) 以及跳过编辑直接流转的 `--quick` 批量快速截图模式;
6. **可选历史回溯与原生毛玻璃设置闭环**: 已有第三方剪贴板历史工具的用户不应被强制落盘截图历史 (`save_capture_history` 默认 `false`, 开启后才写盘 30 条 FIFO 并支持 `snap history` / `⌘H` 独立查看); 偏好设置顶部需配备随滚动内容透出毛玻璃的半透明浮层、视觉化窗口背景预览卡片及 `About` 系统权限自检页。

## 放弃掉的替代方案 (Options Considered & Rejected)

**[方案 A: 将所有常用标注 (马克笔/序号/比例尺/贴边) 直接合入核心 `SelectionState`, 通过开关隐藏 UI]**

放弃理由: UI 隐藏不等于运行时隔离。若未激活功能仍实例化缓冲区、占驻键盘快捷键或分配历史状态, 违背「单快捷键拉起最小最高效截图器」原则; 因此所有非核心能力必须作为 `ALL_BUILTIN_PLUGINS` 独立插件挂载在 `LoadedPlugins` (`Option<Plugin>`) 下, 未激活时保证实例与事件路由均为 `None`。

**[方案 B: 默认开启全量截屏历史落盘, 让设置窗口常驻或内嵌历史列表]**

放弃理由: 许多桌面用户已长期使用 Raycast / Paste / Maccy 等剪贴板历史工具, 默认开启本地截图历史不仅造成磁盘冗余与隐私面扩大, 还加重设置窗口生命周期。采用默认 `false` + 零 I/O 守卫, 仅当用户主动开启后按 30 条 FIFO 落盘, 历史 UI 作为零常驻独立 `snap history` 子进程提供。

**[方案 C: 通过守护进程 IPC 广播关闭全部置顶 Pin 贴图]**

放弃理由: 引入守护进程会破坏 `snap` 无后台常驻架构。利用轻量 PID 注册目录 `$TMPDIR/snap-pins-<uid>/<pid>`, 每枚 `snap _pin` 退出前清理自身句柄, 按 `Esc` 时向同 UID 活跃兄弟 PID 发送受控信号即可在无守护进程的前提下实现毫秒级全清。

## 决策与理由 (Decision & Why)

1. **严格内核/插件隔离边界与 18 项内置插件 (`src/config.rs`, `src/export.rs`, `src/plugin/mod.rs`)**:
   - 核心 (`kernel`) 仅保留: 冻结全屏抓屏、Z-order 窗口吸附、选区框选与 8 向控制柄、快捷键流转、`AfterCaptureConfig` 快速模式、1px 对比边框、Retina 2x->1x 缩图与零压缩标准快速导出 (`src/export.rs::encode_standard_image`);
   - 全部 18 项内置能力均封装为可独立启用/禁用的插件 (`ALL_BUILTIN_PLUGINS`): 在已有 12 项基础上新增 `builtin.marker` (`D`)、`builtin.counter` (`N`)、`builtin.backdrop` (`W`)、`builtin.aspect`、`builtin.pixel_snap` (`F`) 与 `builtin.optimize` (`Shift+S`, 数学无损压缩导出插件, 100% 隔离 `oxipng` 与多策略压缩); `LoadedPlugins` 对未激活插件严格保持 `None`, 并通过 `legacy_full_preset_migrates_idempotently_to_include_v6_plugins` 保证仅迁移未自定义过的内置 `full` 预设。
2. **「截取 -> 标注 -> 流转」闭环工具链**:
   - **选区精密控制**: `compositor.rs` 采用圆角 L 形四隅锚框 + 边中点胶囊微调柄; `builtin.aspect` (工具栏独立浮动 HUD 控件, 热键标识为 `-`, 避免与 `R` 重选历史冲突) 在选区附近浮动呈现 `W x H | 互换 | 比例 ▾` 胶囊与 14 项常见纵横比预设; `builtin.pixel_snap` (`F`) 通过 `compute_tight_content_bounds` 自动识别图像主体/图标边缘 Alpha 与对比度边界并一键收紧选区矩形;
   - **标注扩展**: `ShapeAnnotate` 增加 `filled: bool` (`Outline | Filled` 纯图标切换); `MarkerStroke` (`builtin.marker`) 提供 Apple 风格等高高亮色带与可选自由荧光笔触 (默认开启 100% 本地离线 `VNRecognizeTextRequest` RGB 精准文字行识别: 仅当选中 `builtin.marker` 且开启 `MarkerTextSnap` 时通过 `Arc<Vec<u32>>` 零拷贝在后台线程运行 `detect_text_lines_from_argb_crop`, 经 RGB 预处理 + 16px 边缘补白 + 置信度过滤 + 宽加权 `merge_same_line_boxes` 与跨行同字号队列高度归一化 `normalize_line_heights` / `resolve_line_metrics` 保证同行高零重叠且不截断词组, 配 `CursorMoved` 视觉脏检与紧凑脏矩形 `compute_annotation_dirty_rect` 渲染消除移动卡顿; 智能吸附模式下无文字区点击或拖拽严格不触发任何预览、圆点或提交, 支持悬停 I-Beam 光标与 1:1 等高预览胶囊、单击整行、拖选词组、空白边距静默起笔滑入文字时中途补吸附 `try_acquire_line_at`、跨多行原子撤销提交; 按住 `Option` 或关闭 `[A]` 吸附开关可切换自由手绘并配合 `Shift` 拉直, 且自由模式拖拽不足 3px 同样丢弃); `StepCounter` (`builtin.counter`) 提供自动递增 `1..999` 序号气泡, 支持滚轮 / `+/-` / 数字键实时覆写当前序号; `BackdropConfig` (`builtin.backdrop`) 提供 `None`、3-pass 自身图像虚化 (`SelfBlur`)、6 组 Apple 质感渐变、3 组纯色背衬及圆角/边距调节;
   - **导出合成闭环 (`overlay.rs`, `export.rs`, `plugin/optimize.rs`, `pal/macos.rs`)**: 按「窗口独立透明背景抓取 -> 形状透明裁剪 -> 标注层合成 -> 1px 自适应对比边框 (`apply_1px_border_rgba`) -> 背景美化 (`apply_backdrop_rgba`) -> Retina 2x->1x 缩图 -> 编码输出」确定性顺序执行; 内核常规复制 (`Copy` / `Enter` / `Cmd+C` / Pin 复制 / 滚动长图复制) 与常规保存 (`Save` / `S` / `Shift+Enter`) 始终走零压缩标准编码 (`export::encode_standard_image`) 秒级直出; 无损压缩保存作为独立内置插件 `builtin.optimize` (`ExportOptimizePlugin`, `src/plugin/optimize.rs`) 按需挂载: 启用时工具栏显示 `SaveOptimized` (`Shift+S` 无损压缩保存 / `Option+点击` 或 `Option+Enter` 无损压缩并复制), 未启用时 (`minimal` / `--no-plugins` / 未加入当前预设) 零实例化、隐藏工具栏按钮并令无头/快速/Pin/Scroll 导出平滑回退至内核标准编码; 所有导出与快速模式在图像编码前即刻通过 `hide_macos_overlay_window` 无动画隐藏叠加遮罩, 避免编码期间桌面假死。
3. **窗口透明背景、Pin 闭环与滚动长截屏引导 (`src/pal/macos.rs`, `src/pin_macos.rs`, `src/scroll_macos.rs`)**:
   - `WindowBackgroundMode::Transparent` 为窗口吸附默认模式 (`capture_isolated_window`), 默认剔除桌面壁纸背景露出干净窗口轮廓与阴影;
   - `PinWindow` 在 `$TMPDIR/snap-pins-<uid>/<pid>` (严格 `0700` 目录 + `0600` 注册文件, 校验非软链与当前 `geteuid()`) 登记自身 PID: 悬停顶部呈现 `×` 单窗关闭、居中缩放胶囊与右上角透明度切换, 底部呈现 `Copy` 按钮 (复制后显示反馈徽章但**保留 Pin 浮窗不消失**); 按 `Esc` 前通过 `proc_pidpath` 校验目标 `PID > 1` 的可执行路径与当前 `snap` 一致后再清理全部兄弟 Pin 浮窗, 防止误杀其它进程; `SNAPRGB2` 解析前置限制尺寸 `<= 32_768` 且负载 `<= 256 MiB`, 点击独立 `×` 仅关闭当前窗;
   - `scroll_macos.rs` 启动主动调用 `has_screen_recording_permission()` 与 `has_accessibility_permission()`, 缺权时自动弹出浮动毛玻璃引导横幅 (`guide_banner_win`) 与一键「前往系统设置授权」直达按钮, 支持持久化「不再提示」(`scroll_onboarding_dismissed`) 与 HUD `?` 随时呼出。
4. **零磁盘零常驻历史坞与毛玻璃 6 栏 macOS 设置 (`src/history.rs`, `src/history_macos.rs`, `src/settings_macos.rs`)**:
   - `SnapConfig::save_capture_history` 默认为 `false` (`record_capture` 检测到未启用立即零 I/O 返回); 启用后按 30 条 FIFO 队列落盘至 `~/.config/snap/history/` 并生成 280px 缩略图, `snap history` (交互窗内 `⌘H`) 拉起独立零常驻毛玻璃横向历史坞支持 Copy / Pin / 在访达中显示 / Delete / 清空;
   - `settings_macos.rs` 顶部采用浮动半透明 `NSVisualEffectMaterial::HeaderView` (`WithinWindow`) 覆于全高 `NSScrollView` 之上, 侧栏扩充至 6 栏 (`General` / `AfterCapture` / `Plugins (17)` / `Presets` / `Language` / `About`), 新增可视化的透明棋盘格 vs 壁纸背景预览卡片、1px 边框与历史记录开关, 并在 `About` 栏实时核验屏幕录制与辅助功能授权状态。
5. **安全信任边界加固与回归守卫 (`src/config.rs`, `src/history.rs`, `src/pal/macos.rs`, `src/lock.rs`)**:
   - 外部 B 层插件在扫描与执行双重阶段均通过 `validate_external_plugin_entrypoint` 将入口约束在规范化插件目录之内 (拦截路径穿越、软链逃逸与裸 PATH 查找), `stdout`/`stderr` 在独立工作线程按 `1 MiB` / `64 KiB` 上限并发排空以根除 64KB 管道死锁与 OOM;
   - 历史存储目录强制 `0700`/`0600` 权限并通过 `safe_history_item_path` 将读删与访达定位严格限缩于 `<history_root>/items/` 非软链普通文件; `open_macos_privacy_settings` 仅放行固定面板白名单, 剪贴板临时目录与单实例锁文件按 `geteuid()` 隔离并启用 `O_NOFOLLOW` / `0600` 创建。

## 后果与权衡取舍 (Consequences & Trade-offs)

**正面收益**

- **内核纯粹与插件按需**: 未激活插件不实例化、历史功能默认零磁盘写入, 极简快捷键仍保持零负载启动;
- **端到端工作流自洽**: 从 `F` 图标贴边、比例尺、`D/N/W/B` 贴纸与虚化背衬, 到 `--quick` 批量流转、透明独立窗口、复制不关闭多 Pin 管理与可选历史坞完整闭环;
- **Apple 系统级视觉对齐**: 滚动透出毛玻璃标题栏、透明/壁纸对比预览卡与无死角权限自检使配置界面与 macOS System Settings 保持高度一致。

**代价与风险**

- **18 项内置插件清单扩大**: 预设编辑器条目增多, 在极小分辨率下依赖滚动浏览并配合分类色系徽章保持扫描效率;
- **非 macOS 历史坞占位**: Linux/Windows 复用相同 `history.rs` FIFO 磁盘存储层, 交互式 Dock 窗口暂先于 macOS 落地。

## 验证方式与关联引用 (Validation & References)

- `plugin::tests::unactivated_plugins_are_not_loaded_at_runtime` 验证 18 项内置插件在未激活时严格不加载运行态;
- `history::tests::disabled_history_performs_zero_io` 与 `fifo_caps_at_thirty_and_delete_works` 验证关闭态零写盘与 30 条 FIFO 淘汰;
- `pixel_snap_tightens_selection_around_icon_and_skips_uniform_empty`、`aspect_preset_applies_ratio_and_swaps_cleanly`、`marker_has_no_effect_on_blank_area_in_default_text_snap_mode`、`marker_explicit_freehand_requires_drag_and_supports_shift_lock`、`marker_snaps_to_text_line_for_phrase_drag_and_single_click`、`marker_normalizes_uniform_height_for_same_font_and_keeps_headings_distinct`、`marker_preserves_compact_subtitle_below_large_heading`、`marker_snaps_multi_line_drag_into_atomic_commit_and_respects_alt_bypass`、`marker_late_acquires_text_snap_silently_when_drag_starts_in_margin`、`snapped_marker_bars_render_consistent_vertical_band_height_including_retina_headings`、`detect_text_lines_finds_rendered_text_boxes`、`detect_text_lines_finds_dark_mode_cjk_and_english_lines`、`detect_text_lines_normalizes_height_across_mixed_same_size_terminal_lines`、`detect_text_lines_returns_empty_on_blank_and_ui_divider_canvases`、`merge_same_line_boxes_fuses_fragments_and_preserves_columns`、`normalize_line_heights_unifies_same_size_cohort_and_preserves_heading`、`counter_auto_increments_and_supports_manual_override` 与 `backdrop_pads_dimensions_and_leaves_none_unchanged` 验证 V6 新插件与本地离线等高文字吸附核心不变量;
- `one_px_border_draws_perimeter_without_altering_interior`、`encode_with_optional_plugin_falls_back_cleanly_when_disabled`、`export_plugin_gate_separates_fast_and_optimized_modes`、`headless_optimizer_respects_plugin_activation_and_no_plugins` 与 `legacy_full_preset_migrates_idempotently_to_include_v6_plugins` 验证 1px 边框、内核快传回退、`builtin.optimize` 插件隔离与幂等预设迁移;
- `external_plugin_blocks_bare_path_and_symlink_escape`、`rejects_history_paths_escaping_items_directory`、`proc_pidpath_allows_self_and_rejects_system_pid_one` 与 `raw_rgba_rejects_oversized_or_zero_dimensions_before_allocating` 验证安全信任边界。
