pub mod arrow;
pub mod aspect;
pub mod backdrop;
pub mod counter;
pub mod crosshair;
pub mod emoji;
pub mod highlight;
pub mod loupe;
pub mod marker;
pub mod mosaic;
pub mod optimize;
pub mod pixel_snap;
pub mod shape_annotate;
pub mod sticker;
pub mod text_annotate;

use crate::config::{ExternalPluginManifest, RuntimeSessionConfig};
use crate::coords::CanvasLocalPt;
use crate::export::OutputFormat;
use crate::i18n::{Locale, UiStrings, V3UiStrings, V4UiStrings, V6UiStrings};
pub use arrow::ArrowPlugin;
use backdrop::BackdropConfig;
pub use counter::CounterPlugin;
pub use crosshair::CrosshairPlugin;
pub use emoji::EmojiPlugin;
pub use highlight::HighlightPlugin;
pub use loupe::LoupePlugin;
pub use marker::MarkerPlugin;
pub use mosaic::MosaicPlugin;
pub use optimize::{LosslessLevel, OptimizePlugin};
pub use shape_annotate::ShapeAnnotatePlugin;
pub use sticker::StickerPlugin;
pub use text_annotate::TextAnnotatePlugin;

/// 工具所属分组.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolGroup {
    Draw,
    Redact,
}

/// 箭头 / 直线样式 (单箭头 / 双向箭头 / 有机直线).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ArrowStyle {
    #[default]
    Single,
    Double,
    Line,
}

/// 框选标注几何形态 (手绘贴纸矩形 / 圆形与椭圆).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnnotateShapeKind {
    #[default]
    Rect,
    Ellipse,
}

/// 文字标注视觉风格: 圆角底板标签 (默认) vs 模切白边贴纸.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextStyle {
    #[default]
    Badge,
    Sticker,
}

impl TextStyle {
    pub const ALL: [Self; 2] = [Self::Badge, Self::Sticker];
}

/// Skitch 经典徽章贴纸种类.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StickerKind {
    #[default]
    Exclamation,
    Question,
    Check,
    Cross,
    Star,
}

impl StickerKind {
    pub const ALL: [Self; 5] = [
        Self::Exclamation,
        Self::Question,
        Self::Check,
        Self::Cross,
        Self::Star,
    ];
}

/// 马克笔标注样式: 荧光涂色带 (默认) / 波浪下划线 / 手绘下划线.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MarkerStyle {
    #[default]
    Highlight,
    Wave,
    Underline,
}

impl MarkerStyle {
    pub const ALL: [Self; 3] = [Self::Highlight, Self::Wave, Self::Underline];
}

/// 放大镜拖拽模式: 整体移动镜框 vs 保持镜框固定仅平移内部采样画面.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LoupeDragMode {
    #[default]
    Lens,
    Content,
}

/// 插件元数据.
#[derive(Debug, Clone)]
pub struct ToolMeta {
    pub id: &'static str,
    pub shortcut: char,
    pub group: ToolGroup,
}

impl ToolMeta {
    #[must_use]
    pub fn localized_name(&self, locale: Locale) -> &'static str {
        let s = UiStrings::for_locale(locale);
        let v3 = V3UiStrings::for_locale(locale);
        let v4 = V4UiStrings::for_locale(locale);
        let v6 = V6UiStrings::for_locale(locale);
        match self.id {
            "builtin.arrow" => s.arrow,
            "builtin.shape" => v4.shape_annotate,
            "builtin.marker" => v6.marker_label,
            "builtin.counter" => v6.counter_label,
            "builtin.text" => v4.text_annotate,
            "builtin.sticker" => v4.sticker_annotate,
            "builtin.emoji" => v4.emoji_annotate,
            "builtin.mosaic" => s.mosaic,
            "builtin.loupe" => s.loupe,
            "builtin.highlight" => v3.highlight,
            "builtin.backdrop" => v6.backdrop_label,
            "builtin.pixel_snap" => v6.pixel_snap_label,
            "builtin.aspect" => v6.aspect_label,
            "builtin.ocr" => v4.ocr_label,
            "builtin.scroll" => v4.scroll_label,
            "builtin.pin" => s.pin,
            "builtin.optimize" => v6.optimize_label,
            "builtin.crosshair" => v3.crosshair,
            _ => self.id,
        }
    }
}

impl ToolGroup {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draw => "draw",
            Self::Redact => "redact",
        }
    }
}

/// 键盘修饰键状态.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub cmd_or_ctrl: bool,
    pub alt: bool,
}

