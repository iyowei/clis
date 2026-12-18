# ADR 0048: `snap` 多格式无损管线、真轮廓透明贴图、本地离线 OCR 与滚动长截屏

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-18
> **决策者**: 沈委
> **标签**: [产品, 架构, 图形渲染, 性能, 安全]
> **影响范围**: packages/snap

---

## 上下文与问题 (Context & Problem)

完成 V4 手绘标注与原生 AppKit 设置重构后, 真实高频使用场景继续暴露出六类需要系统性收口的体验与工程问题:

1. **导出格式与 Retina 体积控制**: 仅支持单一 PNG 导出, 缺乏现代高压缩比无损格式 (`AVIF` / `WebP`), 也缺少一键将 Retina 2x 物理像素导出自动缩回 1x 逻辑尺寸的偏好开关.
2. **非矩形选区置顶贴图被 `softbuffer` 直角底框包裹**: 跨端 `softbuffer` 缓冲仅支持 `0x00RRGGBB` 不透明像素, 无法呈现云朵、邮票、椭圆、圆角或文字抠图选区的原生透明边缘与真轮廓阴影, 且多枚贴图并存时容易因 `Esc` 连击或焦点切换而误关全部浮窗.
3. **缺席长内容拼接与本地隐私 OCR**: 缺乏滚动长截屏拼接长网页/长代码的能力; 同时截图提取文字若接入远程接口会带来截图内容泄露风险.
4. **刘海/大圆角屏幕边缘框选高亮被裁切**: 最大化应用吸附框选贴边 `2.5px` 在带物理圆角与安全区的笔记本内置屏幕四角被物理角标遮盖.
5. **macOS 原生视觉一致性细节不足**: Dock/Switcher 仍显示通用绿色 `exec` 图标; 设置侧边栏选中态丢失彩色 Squircle 图标、子页面返回缺少 `< | >` 系统分段历史胶囊; 聚光高亮次级工具条仍残留文字开关而非滑块; 贴纸缺少 Skitch 风格 360° 指向指示标.

## 放弃掉的替代方案 (Options Considered & Rejected)

**[方案 A: 继续基于 `winit` + `softbuffer` 模拟透明 Pin 与自定义阴影]**

放弃理由: `softbuffer` 在 macOS/Linux 上无真实 Per-Pixel Alpha 合成通道, 强行叠层既无法让 `NSWindow` 计算非矩形真实投影, 也难以在不窃取焦点的前提下响应未聚焦滚轮缩放与精细 `Shift`/`Option` 调透明度.

**[方案 B: 使用 `ravif` + NASM 汇编或 AGPL 编码器构建 AVIF]**

放弃理由: 部分构建环境无 `nasm` 工具链且需严格遵循开源许可证合规边界; 经实测直接静态链接 `libavif-sys` (`codec-aom`, MIT/BSD) 并锁定 `AVIF_MATRIX_COEFFICIENTS_IDENTITY` + YUV444 全色域采样可兼顾零汇编工具依赖与数学 100% 像素级无损还原.

**[方案 C: 使用第三方云端 API 或捆绑大型神经网络权重进行 OCR]**

放弃理由: 违反本地隐私零上传原则且显著膨胀 CLI 体积; macOS 原生 `Vision.framework` (`VNRecognizeTextRequest`) 自带离线高精度识别模型 (支持多语种自动探测与本地字体布局恢复), 零网络、零额外二进制体积负担.

## 决策与理由 (Decision & Why)

1. **三格式数学 100% 像素无损引擎与 Retina 2x->1x (`src/optimize.rs`, `src/config.rs`)**:
   - 新增 `OutputFormat::{Png, Avif, Webp}` (默认 `Png`, CLI `--format <png|avif|webp>` 与设置全局即时生效);
   - PNG 沿用 `oxipng`; WebP 通过 `libwebp` (`lossless = 1, exact = 1, alpha_compression = 0`) 保留全通道 RGB 与 Alpha; AVIF 通过 `libavif-sys` (`codec-aom`) 以 YUV444 `Identity` 矩阵、`Range::Full` 与 `AVIF_QUALITY_LOSSLESS` 实现数学比特精确无损;
   - 新增 `SnapConfig::downscale_retina_2x` (默认 `false`), 开启且屏幕 `scale_factor >= 1.5` 时通过 `downscale_retina_if_enabled` 先转预乘 Alpha 再执行 Lanczos3 重采样, 最后反预乘还原直通 RGBA, 杜绝透明边缘发黑.
