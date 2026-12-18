# ADR 0045: `snap` 预设驱动严格零加载、单实例原生偏好设置与精选 13 语种动态字体机制

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-18
> **决策者**: 沈委
> **标签**: [产品, 架构, 性能, 插件化, 国际化]
> **影响范围**: packages/snap

---

## 上下文与问题 (Context & Problem)

随着 `snap` 逐步补齐箭头、形状、文字、贴纸/Emoji、马赛克、高亮、放大镜、置顶贴图与十字准星等交互能力, 单纯的「隐藏 Toolbar 按钮」策略逐渐暴露出三类工程与体验问题:

1. **按需极简启动失效**: 用户期望通过不同系统快捷键分别拉起不同定位的预设 (如 `Cmd+Shift+6` 极简纯框选、`Cmd+Shift+7` 仅带马赛克), 并且**未激活的插件不应在运行时被实例化或消耗内存与帧时间** (包含默认不常驻触发的十字准星 `builtin.crosshair`).
2. **偏好设置交互体验与跨系统本地化割裂**: 旧版基于通用绘图库的设置弹窗存在按钮贴合度差、字体混排不自然、重复点击多开多个窗口、切换语言列表跳回顶部、使用模态弹窗新建预设以及不能自由调整窗口大小等问题; 早期覆盖 31 种宽泛语种的方案亦造成大量无人校验的机器翻译文本与体积膨胀.
3. **无环境变量热键启动场景下字体与语言探测不稳定**: 由 `skhd` / Shortcuts / Raycast 等拉起进程时常缺少完整 Shell `LANG` 变量; 同时 macOS 系统中文字体可能存放在版本化动态路径下的 `AssetData/PingFang.ttc`, 静态固定路径极易回退到缺字方块.

## 放弃掉的替代方案 (Options Considered & Rejected)

**[方案 A: 全量常驻加载内置工具实例, 仅通过布尔开关控制 UI 显示]**

放弃理由: 仍会初始化与维护未启用插件的状态对象, 并在多处事件分发分支引入无效判定, 违背「极客定制最低开销预设、未激活插件零加载」的设计契约, 也使 `minimal` 预设与完整预设缺少硬性内存与执行路径隔离.

**[方案 B: 在 macOS 继续沿用自绘 `winit + softbuffer + tiny-skia` 模拟系统设置界面]**

放弃理由: 即使精密模仿视觉参数, 自绘控件在文本选区、快捷键 (`Cmd+A/C/V/X`)、亚像素抗锯齿、`NSVisualEffectView` 材质融合、侧边栏高亮与系统无障碍语义上仍与原生 macOS 设置存在明显落差; 用户反复指出 UI 与字体观感「不如系统偏好设置精致」.

**[方案 C: 继续保留 31 种全语种翻译矩阵 + 固定路径加载系统字体]**

放弃理由: 长尾未校对语种显著增加维护负担, 且 `PingFang.ttc` 在不同 macOS 大版本中的动态子目录变更会导致 CJK 文本回退异常.

## 决策与理由 (Decision & Why)

1. **预设驱动的严格零加载运行时 (`LoadedPlugins` + `RuntimeSessionConfig`)**:
   - 定义 10 个内置工具标识 (`ALL_BUILTIN_PLUGINS`): `builtin.crosshair`、`builtin.arrow`、`builtin.shape`、`builtin.text`、`builtin.sticker`、`builtin.emoji`、`builtin.mosaic`、`builtin.highlight`、`builtin.loupe`、`builtin.pin`;
   - `builtin.crosshair` **默认处于关闭状态** (`FULL_PRESET_PLUGINS` 仅含其余 9 项), 仅当预设或 `--plugins` 显式激活时才启用;
   - `LoadedPlugins::load_for_session` 使用 `Option<T>` 对所有插件字段做懒条件实例化 (`session.<tool>.then(...)`), 未激活插件在运行时严格保持 `None` 且不挂载对应事件或渲染路径; 外部动作列表按当前预设过滤后再装载.