/// 画布交互事件.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ToolEvent {
    PointerDown {
        pos: CanvasLocalPt,
        modifiers: Modifiers,
    },
    PointerMove {
        pos: CanvasLocalPt,
        modifiers: Modifiers,
    },
    PointerUp {
        pos: CanvasLocalPt,
        modifiers: Modifiers,
    },
    #[allow(dead_code)]
    Cancel,
}

/// 宿主渲染原语 (与设计文档 plugin-protocol.md 对齐).
#[derive(Debug, Clone, PartialEq)]
pub enum DrawPrimitive {
    Arrow {
        start: CanvasLocalPt,
        end: CanvasLocalPt,
        color: [u8; 4],
        stroke_px: f32,
        style: ArrowStyle,
    },
    ShapeAnnotate {
        kind: AnnotateShapeKind,
        filled: bool,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: [u8; 4],
        stroke_px: f32,
    },
    TextSticker {
        pos: CanvasLocalPt,
        text: String,
        color: [u8; 4],
        font_px: f32,
        style: TextStyle,
    },
    /// 荧光半透明马克笔高亮带、波浪下划线或手绘风格下划线.
    MarkerStroke {
        points: Vec<CanvasLocalPt>,
        color: [u8; 4],
        width_px: f32,
        snapped: bool,
        style: MarkerStyle,
    },
    /// 自动递增或手动设定的圆形序号步骤贴纸 (`1`, `2`, `3`...).
    StepCounter {
        center: CanvasLocalPt,
        number: u32,
        color: [u8; 4],
        radius_px: f32,
    },
    CalloutSticker {
        center: CanvasLocalPt,
        size_px: f32,
        kind: StickerKind,
        color: [u8; 4],
        pointer_angle: Option<f32>,
    },
    EmojiSticker {
        center: CanvasLocalPt,
        size_px: f32,
        emoji: String,
    },
    PixelateRect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        block_px: u32,
    },
    PixelateStroke {
        points: Vec<CanvasLocalPt>,
        radius_px: f32,
        block_px: u32,
    },
    MagnifierLoupe {
        center: CanvasLocalPt,
        sample_center: CanvasLocalPt,
        radius_px: f32,
        zoom: f32,
        border_px: f32,
    },
    /// 局部框选聚光高亮: 选中框内部保持 100% 原图亮度, 非高亮区压暗 (非放大镜).
    SpotlightHighlight {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        corner_radius_px: f32,
        dim_alpha: u8,
        show_outline: bool,
        outline_color: [u8; 4],
        outline_width_px: f32,
    },
}

/// 不可变注解节点 (用于提交至 `SceneHistory` 图元栈).
#[derive(Debug, Clone, PartialEq)]
pub struct AnnotationOp {
    pub tool_id: &'static str,
    pub primitives: Vec<DrawPrimitive>,
}

/// 插件处理事件后的输出.
#[derive(Debug, Clone, PartialEq)]
pub enum ToolOutput {
    Preview(Vec<DrawPrimitive>),
    Commit(AnnotationOp),
    Discard,
    None,
}

/// A 层交互画布插件 Trait (内置箭头/框选标注/文字/贴纸/马赛克/高亮/放大镜与未来 WASM 沙箱共同契约).
pub trait CanvasToolPlugin {
    fn meta(&self) -> ToolMeta;
    fn handle_event(&mut self, event: ToolEvent) -> ToolOutput;
    fn reset(&mut self);
}

/// 导出后无损优化插件契约 (内置 `builtin.optimize` 及未来扩展导出优化器统一边界).
pub trait ExportOptimizePlugin {
    #[allow(dead_code)]
    fn id(&self) -> &'static str;
    #[allow(dead_code)]
    fn level(&self) -> LosslessLevel;
    fn encode_optimized(
        &self,
        width: u32,
        height: u32,
        rgba: &[u8],
        format: OutputFormat,
    ) -> Result<Vec<u8>, String>;
}

/// Skitch 风格高亮贴纸调色盘 RGBA.
pub const ARROW_PALETTE: [[u8; 4]; 6] = [
    [255, 45, 85, 255],  // Skitch Rose-Red (#FF2D55)
    [255, 107, 0, 255],  // Skitch Vivid Orange (#FF6B00)
    [255, 204, 0, 255],  // Apple Gold Yellow (#FFCC00)
    [72, 157, 110, 255], // Sage Emerald Green (#489D6E)
    [10, 132, 255, 255], // Apple Electric Blue (#0A84FF)
    [28, 28, 32, 255],   // Carbon Ink (#1C1C20)
];