2. **macOS 原生透明真轮廓 `Pin` 独立窗与 `SNAPRGB2` 协议 (`src/pin_macos.rs`, `src/pin.rs`)**:
   - 升级移交协议为 `SNAPRGB2` (`write_pin_raw_rgba_v2`), 附带 `OutputFormat`、`downscale_2x` 与 `source_scale` 元数据并兼容旧版 `SNAPRGBA` 与标准 PNG;
   - macOS `PinWindow`/`PinView` 使用预乘 Alpha `NSBitmapImageRep` 绘制进无边框透明 `NSWindow`: 检测到透明通道裁剪 (`alpha < 250`) 时彻底取消矩形底框与圆角裁切并调用 `window.invalidateShadow()`, 由系统直接按透明轮廓投射原生阴影;
   - 支持悬停展示右上角毛玻璃 `×` 独立关闭按钮、`isARepeat()` 过滤 + `app.hide(None)` 防止 `Esc` 级联误关兄弟贴图、未激活状态下直接响应滚轮居中缩放 (`0.25x..4.0x`) 与 `Shift`/`Option + 滚轮` 透明度调节 (`0.15..1.0`), 并提供 `⌘C` / `⌘S` / `⌘O` 本地 OCR 与原生右键菜单.
3. **100% 本地离线 OCR (`builtin.ocr`, `O`) 与滚动长截屏 (`builtin.scroll`, `L`)**:
   - `src/ocr.rs` 在 macOS 调用原生 `Vision.framework` (`VNRecognizeTextRequest`, `RecognitionLevel = Accurate`, `automaticallyDetectsLanguage = true`), 按 Y 坐标行聚类还原阅读顺序, 严格零网络传输 (非 macOS 回退至本地 `tesseract` CLI);
   - `src/scroll.rs` + `src/scroll_macos.rs` 提供固定顶/底栏自动剔除 (`detect_sticky_chrome`)、行特征初筛 + 多列像素 MAD 精确对齐 (`find_downward_scroll_offset`, 支持大跨度步长双锚点回退), 外扩 8pt 点击穿透导框确保内部抓取像素零污染, 配备独立浮动 HUD 支持 `CGEventCreateScrollWheelEvent2` 自动滚动与复制/保存/Pin 出口.
4. **多屏 HiDPI 加固与屏幕圆角适配高亮 (`src/coords.rs`, `src/pal/macos.rs`, `src/compositor.rs`)**:
   - 采集每台显示器 `display_id`、`is_builtin`、`safe_area_top_pt` 与 `physical_corner_radius_pt`;
   - `compute_snap_highlight_geometry` 仅对存在物理圆角的屏幕角落在绘制窗口吸附白框时扩大安全内缩与同心圆角半径, 而实际抓取区域仍保持 100% 完整窗口像素.
5. **Skitch 旋转指示贴纸、高亮滑块与 macOS 系统设置级视觉对齐 (`src/plugin/*`, `src/settings_macos.rs`)**:
   - 高亮次级工具条升级为纯矢量图标开关与横向连续圆角滑块 (`0..=36pt`), 并从设置界面移除 `HighlightOutline` 选项;
   - 新增旋转 360° 瞄准手柄与可拖动方向的 `CalloutSticker::pointer_angle` Skitch 模切贴纸, 并补全 `TextSticker` 双向拐角缩放手柄与 `Text` 模式优先手柄命中;
   - `pal::macos::install_macos_app_icon` 绘制 512pt Apple Squircle 渐变取景器图标替换 `exec` 图标; `settings_macos.rs` 全面换装双色梯度 Squircle SF Symbol 徽章 (选中态保留显示)、顶部 `< | >` 分段历史胶囊与 4 行输出配置卡片 (`settings.rs` 同步镜像).

## 后果与权衡取舍 (Consequences & Trade-offs)

**正面收益**

- **三格式比特无损**: 同一套截图管线即可按需求在最小体积 (`AVIF`/`WebP`) 与通用兼容 (`PNG`) 间零损切换;
- **原生体验跃迁**: 非矩形透明贴图、本地离线 OCR、滚动长截屏与 Apple 设置视觉一致度一次补齐;
- **零常驻保持完整**: Pin、Scroll 与 Settings 仍保持独立按需生命周期, 关闭即彻底退出释放内存.

**代价与风险**

- **编译依赖微增**: 引入 `libavif-sys` (`codec-aom`) 与 `webp` 会增加首次全量构建耗时, 在非 macOS 端滚动长截屏暂留 CLI 错误兜底待 Phase 3 对齐.

## 验证方式与关联引用 (Validation & References)

- `lossless_avif_is_bit_exact_for_opaque_and_transparent_cutout` 与 `lossless_webp_is_bit_exact_for_opaque_and_transparent_cutout` 验证透底抠图与噪点图经 AVIF/WebP 编码解码前后 RGBA8 逐像素比特完全一致;
- `retina_downscale_halves_2x_preserves_alpha_and_skips_1x` 验证 pre-multiplied Lanczos3 2x->1x 缩图无黑边且对 1x 自动跳过;
- `ocr::tests::local_ocr_recognizes_rendered_english_text_offline` 实测 macOS Apple Vision 离线识别高分对比度图像文字;
- `scroll::tests::stitches_tall_document_across_variable_scroll_steps_bit_exact` 与 `stitches_page_with_sticky_header_without_duplicating_header` 验证可变步长及固定顶栏长图无缝拼接;
- `raw_rgba_v2_handover_preserves_format_and_scale` 与 `compositor::tests::snap_highlight_adapts_corners_by_display_shape` 验证 `SNAPRGB2` 移交与屏幕圆角适配逻辑.