2. **原生 AppKit 偏好设置 (`settings_macos.rs`)、单实例锁与即时热生效**:
   - macOS 端改为纯原生 `objc2-app-kit` 窗体 (`run_native_settings`): 采用可拖拽缩放的 `NSWindow` (`NSWindowStyleMask::Resizable`、`MIN_WIN_W_PT = 660.0`、`MIN_WIN_H_PT = 440.0`)、216pt `NSVisualEffectMaterial::Sidebar` 侧边栏、自定义 `FlippedView` 修复 AppKit 默认左下原点导致的列表/文案内外倒置、`make_card` 分组卡片、对齐选中的系统强调色胶囊与 `chevron.right` 预设详情导航;
   - **完全禁用 `NSAlert` 模态弹窗**: 新建预设改为预设页内的 `PresetPage::CreateNew` 内联视图, 支持预设短名编辑、内联校验错误提示与插件多选开关;
   - **保留滚动条位置**: 任何开关切换、语言选中、窗口缩放 (`windowDidResize:`) 或重新聚焦 (`windowDidBecomeKey:`) 触发重排时, 捕获并在重建后恢复 `NSClipView` 的 `scrollToPoint` 与 `reflectScrolledClipView`;
   - **单实例复用与配置实时热生效**: 通过 `SettingsInstanceLock` (基于 `flock` 独占锁并在锁文件记录 PID) 防止多次打开设置窗口, 重复触发直接唤醒既有宿主窗口; 配置写入 `~/.config/snap/config.json` 后, 活动中的叠加层与设置界面轮询比对 `main_config_mtime()` 自动同步最新语言、高亮描边、压缩级别与预设改动.
   - 非 macOS 平台保留 `settings.rs` 作为跨端兜底配置 UI 实现, 避免阻断 Windows / Linux 编译与交互.
3. **聚焦 13 个精选语种、全量 IME 输入法直连与动态系统字体发现 (`i18n.rs`, `text.rs`, `overlay.rs`, `pal/macos.rs`)**:
   - `Locale::ALL` 收敛为 13 个高频核心语种: UN 五常与中文分支 (`zh-CN`、`zh-HK`、`zh-MO`、`en`、`fr`、`ru`)、东亚 (`ja`、`ko-KR`、`ko-KP`) 及中东地区 (`ar`、`fa`、`he`、`tr`), 默认 `system` 优先读取原生 OS 语言设置;
   - `TextEngine` 运行时遍历系统字体与资源目录动态发现 `AssetData/PingFang.ttc` 等系统字体文件 (并完整路由 CJK 全角标点/扩展区、韩文谚文兼容字母与阿拉伯/希伯来语段); 在 macOS 对 RTL 及复杂连字脚本 (`ar`/`fa`/`he`) 经 Cocoa `NSBitmapImageRep` 离屏连字排印并缓存;
   - 交互叠加层在激活文字/搜索输入框时动态启用 `set_ime_allowed(true)`、`WindowEvent::Ime` (支持 Preedit 下划线与 Commit 提交) 及 `set_macos_overlay_ime_mode(true)` (将叠加窗暂落至 level `100` 避免遮挡系统输入法候选框), 确保 13 语种全量原汁原味输入.

## 后果与权衡取舍 (Consequences & Trade-offs)

**正面收益**

- **极简预设零负担**: `minimal` 与未勾选 `builtin.crosshair` 等场景下不创建无关插件实例, 既省内存又提升交互首帧与渲染效率;
- **原汁原味设置体验**: 消除了自绘窗口的不自然质感与列表跳顶/弹窗打断问题, 支持自由缩放且配置即时生效;
- **国际化精度提升**: 精选 13 语种便于高质量校对专业截图与系统 UI 术语.

**代价与风险**

- **设置界面平台分化维护成本**: macOS 走原生 `objc2-app-kit` (`settings_macos.rs`), Windows / Linux 暂沿用 `settings.rs`, 新增偏好项时需同步更新两端视图与本地化文案表 (已通过 `render_settings_tabs_produce_non_empty_hitboxes` 与 `all_curated_locales_have_ui_strings` 单测守护同步).

## 验证方式与关联引用 (Validation & References)

- `unactivated_plugins_are_not_loaded_at_runtime` 验证未勾选插件严格保持 `None`;
- `settings_instance_lock_enforces_single_owner_and_stores_pid` 验证设置单实例锁与 PID 记录语义;
- `parses_curated_bcp47_tags`、`all_curated_locales_have_ui_strings` 与 `help_respects_80_cols_and_english_has_zero_cjk` 验证 13 语种全覆盖与英文零 CJK 溢出;
- macOS 实机启动 `snap settings` 验证可缩放、`CreateNew` 内联创建预设、语言列表滚动不跳顶与单实例前置聚焦.