/// 局部聚光高亮描边色板 (首色为经典纯白, 后续与全局 6 色调色盘对齐).
pub const HIGHLIGHT_OUTLINE_PALETTE: [[u8; 4]; 7] = [
    [255, 255, 255, 255],
    ARROW_PALETTE[0],
    ARROW_PALETTE[1],
    ARROW_PALETTE[2],
    ARROW_PALETTE[3],
    ARROW_PALETTE[4],
    ARROW_PALETTE[5],
];

/// 局部聚光高亮描边粗细档位与安全上下界 (逻辑 pt: 下限不至于细不可见, 上限不过度臃肿).
pub const HIGHLIGHT_OUTLINE_WIDTHS: [f32; 3] = [2.0, 3.0, 4.5];
pub const MIN_HIGHLIGHT_OUTLINE_PT: f32 = 2.0;
pub const MAX_HIGHLIGHT_OUTLINE_PT: f32 = 6.0;
pub const DEFAULT_HIGHLIGHT_OUTLINE_PT: f32 = HIGHLIGHT_OUTLINE_WIDTHS[1];

/// Emoji 图标大小档位 (逻辑点基准).
pub const EMOJI_SIZES: [f32; 3] = [32.0, 44.0, 64.0];

/// 箭头/线框粗细档位 (逻辑点基准, 按显示器缩放比缩放).
pub const ARROW_WIDTHS: [f32; 3] = [2.5, 4.5, 7.5];

/// 文字标注字号档位 (逻辑点基准).
pub const TEXT_FONT_SIZES: [f32; 3] = [16.0, 24.0, 36.0];

/// 马赛克块尺寸档位 (逻辑点基准, 按显示器缩放比缩放).
pub const MOSAIC_BLOCK_SIZES: [u32; 3] = [6, 10, 16];

/// 马赛克笔刷半径档位 (逻辑点基准).
pub const MOSAIC_BRUSH_RADII: [f32; 3] = [12.0, 18.0, 28.0];

/// 局部聚光放大镜倍率档位.
pub const LOUPE_ZOOMS: [f32; 3] = [1.5, 2.2, 3.2];

/// 局部聚光放大镜边框粗细档位 (逻辑点基准).
pub const LOUPE_BORDER_WIDTHS: [f32; 3] = [1.5, 3.2, 6.0];

/// 局部聚光放大镜默认半径 (逻辑点).
pub const DEFAULT_LOUPE_RADIUS_PT: f32 = 54.0;

/// 荧光马克笔宽度档位 (逻辑点基准, 按显示器缩放比缩放).
pub const MARKER_WIDTHS: [f32; 3] = [10.0, 18.0, 28.0];

/// 序号步骤徽章直径档位 (逻辑点基准).
pub const COUNTER_SIZES: [f32; 3] = [24.0, 32.0, 44.0];

/// 局部聚光高亮周围压暗强度档位 (`dim_alpha`: 轻 / 中 / 深).
pub const HIGHLIGHT_DIM_PRESETS: [u8; 3] = [96, 136, 176];

/// 按当前预设开关按需加载的运行时插件实例表 (未激活插件始终保持 `None` / 空列表, 绝不实例化或加载).
#[derive(Debug, Default)]
pub struct LoadedPlugins {
    pub crosshair: Option<CrosshairPlugin>,
    pub arrow: Option<ArrowPlugin>,
    pub shape_annotate: Option<ShapeAnnotatePlugin>,
    pub marker: Option<MarkerPlugin>,
    pub counter: Option<CounterPlugin>,
    pub text: Option<TextAnnotatePlugin>,
    pub sticker: Option<StickerPlugin>,
    pub emoji: Option<EmojiPlugin>,
    pub mosaic: Option<MosaicPlugin>,
    pub highlight: Option<HighlightPlugin>,
    pub loupe: Option<LoupePlugin>,
    pub backdrop: Option<BackdropConfig>,
    #[allow(dead_code)]
    pub aspect_enabled: bool,
    pub pixel_snap_enabled: bool,
    pub pin_enabled: bool,
    pub ocr_enabled: bool,
    pub scroll_enabled: bool,
    pub optimize: Option<OptimizePlugin>,
    pub external_actions: Vec<ExternalPluginManifest>,
}

