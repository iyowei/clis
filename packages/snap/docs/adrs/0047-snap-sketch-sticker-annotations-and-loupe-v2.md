# ADR 0047: `snap` 标注体系采用锚点确定性手绘引擎、贴纸白边阴影、原生 Emoji 光栅缓存与双锚点放大镜

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-18
> **决策者**: 沈委
> **标签**: [产品, 架构, 视觉设计, 图形渲染, 交互体验]
> **影响范围**: packages/snap

---

## 上下文与问题 (Context & Problem)

经过多轮高强度实机对撞审查后, 用户对 `snap` 的视觉质感和像素级操作精度提出了更明确的标准:

1. **视觉气质升级**: 几何规整、直来直去的箭头与线框观感呆板, 缺乏 Skitch 类精致贴纸与自然手绘质感; 同时缺少直线 (`Line`)、双向箭头 (`Double`)、手绘矩形/椭圆框 (`ShapeAnnotate`)、文字气泡标注 (`TextSticker`)、Skitch 徽章贴纸 (`CalloutSticker`) 以及高频彩色 Emoji 贴纸 (`EmojiSticker`).
2. **暗色墨迹对比度失效**: 在深色窗口或暗幕之上选择黑色画笔/墨迹 (`#1C1C20`) 时, 图元直接与背景融为一体难以辨识.
3. **像素级对齐 (`1px` 贴边) 精度瓶颈**: 放大镜一旦移动位置就会同步改变被放大的采样点, 用户在试图把箭头或选区边界贴齐一条细线「上方 1 像素」时无法固定观察窗口同时平移放大镜内部视角, 且缺少边框粗细与倍率的灵活控制; 高亮插件 (`builtin.highlight`) 边框默认开启亦破坏聚光灯自然感.

## 放弃掉的替代方案 (Options Considered & Rejected)

**[方案 A: 使用伪随机计时器或动态帧序号制造手绘抖动]**

放弃理由: 每帧或每次移动拖拽都会因重新摇号而让线条剧烈抖动闪烁, 无法用于精确标注且违反交互稳定性.

**[方案 B: 引入通用跨端 Emoji 解析库与系统颜色字体子集化渲染引擎]**

放弃理由: 引入 `harfbuzz`/`COLRv1`/`sbix` 全套彩色表情光栅栈会大幅增加二进制体积与编译耗时, 而用户当前核心桌面体验 (尤其是 Apple 彩色 Emoji 立体质感) 在 macOS 上可通过系统 `AppleColorEmoji` 原生渲染并以最小代价封装于隔离模块.

**[方案 C: 仅扩展预设静态倍率的单锚点放大镜]**

放弃理由: 当放大镜自身中心绑定死采样中心时, 微调边界往往因手指/指针悬停位置本身被放大镜边缘遮挡或视角随镜框逃逸, 始终无法舒适完成 1px 贴线观察.

## 决策与理由 (Decision & Why)

1. **锚点确定性手绘引擎与模切贴纸风描边 (`src/render/sketch.rs`)**:
   - 采用空间锚点哈希函数 `anchor_seed(x, y)` 对每条路径生成确定性的微妙有机曲率与起止笔触扰动, 既保留温暖自然的 Skitch/Excalidraw 手绘质感, 又保证静态预览、拖动平移与最终无损导出结果完全稳定零闪烁;
   - 所有矢量前景标注统一走「双层柔暗抬升阴影 + 纯白 (`#FFFFFF`, `alpha = 252`) 圆角模切外描边 (`draw_sticker_closed_path` / `draw_sticker_stroked_path`) + 内层彩色填充」, 确保即便是碳黑 (`[28, 28, 32, 255]`) 墨迹在纯黑或深色背景下依然边界锋利、主体突出.