impl LoadedPlugins {
    #[must_use]
    pub fn load_for_session(session: &RuntimeSessionConfig) -> Self {
        Self {
            crosshair: session.crosshair.then(CrosshairPlugin::default),
            arrow: session.arrow.then(ArrowPlugin::default),
            shape_annotate: session.shape_annotate.then(ShapeAnnotatePlugin::default),
            marker: session.marker.then(MarkerPlugin::default),
            counter: session.counter.then(CounterPlugin::default),
            text: session.text.then(TextAnnotatePlugin::default),
            sticker: session.sticker.then(StickerPlugin::default),
            emoji: session.emoji.then(EmojiPlugin::default),
            mosaic: session.mosaic.then(MosaicPlugin::default),
            highlight: session
                .highlight
                .then(|| HighlightPlugin::default().with_outline(session.highlight_outline)),
            loupe: session.loupe.then(LoupePlugin::default),
            backdrop: session.backdrop.then(BackdropConfig::default),
            aspect_enabled: session.aspect,
            pixel_snap_enabled: session.pixel_snap,
            pin_enabled: session.pin,
            ocr_enabled: session.ocr,
            scroll_enabled: session.scroll,
            optimize: session
                .optimize
                .then(|| OptimizePlugin::new(session.lossless_png)),
            external_actions: session.external_actions.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SnapConfig;

    #[test]
    fn unactivated_plugins_are_not_loaded_at_runtime() {
        let mut cfg = SnapConfig::default();

        let min_session =
            RuntimeSessionConfig::resolve(&cfg, Some("minimal"), None, false).unwrap();
        let min_loaded = LoadedPlugins::load_for_session(&min_session);
        assert!(min_loaded.crosshair.is_none());
        assert!(min_loaded.arrow.is_none());
        assert!(min_loaded.shape_annotate.is_none());
        assert!(min_loaded.marker.is_none());
        assert!(min_loaded.counter.is_none());
        assert!(min_loaded.text.is_none());
        assert!(min_loaded.sticker.is_none());
        assert!(min_loaded.emoji.is_none());
        assert!(min_loaded.mosaic.is_none());
        assert!(min_loaded.highlight.is_none());
        assert!(min_loaded.loupe.is_none());
        assert!(min_loaded.backdrop.is_none());
        assert!(!min_loaded.aspect_enabled);
        assert!(!min_loaded.pixel_snap_enabled);
        assert!(!min_loaded.pin_enabled);
        assert!(!min_loaded.ocr_enabled);
        assert!(!min_loaded.scroll_enabled);
        assert!(min_loaded.optimize.is_none());
        assert!(min_loaded.external_actions.is_empty());

        let full_session = RuntimeSessionConfig::resolve(&cfg, Some("full"), None, false).unwrap();
        let full_loaded = LoadedPlugins::load_for_session(&full_session);
        // 十字准星默认不启用, 不得被全功能预设自动加载
        assert!(full_loaded.crosshair.is_none());
        assert!(full_loaded.arrow.is_some());
        assert!(full_loaded.shape_annotate.is_some());
        assert!(full_loaded.marker.is_some());
        assert!(full_loaded.counter.is_some());
        assert!(full_loaded.text.is_some());
        assert!(full_loaded.sticker.is_some());
        assert!(full_loaded.emoji.is_some());
        assert!(full_loaded.mosaic.is_some());
        assert!(full_loaded.highlight.is_some());
        assert!(full_loaded.loupe.is_some());
        assert!(full_loaded.backdrop.is_some());
        assert!(full_loaded.aspect_enabled);
        assert!(full_loaded.pixel_snap_enabled);
        assert!(full_loaded.pin_enabled);
        assert!(full_loaded.ocr_enabled);
        assert!(full_loaded.scroll_enabled);
        assert!(full_loaded.optimize.is_some());

        cfg.create_preset("aim", vec![crate::config::BUILTIN_CROSSHAIR.to_string()])
            .unwrap();
        let aim_session = RuntimeSessionConfig::resolve(&cfg, Some("aim"), None, false).unwrap();
        let aim_loaded = LoadedPlugins::load_for_session(&aim_session);
        assert!(aim_loaded.crosshair.is_some());
        assert!(aim_loaded.arrow.is_none());
        assert!(aim_loaded.shape_annotate.is_none());
        assert!(aim_loaded.marker.is_none());
        assert!(aim_loaded.counter.is_none());
        assert!(aim_loaded.text.is_none());
        assert!(aim_loaded.sticker.is_none());
        assert!(aim_loaded.mosaic.is_none());
        assert!(aim_loaded.backdrop.is_none());
        assert!(!aim_loaded.aspect_enabled);
        assert!(!aim_loaded.pixel_snap_enabled);
        assert!(aim_loaded.optimize.is_none());
    }
}