2. **扩充 10 枚独立内置插件、全量 Unicode Emoji 选择器与无损原语 (`src/plugin/*`, `src/scene/annotation.rs`)**:
   - `builtin.arrow` (`A`) 升级为支持 `ArrowStyle::Single` (单箭头)、`ArrowStyle::Double` (双向箭头) 与 `ArrowStyle::Line` (有机手绘直线);
   - 新增 `builtin.shape` (`B`, `AnnotateShapeKind::Rect | Ellipse` 手绘矩形/椭圆框)、`builtin.text` (`T`, `TextSticker` 支持 13 语种 IME 实时输入)、`builtin.sticker` (`K`, 专注 `StickerKind::{Exclamation, Question, Check, Cross, Star}` 五款 Skitch 徽章贴纸), 并将 `builtin.emoji` (`E`) 独立拆分为支持全量 9 大类 `1,900+` Unicode 彩色表情 (`emojis` crate + 中英文关键词检索 + 8x6 滚轮分页浮动窗) 的专业 Emoji 选择器 (`EmojiSticker`);
   - 全部可缩放标注图元统一提供交互边界手柄 (`resize_handles` / `resize_by_handle`) 并纳入 `SceneHistory` 命令栈与优先命中仲裁 (`prioritized_hit_test_prefers_foreground_arrow_inside_highlight`), 支持鼠标悬停即时切换手形/拉伸光标 (无需先点击)、绘图过程中持续保持工具栏可见、失焦重选、框选多选、拖拽变换与 Undo/Redo; 所有次级属性条模式/尺寸按钮统一为纯矢量图标 + 悬停长按本地化提示.
3. **macOS `AppleColorEmoji` 分桶光栅缓存 (`src/render/emoji.rs`)**:
   - 在 macOS 通过 `NSBitmapImageRep` 结合 `NSFont("AppleColorEmoji")` 离屏高质量绘制真实彩色 Emoji, 并以 `(emoji, 4px 对齐桶尺寸)` 为键缓存在进程内全局 `HashMap<..., Arc<Pixmap>>` 中, 拖拽拖动过程零重复光栅化开销; 非 macOS 平台安全回退至 `TextEngine` 文本字形绘制.
4. **双锚点放大镜 2.0 (`MagnifierLoupe`) 与默认无边框聚光高亮**:
   - `DrawPrimitive::MagnifierLoupe` 将 `center` (镜框在画布上的位置) 与 `sample_center` (内部采样画面的中心坐标) 解耦, 引入 `LoupeDragMode::{Lens, Content}` (在 `Content` 模式下镜框静止不动, 鼠标直接平移放大镜内部观察画面, 轻松看清并贴合 1px 目标边线);
   - 支持次级工具条与滚轮调整 `zoom` (`LOUPE_ZOOMS = [1.5, 2.2, 3.2]`) 与 `border_px` (`LOUPE_BORDER_WIDTHS = [1.5, 3.2, 6.0]`);
   - `SnapConfig::highlight_outline` 默认 `false`, 仅在用户显式勾选后为 `SpotlightHighlight` 叠加外缘 1px 描边.

## 后果与权衡取舍 (Consequences & Trade-offs)

**正面收益**

- **对比度与质感兼具**: 深色主题与黑墨水印再无视觉融合盲区, 截图注解兼具手绘温度与贴纸识别度;
- **1px 对齐自由度跃升**: 双锚点放大镜真正实现「看着静止的高清局部视窗微调 1px 目标边界」;
- **统一可撤销多选生态**: 10 类内置工具全部共享一致的图元历史、边界缩放手柄与悬停光标反馈逻辑.

**代价与风险**

- **非 macOS 端 Emoji 彩显待后续补齐**: Linux/Windows 端目前在回退通道使用 `TextEngine` 单色轮廓绘制 Emoji, Phase 3 跨端打磨时需接入 DirectWrite / FreeType 彩色位图渲染以补齐三端彩色一致性;
- **高亮亮度和前景图元分层**: 当聚光高亮与前景箭头/贴纸重叠时, 必须保持前景矢量始终高于底层聚光暗幕 (已由场景图分段合成顺序与优先命中单测保障).

## 验证方式与关联引用 (Validation & References)

- `renders_apple_color_emoji_into_pixmap` 实测 `AppleColorEmoji` 离屏彩色像素生成;
- `loupe_content_pan_moves_sample_center_without_moving_lens_center` 与 `loupe_pan_samples_offset_region_in_export` 验证双锚点放大镜内容平移预览与导出采样一致;
- `shape_text_and_sticker_primitives_hit_test_and_translate`、`export_applies_shape_text_callout_and_emoji_annotations`、`prioritized_hit_test_prefers_foreground_arrow_inside_highlight` 验证新图元命中、拖拽、优先拣选与导出合成全链路.
