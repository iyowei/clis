use super::*;

/// 当前激活的标注/编辑工具.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTool {
    Select,
    Shape,
    Arrow,
    ShapeAnnotate,
    Marker,
    Counter,
    Text,
    Sticker,
    Emoji,
    Mosaic,
    Highlight,
    Loupe,
    Backdrop,
    Aspect,
}

/// 启用的工具栏插件集合 (按预设或命令行解析结果动态裁剪 Toolbar, 未启用插件绝不注入).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnabledToolbarTools {
    pub arrow: bool,
    pub shape_annotate: bool,
    pub marker: bool,
    pub counter: bool,
    pub text: bool,
    pub sticker: bool,
    pub emoji: bool,
    pub mosaic: bool,
    pub highlight: bool,
    pub loupe: bool,
    pub backdrop: bool,
    pub aspect: bool,
    pub pixel_snap: bool,
    pub pin: bool,
    pub ocr: bool,
    pub scroll: bool,
    pub optimize: bool,
    pub external_count: usize,
}

impl Default for EnabledToolbarTools {
    fn default() -> Self {
        Self {
            arrow: true,
            shape_annotate: true,
            marker: true,
            counter: true,
            text: true,
            sticker: true,
            emoji: true,
            mosaic: true,
            highlight: true,
            loupe: true,
            backdrop: true,
            aspect: true,
            pixel_snap: true,
            pin: true,
            ocr: true,
            scroll: true,
            optimize: true,
            external_count: 0,
        }
    }
}

impl EnabledToolbarTools {
    #[cfg(test)]
    #[must_use]
    pub const fn minimal() -> Self {
        Self {
            arrow: false,
            shape_annotate: false,
            marker: false,
            counter: false,
            text: false,
            sticker: false,
            emoji: false,
            mosaic: false,
            highlight: false,
            loupe: false,
            backdrop: false,
            aspect: false,
            pixel_snap: false,
            pin: false,
            ocr: false,
            scroll: false,
            optimize: false,
            external_count: 0,
        }
    }

    #[must_use]
    pub fn from_session(cfg: &RuntimeSessionConfig) -> Self {
        Self {
            arrow: cfg.arrow,
            shape_annotate: cfg.shape_annotate,
            marker: cfg.marker,
            counter: cfg.counter,
            text: cfg.text,
            sticker: cfg.sticker,
            emoji: cfg.emoji,
            mosaic: cfg.mosaic,
            highlight: cfg.highlight,
            loupe: cfg.loupe,
            backdrop: cfg.backdrop,
            aspect: cfg.aspect,
            pixel_snap: cfg.pixel_snap,
            pin: cfg.pin,
            ocr: cfg.ocr,
            scroll: cfg.scroll,
            optimize: cfg.optimize,
            external_count: cfg.external_actions.len(),
        }
    }

    #[must_use]
    pub const fn has_annotation_plugins(&self) -> bool {
        self.arrow
            || self.shape_annotate
            || self.marker
            || self.counter
            || self.text
            || self.sticker
            || self.emoji
            || self.mosaic
            || self.highlight
            || self.loupe
            || self.backdrop
    }
}

/// Toolbar 主按钮.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolbarButton {
    Select,
    Shape,
    PixelSnap,
    Arrow,
    ShapeAnnotate,
    Marker,
    Counter,
    Text,
    Sticker,
    Emoji,
    Mosaic,
    Highlight,
    Loupe,
    Backdrop,
    Aspect,
    Undo,
    Redo,
    Ocr,
    Scroll,
    Pin,
    Save,
    SaveOptimized,
    Cancel,
    Copy,
    External(usize),
}

/// Toolbar 点击命中结果.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolbarHit {
    Button(ToolbarButton),
    ShapeKind(usize),
    ShapeTextBox,
    ArrowStyleKind(ArrowStyle),
    ArrowColor(usize),
    ArrowWidth(usize),
    ArrowFreeWidth,
    ShapeBoxKind(AnnotateShapeKind),
    ShapeBoxFilled(bool),
    ShapeBoxWidth(usize),
    ShapeBoxFreeWidth,
    MarkerStyleMode(MarkerStyle),
    MarkerWidth(usize),
    MarkerFreeWidth,
    MarkerTextSnap,
    CounterDec,
    CounterInc,
    CounterValuePill,
    CounterSize(usize),
    TextStyleMode(TextStyle),
    TextFontSize(usize),
    TextFreeSize,
    ToolColor(usize),
    StickerCallout(StickerKind),
    StickerPointerToggle,
    EmojiPickerToggle,
    EmojiSize(usize),
    EmojiFreeSize,
    EmojiSearchBox,
    EmojiSearchClear,
    EmojiGroup(usize),
    EmojiPickerItem(usize),
    MosaicMode(MosaicMode),
    MosaicBlock(usize),
    MosaicFreeSize,
    HighlightRounded(bool),
    HighlightRadiusSlider,
    HighlightOutline,
    HighlightOutlineColor(usize),
    HighlightOutlineWidth(usize),
    HighlightOutlineFreeWidth,
    HighlightDimPreset(usize),
    LoupeDragToggle(LoupeDragMode),
    LoupeZoom(usize),
    LoupeFreeRadius,
    LoupeBorder(usize),
    LoupeFreeBorder,
    BackdropStyle(BackdropStyle),
    BackdropPadStep(i8),
    BackdropRadiusToggle,
    AspectWidthField,
    AspectHeightField,
    AspectSwap,
    AspectDropdownToggle,
    AspectPresetItem(AspectRatioPreset),
    Variant(ElementVariantHit),
    HoverSettings,
    PanelBackground,
}

/// 选中单个带衍生态标注元素时, 贴近该元素浮现的衍生/变种形态快捷切换按钮.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElementVariantHit {
    ArrowStyle(ArrowStyle),
    ShapeKind(AnnotateShapeKind),
    ShapeFilled(bool),
    StickerKind(StickerKind),
    StickerPointer,
    TextStyle(TextStyle),
    HighlightRounded(bool),
    HighlightRadiusStep(i8),
    HighlightOutline,
    HighlightOutlineColor(usize),
    HighlightOutlineWidth(usize),
    HighlightDim(usize),
    MarkerStyle(MarkerStyle),
    LoupeDrag(LoupeDragMode),
    LoupeZoom(usize),
    MosaicBlock(usize),
    CounterStep(i8),
    EmojiSwap,
}

/// 选中元素旁浮现的衍生/变种形态条物理像素布局.
#[derive(Debug, Clone)]
pub struct ElementVariantBarLayout {
    pub bar_rect: PhysicalRect,
    pub dividers_x: Vec<(i32, i32, i32)>,
    pub items: Vec<(HitBox, bool)>,
    pub counter_label: Option<String>,
    pub radius_label: Option<String>,
    pub emoji_glyph: Option<String>,
}

#[derive(Debug, Clone)]
pub struct HitBox {
    pub rect: PhysicalRect,
    pub hit: ToolbarHit,
}

#[derive(Debug, Clone, Default)]
pub struct EmojiPickerLayout {
    pub popover_rect: Option<PhysicalRect>,
    pub search_rect: Option<PhysicalRect>,
    pub search_clear_rect: Option<PhysicalRect>,
    pub scrollbar_track: Option<PhysicalRect>,
    pub scrollbar_thumb: Option<PhysicalRect>,
    pub active_group: usize,
    pub visible_emojis: Vec<&'static str>,
    pub boxes: Vec<HitBox>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct EmojiPickerLayoutParams<'a> {
    pub open: bool,
    pub group_idx: usize,
    pub scroll_row: usize,
    pub query: &'a str,
    /// 可选就近锚点 (例如选中 Emoji 旁浮现的衍生形态浮条位置); 为 `None` 时锚定到底部工具栏.
    pub anchor_rect: Option<PhysicalRect>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct AspectBarParams {
    pub menu_open: bool,
}

/// 浮动 Toolbar 及次级属性条的物理像素布局 (用于绘制与精确点击命中测试).
#[derive(Debug, Clone, Default)]
pub struct ToolbarLayout {
    pub main_rect: Option<PhysicalRect>,
    pub sub_rect: Option<PhysicalRect>,
    pub sub_placed_below: bool,
    pub anchor_center_x: i32,
    pub dividers_x: Vec<(i32, i32, i32)>,
    pub sub_dividers_x: Vec<(i32, i32, i32)>,
    pub boxes: Vec<HitBox>,
    pub emoji_picker: Option<EmojiPickerLayout>,
    pub aspect_bar_rect: Option<PhysicalRect>,
    pub aspect_dividers_x: Vec<(i32, i32, i32)>,
    pub aspect_menu_rect: Option<PhysicalRect>,
    pub aspect_sep_lines_y: Vec<i32>,
    pub variant_bar: Option<ElementVariantBarLayout>,
}

/// 悬停阶段角落 `⌘, 设置` 入口胶囊位置 (极简预设下默认隐藏; 圆角屏自动避让物理玻璃圆角与高亮描边).
#[must_use]
pub fn compute_hover_settings_rect(
    locale: Locale,
    mon_w: u32,
    mon_h: u32,
    scale: f64,
    display_corner_radius_pt: f32,
    show: bool,
) -> Option<PhysicalRect> {
    if !show || mon_w < 240 || mon_h < 180 {
        return None;
    }
    let s = scale.clamp(1.0, 3.0) as f32;
    let label = UiStrings::for_locale(locale).hover_settings_chip;
    let font_px = 11.0 * s;
    let (tw, th) = TextEngine::global().measure(label, font_px, false);
    let pad_x = 10.0 * s;
    let pad_y = 5.5 * s;
    let bw = (tw + pad_x * 2.0).ceil().max(48.0) as u32;
    let bh = (th + pad_y * 2.0).ceil().max(22.0) as u32;
    let (margin_x, margin_y) = if display_corner_radius_pt > 0.5 {
        (
            ((display_corner_radius_pt + 8.0) * s).max(16.0 * s).round() as i32,
            ((display_corner_radius_pt * 0.55 + 6.0) * s)
                .max(14.0 * s)
                .round() as i32,
        )
    } else {
        ((16.0 * s).round() as i32, (14.0 * s).round() as i32)
    };
    let mw = i32::try_from(mon_w).unwrap_or(0);
    let mh = i32::try_from(mon_h).unwrap_or(0);
    let x = (mw - i32::try_from(bw).unwrap_or(0) - margin_x).max(6);
    let y = (mh - i32::try_from(bh).unwrap_or(0) - margin_y).max(6);
    Some(PhysicalRect { x, y, w: bw, h: bh })
}

impl ToolbarLayout {
    /// 根据当前选区与已启用插件动态计算浮动 Toolbar 位置与全部按钮包围盒.
    #[cfg(test)]
    #[must_use]
    pub fn compute(
        selection: PhysicalRect,
        mon_w: u32,
        mon_h: u32,
        scale: f64,
        active_tool: Option<ActiveTool>,
        enabled: EnabledToolbarTools,
        locale: Locale,
    ) -> Self {
        Self::compute_with_extras(
            selection,
            mon_w,
            mon_h,
            scale,
            active_tool,
            enabled,
            locale,
            EmojiPickerLayoutParams::default(),
            AspectBarParams::default(),
            false,
        )
    }

    #[must_use]
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub fn compute_with_extras(
        selection: PhysicalRect,
        mon_w: u32,
        mon_h: u32,
        scale: f64,
        active_tool: Option<ActiveTool>,
        enabled: EnabledToolbarTools,
        _locale: Locale,
        picker: EmojiPickerLayoutParams<'_>,
        aspect: AspectBarParams,
        highlight_outline: bool,
    ) -> Self {
        if selection.w == 0 || selection.h == 0 || mon_w == 0 || mon_h == 0 {
            return Self::default();
        }
        let s = scale.clamp(1.0, 3.0);
        let px = |pt: f64| -> i32 { (pt * s).round() as i32 };
        let pu = |pt: f64| -> u32 { (pt * s).round().max(1.0) as u32 };

        let btn_w = px(32.0);
        let btn_h = px(30.0);
        let pad_x = px(8.0);
        let pad_y = px(6.0);
        let gap = px(4.0);
        let sep_gap = px(13.0);
        let margin = px(10.0);

        let mut g1 = Vec::with_capacity(14);
        if enabled.arrow {
            g1.push(ToolbarButton::Arrow);
        }
        if enabled.shape_annotate {
            g1.push(ToolbarButton::ShapeAnnotate);
        }
        if enabled.marker {
            g1.push(ToolbarButton::Marker);
        }
        if enabled.counter {
            g1.push(ToolbarButton::Counter);
        }
        if enabled.text {
            g1.push(ToolbarButton::Text);
        }
        if enabled.sticker {
            g1.push(ToolbarButton::Sticker);
        }
        if enabled.emoji {
            g1.push(ToolbarButton::Emoji);
        }
        if enabled.mosaic {
            g1.push(ToolbarButton::Mosaic);
        }
        if enabled.highlight {
            g1.push(ToolbarButton::Highlight);
        }
        if enabled.loupe {
            g1.push(ToolbarButton::Loupe);
        }
        if enabled.backdrop {
            g1.push(ToolbarButton::Backdrop);
        }
        if enabled.aspect {
            g1.push(ToolbarButton::Aspect);
        }
        if enabled.has_annotation_plugins() {
            g1.push(ToolbarButton::Select);
            g1.push(ToolbarButton::Shape);
        }
        if enabled.pixel_snap {
            g1.push(ToolbarButton::PixelSnap);
        }

        let mut g2 = Vec::with_capacity(2);
        if !g1.is_empty() {
            g2.push(ToolbarButton::Undo);
            g2.push(ToolbarButton::Redo);
        }

        let mut g3 = Vec::with_capacity(7 + enabled.external_count);
        if enabled.ocr {
            g3.push(ToolbarButton::Ocr);
        }
        if enabled.scroll {
            g3.push(ToolbarButton::Scroll);
        }
        if enabled.pin {
            g3.push(ToolbarButton::Pin);
        }
        for ext_idx in 0..enabled.external_count {
            g3.push(ToolbarButton::External(ext_idx));
        }
        g3.push(ToolbarButton::Save);
        if enabled.optimize {
            g3.push(ToolbarButton::SaveOptimized);
        }
        g3.push(ToolbarButton::Cancel);
        g3.push(ToolbarButton::Copy);

        let mut groups: Vec<&[ToolbarButton]> = Vec::with_capacity(3);
        if !g1.is_empty() {
            groups.push(&g1);
        }
        if !g2.is_empty() {
            groups.push(&g2);
        }
        groups.push(&g3);

        let total_btns: i32 = groups.iter().map(|g| g.len() as i32).sum();
        let intra_gaps: i32 = groups.iter().map(|g| (g.len() as i32 - 1).max(0)).sum();
        let num_divs: i32 = (groups.len() as i32 - 1).max(0);
        let main_w = pad_x * 2 + total_btns * btn_w + intra_gaps * gap + num_divs * sep_gap;
        let main_h = pad_y * 2 + btn_h;

        let sub_visible = match active_tool {
            Some(ActiveTool::Arrow) => enabled.arrow,
            Some(ActiveTool::ShapeAnnotate) => enabled.shape_annotate,
            Some(ActiveTool::Marker) => enabled.marker,
            Some(ActiveTool::Counter) => enabled.counter,
            Some(ActiveTool::Text) => enabled.text,
            Some(ActiveTool::Sticker) => enabled.sticker,
            Some(ActiveTool::Emoji) => enabled.emoji,
            Some(ActiveTool::Mosaic) => enabled.mosaic,
            Some(ActiveTool::Highlight) => enabled.highlight,
            Some(ActiveTool::Loupe) => enabled.loupe,
            Some(ActiveTool::Backdrop) => enabled.backdrop,
            Some(ActiveTool::Aspect) => enabled.aspect,
            Some(ActiveTool::Shape) => true,
            Some(ActiveTool::Select) | None => false,
        };
        let sub_h = if sub_visible { px(34.0) } else { 0 };
        let sub_gap = if sub_visible { px(8.0) } else { 0 };
        let total_h = main_h + sub_gap + sub_h;

        let sel_right = selection.x + i32::try_from(selection.w).unwrap_or(0);
        let sel_bottom = selection.y + i32::try_from(selection.h).unwrap_or(0);
        let mon_wi = i32::try_from(mon_w).unwrap_or(i32::MAX);
        let mon_hi = i32::try_from(mon_h).unwrap_or(i32::MAX);

        let mut main_x = sel_right - main_w;
        if main_x < margin {
            main_x = selection.x;
        }
        main_x = main_x.clamp(margin, (mon_wi - main_w - margin).max(margin));

        let below_y = sel_bottom + margin;
        let above_y = selection.y - margin - total_h;
        let inside_bottom_y = sel_bottom - margin - total_h;

        let (main_y, sub_placed_below) = if below_y + total_h <= mon_hi - margin {
            (below_y, true)
        } else if above_y >= margin {
            (above_y + sub_h + sub_gap, false)
        } else {
            let clamped = inside_bottom_y.clamp(margin, (mon_hi - total_h - margin).max(margin));
            (clamped, true)
        };

        let main_rect = PhysicalRect {
            x: main_x,
            y: main_y,
            w: u32::try_from(main_w).unwrap_or(1),
            h: u32::try_from(main_h).unwrap_or(1),
        };

        let mut boxes = Vec::new();
        let mut dividers_x = Vec::new();
        let mut cursor_x = main_x + pad_x;
        let mut arrow_center_x = main_x + main_w / 4;
        let mut shape_ann_center_x = main_x + main_w / 4;
        let mut marker_center_x = main_x + main_w / 3;
        let mut counter_center_x = main_x + main_w / 3;
        let mut text_center_x = main_x + main_w / 3;
        let mut sticker_center_x = main_x + main_w / 3;
        let mut emoji_center_x = main_x + main_w / 2;
        let mut mosaic_center_x = main_x + main_w / 4;
        let mut highlight_center_x = main_x + main_w / 3;
        let mut loupe_center_x = main_x + main_w / 2;
        let mut backdrop_center_x = main_x + main_w / 2;
        let mut aspect_center_x = main_x + main_w / 2;
        let mut shape_center_x = main_x + main_w / 2;

        for (g_idx, grp) in groups.iter().enumerate() {
            for (b_idx, btn) in grp.iter().enumerate() {
                let bx = cursor_x;
                let by = main_y + pad_y;
                let bw = pu(32.0);
                let bh = pu(30.0);
                match *btn {
                    ToolbarButton::Arrow => arrow_center_x = bx + (bw as i32) / 2,
                    ToolbarButton::ShapeAnnotate => shape_ann_center_x = bx + (bw as i32) / 2,
                    ToolbarButton::Marker => marker_center_x = bx + (bw as i32) / 2,
                    ToolbarButton::Counter => counter_center_x = bx + (bw as i32) / 2,
                    ToolbarButton::Text => text_center_x = bx + (bw as i32) / 2,
                    ToolbarButton::Sticker => sticker_center_x = bx + (bw as i32) / 2,
                    ToolbarButton::Emoji => emoji_center_x = bx + (bw as i32) / 2,
                    ToolbarButton::Mosaic => mosaic_center_x = bx + (bw as i32) / 2,
                    ToolbarButton::Highlight => highlight_center_x = bx + (bw as i32) / 2,
                    ToolbarButton::Loupe => loupe_center_x = bx + (bw as i32) / 2,
                    ToolbarButton::Backdrop => backdrop_center_x = bx + (bw as i32) / 2,
                    ToolbarButton::Aspect => aspect_center_x = bx + (bw as i32) / 2,
                    ToolbarButton::Shape => shape_center_x = bx + (bw as i32) / 2,
                    _ => {}
                }
                boxes.push(HitBox {
                    rect: PhysicalRect {
                        x: bx,
                        y: by,
                        w: bw,
                        h: bh,
                    },
                    hit: ToolbarHit::Button(*btn),
                });
                cursor_x += btn_w;
                if b_idx + 1 < grp.len() {
                    cursor_x += gap;
                }
            }
            if g_idx + 1 < groups.len() {
                let div_x = cursor_x + sep_gap / 2;
                dividers_x.push((div_x, main_y + px(10.0), main_y + main_h - px(10.0)));
                cursor_x += sep_gap;
            }
        }

        let anchor_center_x = match active_tool {
            Some(ActiveTool::ShapeAnnotate) => shape_ann_center_x,
            Some(ActiveTool::Marker) => marker_center_x,
            Some(ActiveTool::Counter) => counter_center_x,
            Some(ActiveTool::Text) => text_center_x,
            Some(ActiveTool::Sticker) => sticker_center_x,
            Some(ActiveTool::Emoji) => emoji_center_x,
            Some(ActiveTool::Mosaic) => mosaic_center_x,
            Some(ActiveTool::Highlight) => highlight_center_x,
            Some(ActiveTool::Loupe) => loupe_center_x,
            Some(ActiveTool::Backdrop) => backdrop_center_x,
            Some(ActiveTool::Aspect) => aspect_center_x,
            Some(ActiveTool::Shape) => shape_center_x,
            _ => arrow_center_x,
        };

        let sub_y = if sub_placed_below {
            main_y + main_h + sub_gap
        } else {
            main_y - sub_gap - sub_h
        };

        let mut sub_dividers_x: Vec<(i32, i32, i32)> = Vec::new();
        let sw_size = px(20.0);
        let swatches_total_w =
            (ARROW_PALETTE.len() as i32) * sw_size + ((ARROW_PALETTE.len() as i32) - 1) * gap;
        let push_swatches =
            |boxes: &mut Vec<HitBox>, sx: &mut i32, sy: i32, as_tool_color: bool| {
                for i in 0..ARROW_PALETTE.len() {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: *sx,
                            y: sy,
                            w: u32::try_from(sw_size).unwrap_or(1),
                            h: u32::try_from(sw_size).unwrap_or(1),
                        },
                        hit: if as_tool_color {
                            ToolbarHit::ToolColor(i)
                        } else {
                            ToolbarHit::ArrowColor(i)
                        },
                    });
                    *sx += sw_size;
                    if i + 1 < ARROW_PALETTE.len() {
                        *sx += gap;
                    }
                }
            };

        let sub_rect = match active_tool {
            Some(ActiveTool::Arrow) if enabled.arrow => {
                let icon_pill_w = px(26.0);
                let styles = [ArrowStyle::Single, ArrowStyle::Double, ArrowStyle::Line];
                let style_sum = (styles.len() as i32) * icon_pill_w;
                let w_pill = px(24.0);
                let free_w = px(52.0);
                let pill_h = px(22.0);
                let sub_w = pad_x * 2
                    + style_sum
                    + (styles.len() as i32 - 1) * gap
                    + sep_gap
                    + swatches_total_w
                    + sep_gap
                    + (ARROW_WIDTHS.len() as i32) * w_pill
                    + (ARROW_WIDTHS.len() as i32) * gap
                    + free_w;
                let ideal_x = anchor_center_x - sub_w / 4;
                let sub_x = ideal_x.clamp(margin, (mon_wi - sub_w - margin).max(margin));
                let mut sx = sub_x + pad_x;
                let py = sub_y + (sub_h - pill_h) / 2;
                for (i, &st) in styles.iter().enumerate() {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: py,
                            w: u32::try_from(icon_pill_w).unwrap_or(1),
                            h: u32::try_from(pill_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::ArrowStyleKind(st),
                    });
                    sx += icon_pill_w;
                    if i + 1 < styles.len() {
                        sx += gap;
                    }
                }
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                let sy = sub_y + (sub_h - sw_size) / 2;
                push_swatches(&mut boxes, &mut sx, sy, false);
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                for i in 0..ARROW_WIDTHS.len() {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: py,
                            w: u32::try_from(w_pill).unwrap_or(1),
                            h: u32::try_from(pill_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::ArrowWidth(i),
                    });
                    sx += w_pill + gap;
                }
                boxes.push(HitBox {
                    rect: PhysicalRect {
                        x: sx,
                        y: py,
                        w: u32::try_from(free_w).unwrap_or(1),
                        h: u32::try_from(pill_h).unwrap_or(1),
                    },
                    hit: ToolbarHit::ArrowFreeWidth,
                });
                Some(PhysicalRect {
                    x: sub_x,
                    y: sub_y,
                    w: u32::try_from(sub_w).unwrap_or(1),
                    h: u32::try_from(sub_h).unwrap_or(1),
                })
            }
            Some(ActiveTool::ShapeAnnotate) if enabled.shape_annotate => {
                let kind_w = px(26.0);
                let fill_w = px(24.0);
                let w_pill = px(24.0);
                let free_w = px(52.0);
                let pill_h = px(22.0);
                let sub_w = pad_x * 2
                    + kind_w * 2
                    + gap
                    + sep_gap
                    + fill_w * 2
                    + gap
                    + sep_gap
                    + swatches_total_w
                    + sep_gap
                    + (ARROW_WIDTHS.len() as i32) * w_pill
                    + (ARROW_WIDTHS.len() as i32) * gap
                    + free_w;
                let ideal_x = anchor_center_x - sub_w / 4;
                let sub_x = ideal_x.clamp(margin, (mon_wi - sub_w - margin).max(margin));
                let mut sx = sub_x + pad_x;
                let py = sub_y + (sub_h - pill_h) / 2;
                for (i, kind) in [AnnotateShapeKind::Rect, AnnotateShapeKind::Ellipse]
                    .iter()
                    .enumerate()
                {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: py,
                            w: u32::try_from(kind_w).unwrap_or(1),
                            h: u32::try_from(pill_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::ShapeBoxKind(*kind),
                    });
                    sx += kind_w;
                    if i == 0 {
                        sx += gap;
                    }
                }
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                for (i, filled) in [false, true].iter().enumerate() {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: py,
                            w: u32::try_from(fill_w).unwrap_or(1),
                            h: u32::try_from(pill_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::ShapeBoxFilled(*filled),
                    });
                    sx += fill_w;
                    if i == 0 {
                        sx += gap;
                    }
                }
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                let sy = sub_y + (sub_h - sw_size) / 2;
                push_swatches(&mut boxes, &mut sx, sy, true);
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                for i in 0..ARROW_WIDTHS.len() {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: py,
                            w: u32::try_from(w_pill).unwrap_or(1),
                            h: u32::try_from(pill_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::ShapeBoxWidth(i),
                    });
                    sx += w_pill + gap;
                }
                boxes.push(HitBox {
                    rect: PhysicalRect {
                        x: sx,
                        y: py,
                        w: u32::try_from(free_w).unwrap_or(1),
                        h: u32::try_from(pill_h).unwrap_or(1),
                    },
                    hit: ToolbarHit::ShapeBoxFreeWidth,
                });
                Some(PhysicalRect {
                    x: sub_x,
                    y: sub_y,
                    w: u32::try_from(sub_w).unwrap_or(1),
                    h: u32::try_from(sub_h).unwrap_or(1),
                })
            }
            Some(ActiveTool::Marker) if enabled.marker => {
                let style_pill = px(26.0);
                let w_pill = px(24.0);
                let free_w = px(52.0);
                let snap_w = px(28.0);
                let pill_h = px(22.0);
                let styles = MarkerStyle::ALL;
                let sub_w = pad_x * 2
                    + (styles.len() as i32) * style_pill
                    + ((styles.len() as i32) - 1) * gap
                    + sep_gap
                    + swatches_total_w
                    + sep_gap
                    + (MARKER_WIDTHS.len() as i32) * w_pill
                    + (MARKER_WIDTHS.len() as i32) * gap
                    + free_w
                    + sep_gap
                    + snap_w;
                let ideal_x = anchor_center_x - sub_w / 3;
                let sub_x = ideal_x.clamp(margin, (mon_wi - sub_w - margin).max(margin));
                let mut sx = sub_x + pad_x;
                let py = sub_y + (sub_h - pill_h) / 2;
                for (i, &st) in styles.iter().enumerate() {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: py,
                            w: u32::try_from(style_pill).unwrap_or(1),
                            h: u32::try_from(pill_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::MarkerStyleMode(st),
                    });
                    sx += style_pill;
                    if i + 1 < styles.len() {
                        sx += gap;
                    }
                }
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                let sy = sub_y + (sub_h - sw_size) / 2;
                push_swatches(&mut boxes, &mut sx, sy, true);
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                for i in 0..MARKER_WIDTHS.len() {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: py,
                            w: u32::try_from(w_pill).unwrap_or(1),
                            h: u32::try_from(pill_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::MarkerWidth(i),
                    });
                    sx += w_pill + gap;
                }
                boxes.push(HitBox {
                    rect: PhysicalRect {
                        x: sx,
                        y: py,
                        w: u32::try_from(free_w).unwrap_or(1),
                        h: u32::try_from(pill_h).unwrap_or(1),
                    },
                    hit: ToolbarHit::MarkerFreeWidth,
                });
                sx += free_w;
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                boxes.push(HitBox {
                    rect: PhysicalRect {
                        x: sx,
                        y: py,
                        w: u32::try_from(snap_w).unwrap_or(1),
                        h: u32::try_from(pill_h).unwrap_or(1),
                    },
                    hit: ToolbarHit::MarkerTextSnap,
                });
                Some(PhysicalRect {
                    x: sub_x,
                    y: sub_y,
                    w: u32::try_from(sub_w).unwrap_or(1),
                    h: u32::try_from(sub_h).unwrap_or(1),
                })
            }
            Some(ActiveTool::Counter) if enabled.counter => {
                let pm_w = px(22.0);
                let num_w = px(34.0);
                let sz_w = px(24.0);
                let pill_h = px(22.0);
                let sub_w = pad_x * 2
                    + pm_w * 2
                    + num_w
                    + gap * 2
                    + sep_gap
                    + swatches_total_w
                    + sep_gap
                    + (COUNTER_SIZES.len() as i32) * sz_w
                    + ((COUNTER_SIZES.len() as i32) - 1) * gap;
                let ideal_x = anchor_center_x - sub_w / 3;
                let sub_x = ideal_x.clamp(margin, (mon_wi - sub_w - margin).max(margin));
                let mut sx = sub_x + pad_x;
                let py = sub_y + (sub_h - pill_h) / 2;
                boxes.push(HitBox {
                    rect: PhysicalRect {
                        x: sx,
                        y: py,
                        w: u32::try_from(pm_w).unwrap_or(1),
                        h: u32::try_from(pill_h).unwrap_or(1),
                    },
                    hit: ToolbarHit::CounterDec,
                });
                sx += pm_w + gap;
                boxes.push(HitBox {
                    rect: PhysicalRect {
                        x: sx,
                        y: py,
                        w: u32::try_from(num_w).unwrap_or(1),
                        h: u32::try_from(pill_h).unwrap_or(1),
                    },
                    hit: ToolbarHit::CounterValuePill,
                });
                sx += num_w + gap;
                boxes.push(HitBox {
                    rect: PhysicalRect {
                        x: sx,
                        y: py,
                        w: u32::try_from(pm_w).unwrap_or(1),
                        h: u32::try_from(pill_h).unwrap_or(1),
                    },
                    hit: ToolbarHit::CounterInc,
                });
                sx += pm_w;
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                let sy = sub_y + (sub_h - sw_size) / 2;
                push_swatches(&mut boxes, &mut sx, sy, true);
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                for i in 0..COUNTER_SIZES.len() {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: py,
                            w: u32::try_from(sz_w).unwrap_or(1),
                            h: u32::try_from(pill_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::CounterSize(i),
                    });
                    sx += sz_w;
                    if i + 1 < COUNTER_SIZES.len() {
                        sx += gap;
                    }
                }
                Some(PhysicalRect {
                    x: sub_x,
                    y: sub_y,
                    w: u32::try_from(sub_w).unwrap_or(1),
                    h: u32::try_from(sub_h).unwrap_or(1),
                })
            }
            Some(ActiveTool::Text) if enabled.text => {
                let mode_pill = px(26.0);
                let sz_pill = px(26.0);
                let free_w = px(52.0);
                let pill_h = px(22.0);
                let styles = TextStyle::ALL;
                let sub_w = pad_x * 2
                    + (styles.len() as i32) * mode_pill
                    + ((styles.len() as i32) - 1) * gap
                    + sep_gap
                    + swatches_total_w
                    + sep_gap
                    + (TEXT_FONT_SIZES.len() as i32) * sz_pill
                    + (TEXT_FONT_SIZES.len() as i32) * gap
                    + free_w;
                let ideal_x = anchor_center_x - sub_w / 3;
                let sub_x = ideal_x.clamp(margin, (mon_wi - sub_w - margin).max(margin));
                let mut sx = sub_x + pad_x;
                let py = sub_y + (sub_h - pill_h) / 2;
                for (i, &st) in styles.iter().enumerate() {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: py,
                            w: u32::try_from(mode_pill).unwrap_or(1),
                            h: u32::try_from(pill_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::TextStyleMode(st),
                    });
                    sx += mode_pill;
                    if i + 1 < styles.len() {
                        sx += gap;
                    }
                }
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                let sy = sub_y + (sub_h - sw_size) / 2;
                push_swatches(&mut boxes, &mut sx, sy, true);
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                for i in 0..TEXT_FONT_SIZES.len() {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: py,
                            w: u32::try_from(sz_pill).unwrap_or(1),
                            h: u32::try_from(pill_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::TextFontSize(i),
                    });
                    sx += sz_pill + gap;
                }
                boxes.push(HitBox {
                    rect: PhysicalRect {
                        x: sx,
                        y: py,
                        w: u32::try_from(free_w).unwrap_or(1),
                        h: u32::try_from(pill_h).unwrap_or(1),
                    },
                    hit: ToolbarHit::TextFreeSize,
                });
                Some(PhysicalRect {
                    x: sub_x,
                    y: sub_y,
                    w: u32::try_from(sub_w).unwrap_or(1),
                    h: u32::try_from(sub_h).unwrap_or(1),
                })
            }
            Some(ActiveTool::Sticker) if enabled.sticker => {
                let badge_w = px(26.0);
                let ptr_w = px(26.0);
                let pill_h = px(22.0);
                let badge_total = (StickerKind::ALL.len() as i32) * badge_w
                    + ((StickerKind::ALL.len() as i32) - 1) * gap;
                let sub_w = pad_x * 2 + badge_total + sep_gap + ptr_w + sep_gap + swatches_total_w;
                let ideal_x = anchor_center_x - sub_w / 3;
                let sub_x = ideal_x.clamp(margin, (mon_wi - sub_w - margin).max(margin));
                let mut sx = sub_x + pad_x;
                let py = sub_y + (sub_h - pill_h) / 2;
                for (i, &kind) in StickerKind::ALL.iter().enumerate() {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: py,
                            w: u32::try_from(badge_w).unwrap_or(1),
                            h: u32::try_from(pill_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::StickerCallout(kind),
                    });
                    sx += badge_w;
                    if i + 1 < StickerKind::ALL.len() {
                        sx += gap;
                    }
                }
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                boxes.push(HitBox {
                    rect: PhysicalRect {
                        x: sx,
                        y: py,
                        w: u32::try_from(ptr_w).unwrap_or(1),
                        h: u32::try_from(pill_h).unwrap_or(1),
                    },
                    hit: ToolbarHit::StickerPointerToggle,
                });
                sx += ptr_w;
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                let sy = sub_y + (sub_h - sw_size) / 2;
                push_swatches(&mut boxes, &mut sx, sy, true);
                Some(PhysicalRect {
                    x: sub_x,
                    y: sub_y,
                    w: u32::try_from(sub_w).unwrap_or(1),
                    h: u32::try_from(sub_h).unwrap_or(1),
                })
            }
            Some(ActiveTool::Emoji) if enabled.emoji => {
                let toggle_w = px(38.0);
                let sz_pill = px(24.0);
                let free_w = px(50.0);
                let pill_h = px(22.0);
                let sub_w = pad_x * 2
                    + toggle_w
                    + sep_gap
                    + (EMOJI_SIZES.len() as i32) * sz_pill
                    + (EMOJI_SIZES.len() as i32) * gap
                    + free_w;
                let ideal_x = anchor_center_x - sub_w / 3;
                let sub_x = ideal_x.clamp(margin, (mon_wi - sub_w - margin).max(margin));
                let mut sx = sub_x + pad_x;
                let py = sub_y + (sub_h - pill_h) / 2;
                boxes.push(HitBox {
                    rect: PhysicalRect {
                        x: sx,
                        y: py,
                        w: u32::try_from(toggle_w).unwrap_or(1),
                        h: u32::try_from(pill_h).unwrap_or(1),
                    },
                    hit: ToolbarHit::EmojiPickerToggle,
                });
                sx += toggle_w;
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                for i in 0..EMOJI_SIZES.len() {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: py,
                            w: u32::try_from(sz_pill).unwrap_or(1),
                            h: u32::try_from(pill_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::EmojiSize(i),
                    });
                    sx += sz_pill + gap;
                }
                boxes.push(HitBox {
                    rect: PhysicalRect {
                        x: sx,
                        y: py,
                        w: u32::try_from(free_w).unwrap_or(1),
                        h: u32::try_from(pill_h).unwrap_or(1),
                    },
                    hit: ToolbarHit::EmojiFreeSize,
                });
                Some(PhysicalRect {
                    x: sub_x,
                    y: sub_y,
                    w: u32::try_from(sub_w).unwrap_or(1),
                    h: u32::try_from(sub_h).unwrap_or(1),
                })
            }
            Some(ActiveTool::Mosaic) if enabled.mosaic => {
                let mode_w = px(28.0);
                let sz_w = px(26.0);
                let free_w = px(56.0);
                let pill_h = px(22.0);
                let sub_w = pad_x * 2
                    + mode_w * 2
                    + gap
                    + sep_gap
                    + (MOSAIC_BLOCK_SIZES.len() as i32) * sz_w
                    + (MOSAIC_BLOCK_SIZES.len() as i32) * gap
                    + free_w;
                let ideal_x = anchor_center_x - sub_w / 3;
                let sub_x = ideal_x.clamp(margin, (mon_wi - sub_w - margin).max(margin));
                let mut sx = sub_x + pad_x;
                let sy = sub_y + (sub_h - pill_h) / 2;
                for (i, m) in [MosaicMode::Rect, MosaicMode::Brush].iter().enumerate() {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: sy,
                            w: u32::try_from(mode_w).unwrap_or(1),
                            h: u32::try_from(pill_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::MosaicMode(*m),
                    });
                    sx += mode_w;
                    if i == 0 {
                        sx += gap;
                    }
                }
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                for i in 0..MOSAIC_BLOCK_SIZES.len() {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: sy,
                            w: u32::try_from(sz_w).unwrap_or(1),
                            h: u32::try_from(pill_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::MosaicBlock(i),
                    });
                    sx += sz_w + gap;
                }
                boxes.push(HitBox {
                    rect: PhysicalRect {
                        x: sx,
                        y: sy,
                        w: u32::try_from(free_w).unwrap_or(1),
                        h: u32::try_from(pill_h).unwrap_or(1),
                    },
                    hit: ToolbarHit::MosaicFreeSize,
                });
                Some(PhysicalRect {
                    x: sub_x,
                    y: sub_y,
                    w: u32::try_from(sub_w).unwrap_or(1),
                    h: u32::try_from(sub_h).unwrap_or(1),
                })
            }
            Some(ActiveTool::Loupe) if enabled.loupe => {
                let drag_w = px(28.0);
                let zoom_w = px(38.0);
                let border_pill_w = px(24.0);
                let border_free_w = px(48.0);
                let free_w = px(52.0);
                let pill_h = px(22.0);
                let sub_w = pad_x * 2
                    + drag_w * 2
                    + gap
                    + sep_gap
                    + (LOUPE_ZOOMS.len() as i32) * zoom_w
                    + ((LOUPE_ZOOMS.len() as i32) - 1) * gap
                    + sep_gap
                    + (LOUPE_BORDER_WIDTHS.len() as i32) * border_pill_w
                    + (LOUPE_BORDER_WIDTHS.len() as i32) * gap
                    + border_free_w
                    + sep_gap
                    + free_w;
                let ideal_x = anchor_center_x - sub_w / 2;
                let sub_x = ideal_x.clamp(margin, (mon_wi - sub_w - margin).max(margin));
                let mut sx = sub_x + pad_x;
                let sy = sub_y + (sub_h - pill_h) / 2;
                for (i, mode) in [LoupeDragMode::Lens, LoupeDragMode::Content]
                    .iter()
                    .enumerate()
                {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: sy,
                            w: u32::try_from(drag_w).unwrap_or(1),
                            h: u32::try_from(pill_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::LoupeDragToggle(*mode),
                    });
                    sx += drag_w;
                    if i == 0 {
                        sx += gap;
                    }
                }
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                for i in 0..LOUPE_ZOOMS.len() {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: sy,
                            w: u32::try_from(zoom_w).unwrap_or(1),
                            h: u32::try_from(pill_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::LoupeZoom(i),
                    });
                    sx += zoom_w;
                    if i + 1 < LOUPE_ZOOMS.len() {
                        sx += gap;
                    }
                }
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                for i in 0..LOUPE_BORDER_WIDTHS.len() {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: sy,
                            w: u32::try_from(border_pill_w).unwrap_or(1),
                            h: u32::try_from(pill_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::LoupeBorder(i),
                    });
                    sx += border_pill_w + gap;
                }
                boxes.push(HitBox {
                    rect: PhysicalRect {
                        x: sx,
                        y: sy,
                        w: u32::try_from(border_free_w).unwrap_or(1),
                        h: u32::try_from(pill_h).unwrap_or(1),
                    },
                    hit: ToolbarHit::LoupeFreeBorder,
                });
                sx += border_free_w;
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                boxes.push(HitBox {
                    rect: PhysicalRect {
                        x: sx,
                        y: sy,
                        w: u32::try_from(free_w).unwrap_or(1),
                        h: u32::try_from(pill_h).unwrap_or(1),
                    },
                    hit: ToolbarHit::LoupeFreeRadius,
                });
                Some(PhysicalRect {
                    x: sub_x,
                    y: sub_y,
                    w: u32::try_from(sub_w).unwrap_or(1),
                    h: u32::try_from(sub_h).unwrap_or(1),
                })
            }
            Some(ActiveTool::Highlight) if enabled.highlight => {
                let pill_w = px(26.0);
                let slider_w = px(78.0);
                let pill_h = px(22.0);
                let ow_pill = px(22.0);
                let ow_free_w = px(44.0);
                let outline_sw_n = HIGHLIGHT_OUTLINE_PALETTE.len() as i32;
                let outline_sw_w = outline_sw_n * sw_size + (outline_sw_n - 1) * px(3.0);
                let outline_extra = if highlight_outline {
                    sep_gap
                        + outline_sw_w
                        + sep_gap
                        + (HIGHLIGHT_OUTLINE_WIDTHS.len() as i32) * ow_pill
                        + (HIGHLIGHT_OUTLINE_WIDTHS.len() as i32) * gap
                        + ow_free_w
                } else {
                    0
                };
                let sub_w = pad_x * 2 + pill_w * 6 + slider_w + gap * 5 + sep_gap + outline_extra;
                let ideal_x = anchor_center_x - sub_w / 2;
                let sub_x = ideal_x.clamp(margin, (mon_wi - sub_w - margin).max(margin));
                let mut sx = sub_x + pad_x;
                let sy = sub_y + (sub_h - pill_h) / 2;
                for rounded in [true, false] {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: sy,
                            w: u32::try_from(pill_w).unwrap_or(1),
                            h: u32::try_from(pill_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::HighlightRounded(rounded),
                    });
                    sx += pill_w + gap;
                }
                boxes.push(HitBox {
                    rect: PhysicalRect {
                        x: sx,
                        y: sy,
                        w: u32::try_from(slider_w).unwrap_or(1),
                        h: u32::try_from(pill_h).unwrap_or(1),
                    },
                    hit: ToolbarHit::HighlightRadiusSlider,
                });
                sx += slider_w + gap;
                boxes.push(HitBox {
                    rect: PhysicalRect {
                        x: sx,
                        y: sy,
                        w: u32::try_from(pill_w).unwrap_or(1),
                        h: u32::try_from(pill_h).unwrap_or(1),
                    },
                    hit: ToolbarHit::HighlightOutline,
                });
                sx += pill_w;
                if highlight_outline {
                    sub_dividers_x.push((
                        sx + sep_gap / 2,
                        sub_y + px(8.0),
                        sub_y + sub_h - px(8.0),
                    ));
                    sx += sep_gap;
                    let sw_y = sub_y + (sub_h - sw_size) / 2;
                    for i in 0..HIGHLIGHT_OUTLINE_PALETTE.len() {
                        boxes.push(HitBox {
                            rect: PhysicalRect {
                                x: sx,
                                y: sw_y,
                                w: u32::try_from(sw_size).unwrap_or(1),
                                h: u32::try_from(sw_size).unwrap_or(1),
                            },
                            hit: ToolbarHit::HighlightOutlineColor(i),
                        });
                        sx += sw_size;
                        if i + 1 < HIGHLIGHT_OUTLINE_PALETTE.len() {
                            sx += px(3.0);
                        }
                    }
                    sub_dividers_x.push((
                        sx + sep_gap / 2,
                        sub_y + px(8.0),
                        sub_y + sub_h - px(8.0),
                    ));
                    sx += sep_gap;
                    for i in 0..HIGHLIGHT_OUTLINE_WIDTHS.len() {
                        boxes.push(HitBox {
                            rect: PhysicalRect {
                                x: sx,
                                y: sy,
                                w: u32::try_from(ow_pill).unwrap_or(1),
                                h: u32::try_from(pill_h).unwrap_or(1),
                            },
                            hit: ToolbarHit::HighlightOutlineWidth(i),
                        });
                        sx += ow_pill + gap;
                    }
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: sy,
                            w: u32::try_from(ow_free_w).unwrap_or(1),
                            h: u32::try_from(pill_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::HighlightOutlineFreeWidth,
                    });
                    sx += ow_free_w;
                }
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                for i in 0..HIGHLIGHT_DIM_PRESETS.len() {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: sy,
                            w: u32::try_from(pill_w).unwrap_or(1),
                            h: u32::try_from(pill_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::HighlightDimPreset(i),
                    });
                    sx += pill_w;
                    if i + 1 < HIGHLIGHT_DIM_PRESETS.len() {
                        sx += gap;
                    }
                }
                Some(PhysicalRect {
                    x: sub_x,
                    y: sub_y,
                    w: u32::try_from(sub_w).unwrap_or(1),
                    h: u32::try_from(sub_h).unwrap_or(1),
                })
            }
            Some(ActiveTool::Shape) => {
                let kind_w = px(26.0);
                let text_box_w = px(88.0);
                let pill_h = px(22.0);
                let sub_w = pad_x * 2 + kind_w * 6 + gap * 5 + sep_gap + text_box_w;
                let ideal_x = anchor_center_x - (sub_w * 3 / 4);
                let sub_x = ideal_x.clamp(margin, (mon_wi - sub_w - margin).max(margin));
                let mut sx = sub_x + pad_x;
                let sy = sub_y + (sub_h - pill_h) / 2;
                for i in 0..6 {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: sy,
                            w: u32::try_from(kind_w).unwrap_or(1),
                            h: u32::try_from(pill_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::ShapeKind(i),
                    });
                    sx += kind_w;
                    if i < 5 {
                        sx += gap;
                    }
                }
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                boxes.push(HitBox {
                    rect: PhysicalRect {
                        x: sx,
                        y: sy,
                        w: u32::try_from(text_box_w).unwrap_or(1),
                        h: u32::try_from(pill_h).unwrap_or(1),
                    },
                    hit: ToolbarHit::ShapeTextBox,
                });
                Some(PhysicalRect {
                    x: sub_x,
                    y: sub_y,
                    w: u32::try_from(sub_w).unwrap_or(1),
                    h: u32::try_from(sub_h).unwrap_or(1),
                })
            }
            Some(ActiveTool::Backdrop) if enabled.backdrop => {
                let chip_w = sw_size;
                let step_w = px(24.0);
                let rad_w = px(26.0);
                let pill_h = px(22.0);
                let n_chips = BackdropStyle::ALL.len() as i32;
                let sub_w = pad_x * 2
                    + n_chips * chip_w
                    + (n_chips - 1) * gap
                    + sep_gap
                    + step_w * 2
                    + gap
                    + sep_gap
                    + rad_w;
                let ideal_x = anchor_center_x - sub_w / 2;
                let sub_x = ideal_x.clamp(margin, (mon_wi - sub_w - margin).max(margin));
                let mut sx = sub_x + pad_x;
                let sy = sub_y + (sub_h - chip_w) / 2;
                for (i, &st) in BackdropStyle::ALL.iter().enumerate() {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: sy,
                            w: u32::try_from(chip_w).unwrap_or(1),
                            h: u32::try_from(chip_w).unwrap_or(1),
                        },
                        hit: ToolbarHit::BackdropStyle(st),
                    });
                    sx += chip_w;
                    if i + 1 < BackdropStyle::ALL.len() {
                        sx += gap;
                    }
                }
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                let py = sub_y + (sub_h - pill_h) / 2;
                for (i, delta) in [-1_i8, 1_i8].iter().enumerate() {
                    boxes.push(HitBox {
                        rect: PhysicalRect {
                            x: sx,
                            y: py,
                            w: u32::try_from(step_w).unwrap_or(1),
                            h: u32::try_from(pill_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::BackdropPadStep(*delta),
                    });
                    sx += step_w;
                    if i == 0 {
                        sx += gap;
                    }
                }
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                boxes.push(HitBox {
                    rect: PhysicalRect {
                        x: sx,
                        y: py,
                        w: u32::try_from(rad_w).unwrap_or(1),
                        h: u32::try_from(pill_h).unwrap_or(1),
                    },
                    hit: ToolbarHit::BackdropRadiusToggle,
                });
                Some(PhysicalRect {
                    x: sub_x,
                    y: sub_y,
                    w: u32::try_from(sub_w).unwrap_or(1),
                    h: u32::try_from(sub_h).unwrap_or(1),
                })
            }
            _ => None,
        };

        let mut aspect_bar_rect = None;
        let mut aspect_dividers_x = Vec::new();
        let mut aspect_menu_rect = None;
        let mut aspect_sep_lines_y = Vec::new();
        if active_tool == Some(ActiveTool::Aspect) && enabled.aspect {
            let (ab_rect, ab_menu) = layout_aspect_controls(
                main_rect,
                anchor_center_x,
                sub_y,
                sub_h,
                sub_placed_below,
                mon_wi,
                mon_hi,
                s,
                &aspect,
                &mut boxes,
                &mut aspect_dividers_x,
                &mut aspect_sep_lines_y,
            );
            aspect_bar_rect = Some(ab_rect);
            aspect_menu_rect = ab_menu;
        }

        let emoji_picker = if picker.open
            && enabled.emoji
            && (active_tool == Some(ActiveTool::Emoji) || picker.anchor_rect.is_some())
        {
            Some(compute_emoji_picker_layout(
                main_rect,
                sub_rect,
                sub_placed_below,
                anchor_center_x,
                mon_wi,
                mon_hi,
                s,
                picker,
            ))
        } else {
            None
        };

        Self {
            main_rect: Some(main_rect),
            sub_rect,
            sub_placed_below,
            anchor_center_x,
            dividers_x,
            sub_dividers_x,
            boxes,
            emoji_picker,
            aspect_bar_rect,
            aspect_dividers_x,
            aspect_menu_rect,
            aspect_sep_lines_y,
            variant_bar: None,
        }
    }

    /// 统一命中检测 (供点击分发与悬停高亮共用单源, 覆盖 Emoji 选盘、选中元素衍生形态条、主/次工具栏与背景).
    #[must_use]
    pub fn hit_test_box(&self, pt: PhysicalPx) -> Option<HitBox> {
        if let Some(ep) = &self.emoji_picker {
            for b in &ep.boxes {
                if b.rect.contains(pt) {
                    return Some(b.clone());
                }
            }
            if let Some(r) = ep.popover_rect
                && r.contains(pt)
            {
                return Some(HitBox {
                    rect: r,
                    hit: ToolbarHit::PanelBackground,
                });
            }
        }
        if let Some(vb) = &self.variant_bar {
            for (b, _) in &vb.items {
                if b.rect.contains(pt) {
                    return Some(b.clone());
                }
            }
            if vb.bar_rect.contains(pt) {
                return Some(HitBox {
                    rect: vb.bar_rect,
                    hit: ToolbarHit::PanelBackground,
                });
            }
        }
        for b in &self.boxes {
            if b.rect.contains(pt) {
                return Some(b.clone());
            }
        }
        for bg in [
            self.aspect_menu_rect,
            self.aspect_bar_rect,
            self.sub_rect,
            self.main_rect,
        ]
        .into_iter()
        .flatten()
        {
            if bg.contains(pt) {
                return Some(HitBox {
                    rect: bg,
                    hit: ToolbarHit::PanelBackground,
                });
            }
        }
        None
    }

    #[must_use]
    pub fn hit_test(&self, pt: PhysicalPx) -> Option<ToolbarHit> {
        self.hit_test_box(pt).map(|b| b.hit)
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn layout_aspect_controls(
    main_rect: PhysicalRect,
    anchor_center_x: i32,
    sub_y: i32,
    sub_h: i32,
    sub_placed_below: bool,
    mon_wi: i32,
    mon_hi: i32,
    s: f64,
    aspect: &AspectBarParams,
    boxes: &mut Vec<HitBox>,
    dividers_x: &mut Vec<(i32, i32, i32)>,
    sep_lines_y: &mut Vec<i32>,
) -> (PhysicalRect, Option<PhysicalRect>) {
    let px = |pt: f64| -> i32 { (pt * s).round() as i32 };
    let pu = |pt: f64| -> u32 { (pt * s).round().max(1.0) as u32 };
    let pad_x = px(8.0);
    let gap = px(4.0);
    let sep_gap = px(13.0);
    let margin = px(10.0);

    let field_w = px(48.0);
    let mul_w = px(14.0);
    let swap_w = px(26.0);
    let drop_w = px(42.0);
    let pill_h = px(24.0);
    let bar_w = pad_x * 2 + field_w * 2 + mul_w + gap + swap_w + sep_gap + drop_w;
    let bar_h = sub_h.max(px(34.0));
    let bar_x = (anchor_center_x - bar_w / 2).clamp(margin, (mon_wi - bar_w - margin).max(margin));
    let bar_y = sub_y;

    let bar_rect = PhysicalRect {
        x: bar_x,
        y: bar_y,
        w: u32::try_from(bar_w).unwrap_or(1),
        h: u32::try_from(bar_h).unwrap_or(1),
    };

    let mut cx = bar_x + pad_x;
    let py = bar_y + (bar_h - pill_h) / 2;
    boxes.push(HitBox {
        rect: PhysicalRect {
            x: cx,
            y: py,
            w: u32::try_from(field_w).unwrap_or(1),
            h: u32::try_from(pill_h).unwrap_or(1),
        },
        hit: ToolbarHit::AspectWidthField,
    });
    cx += field_w + mul_w;
    boxes.push(HitBox {
        rect: PhysicalRect {
            x: cx,
            y: py,
            w: u32::try_from(field_w).unwrap_or(1),
            h: u32::try_from(pill_h).unwrap_or(1),
        },
        hit: ToolbarHit::AspectHeightField,
    });
    cx += field_w + gap;
    boxes.push(HitBox {
        rect: PhysicalRect {
            x: cx,
            y: py,
            w: u32::try_from(swap_w).unwrap_or(1),
            h: u32::try_from(pill_h).unwrap_or(1),
        },
        hit: ToolbarHit::AspectSwap,
    });
    cx += swap_w;
    dividers_x.push((cx + sep_gap / 2, bar_y + px(8.0), bar_y + bar_h - px(8.0)));
    cx += sep_gap;
    let drop_x = cx;
    boxes.push(HitBox {
        rect: PhysicalRect {
            x: drop_x,
            y: py,
            w: pu(42.0),
            h: u32::try_from(pill_h).unwrap_or(1),
        },
        hit: ToolbarHit::AspectDropdownToggle,
    });

    let menu_rect = if aspect.menu_open {
        let menu_w = px(158.0);
        let row_h = px(23.0);
        let pad_v = px(6.0);
        let div_extra = px(8.0);
        let sep_count = AspectRatioPreset::ALL
            .iter()
            .filter(|p| p.separator_after())
            .count() as i32;
        let menu_h =
            pad_v * 2 + (AspectRatioPreset::ALL.len() as i32) * row_h + sep_count * div_extra;
        let mx = (bar_x + bar_w - menu_w).clamp(margin, (mon_wi - menu_w - margin).max(margin));
        let main_bottom = main_rect.y + i32::try_from(main_rect.h).unwrap_or(0);
        let below_my = bar_y + bar_h + px(6.0);
        let above_my = bar_y - px(6.0) - menu_h;
        let my = if sub_placed_below {
            if below_my + menu_h <= mon_hi - margin {
                below_my
            } else {
                (main_rect.y - px(6.0) - menu_h)
                    .clamp(margin, (mon_hi - menu_h - margin).max(margin))
            }
        } else if above_my >= margin {
            above_my
        } else {
            (main_bottom + px(6.0)).clamp(margin, (mon_hi - menu_h - margin).max(margin))
        };
        let mut ry = my + pad_v;
        for &preset in &AspectRatioPreset::ALL {
            boxes.push(HitBox {
                rect: PhysicalRect {
                    x: mx + px(5.0),
                    y: ry,
                    w: u32::try_from((menu_w - px(10.0)).max(1)).unwrap_or(1),
                    h: u32::try_from(row_h).unwrap_or(1),
                },
                hit: ToolbarHit::AspectPresetItem(preset),
            });
            ry += row_h;
            if preset.separator_after() {
                sep_lines_y.push(ry + div_extra / 2);
                ry += div_extra;
            }
        }
        Some(PhysicalRect {
            x: mx,
            y: my,
            w: u32::try_from(menu_w).unwrap_or(1),
            h: u32::try_from(menu_h).unwrap_or(1),
        })
    } else {
        None
    };

    (bar_rect, menu_rect)
}

/// 为当前单选的标注元素计算贴身浮现的「衍生/变种形态」快捷浮条布局 (无衍生态的元素返回 `None`).
///
/// 覆盖全部含衍生态图元:
/// - `Arrow`: 单箭头 / 双箭头 / 直线
/// - `ShapeAnnotate`: 矩形 / 椭圆 | 空心 / 实心
/// - `CalloutSticker`: 感叹号 / 问号 / 对勾 / 叉号 | 指向尾翼开关
/// - `SpotlightHighlight`: 圆角 / 直角 | 描边开关 | 柔/中/深压暗
/// - `MagnifierLoupe`: 移镜框 / 移内容 | 1.5× / 2.0× / 3.0× 倍率
/// - `PixelateRect` / `PixelateStroke`: 细 / 中 / 粗马赛克粒度
/// - `StepCounter`: 序号 -1 / 当前序号 / +1
/// - `EmojiSticker`: 一键打开选择器就地替换当前表情
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn compute_element_variant_bar(
    primitive: &DrawPrimitive,
    selection: PhysicalRect,
    mon_w: u32,
    mon_h: u32,
    scale: f64,
    loupe_drag_mode: LoupeDragMode,
    avoid_rects: &[PhysicalRect],
) -> Option<ElementVariantBarLayout> {
    let s = scale.clamp(1.0, 3.0);
    let px = |pt: f64| -> i32 { (pt * s).round() as i32 };

    #[derive(Clone, Copy)]
    enum Slot {
        Btn {
            hit: ElementVariantHit,
            width_pt: f64,
            active: bool,
        },
        Sep,
    }

    let mut slots: Vec<Slot> = Vec::with_capacity(12);
    let mut counter_label: Option<String> = None;
    let mut radius_label: Option<String> = None;
    let mut emoji_glyph: Option<String> = None;

    match primitive {
        DrawPrimitive::Arrow { style, .. } => {
            for st in [ArrowStyle::Single, ArrowStyle::Double, ArrowStyle::Line] {
                slots.push(Slot::Btn {
                    hit: ElementVariantHit::ArrowStyle(st),
                    width_pt: 26.0,
                    active: *style == st,
                });
            }
        }
        DrawPrimitive::ShapeAnnotate { kind, filled, .. } => {
            for k in [AnnotateShapeKind::Rect, AnnotateShapeKind::Ellipse] {
                slots.push(Slot::Btn {
                    hit: ElementVariantHit::ShapeKind(k),
                    width_pt: 26.0,
                    active: *kind == k,
                });
            }
            slots.push(Slot::Sep);
            for f in [false, true] {
                slots.push(Slot::Btn {
                    hit: ElementVariantHit::ShapeFilled(f),
                    width_pt: 26.0,
                    active: *filled == f,
                });
            }
        }
        DrawPrimitive::CalloutSticker {
            kind,
            pointer_angle,
            ..
        } => {
            for k in [
                StickerKind::Exclamation,
                StickerKind::Question,
                StickerKind::Check,
                StickerKind::Cross,
            ] {
                slots.push(Slot::Btn {
                    hit: ElementVariantHit::StickerKind(k),
                    width_pt: 26.0,
                    active: *kind == k,
                });
            }
            slots.push(Slot::Sep);
            slots.push(Slot::Btn {
                hit: ElementVariantHit::StickerPointer,
                width_pt: 26.0,
                active: pointer_angle.is_some(),
            });
        }
        DrawPrimitive::SpotlightHighlight {
            corner_radius_px,
            dim_alpha,
            show_outline,
            outline_color,
            outline_width_px,
            ..
        } => {
            let is_rounded = *corner_radius_px >= 1.0;
            let radius_pt = ((*corner_radius_px as f64) / s).round().clamp(0.0, 48.0) as u32;
            radius_label = Some(format!("R{radius_pt}"));
            for r_flag in [true, false] {
                slots.push(Slot::Btn {
                    hit: ElementVariantHit::HighlightRounded(r_flag),
                    width_pt: 26.0,
                    active: is_rounded == r_flag,
                });
            }
            slots.push(Slot::Sep);
            slots.push(Slot::Btn {
                hit: ElementVariantHit::HighlightRadiusStep(-1),
                width_pt: 22.0,
                active: false,
            });
            slots.push(Slot::Btn {
                hit: ElementVariantHit::HighlightRadiusStep(0),
                width_pt: 32.0,
                active: is_rounded,
            });
            slots.push(Slot::Btn {
                hit: ElementVariantHit::HighlightRadiusStep(1),
                width_pt: 22.0,
                active: false,
            });
            slots.push(Slot::Sep);
            slots.push(Slot::Btn {
                hit: ElementVariantHit::HighlightOutline,
                width_pt: 26.0,
                active: *show_outline,
            });
            if *show_outline {
                slots.push(Slot::Sep);
                for (c_idx, &c) in HIGHLIGHT_OUTLINE_PALETTE.iter().enumerate() {
                    slots.push(Slot::Btn {
                        hit: ElementVariantHit::HighlightOutlineColor(c_idx),
                        width_pt: 19.0,
                        active: *outline_color == c,
                    });
                }
                slots.push(Slot::Sep);
                let width_pt = (*outline_width_px as f64) / s;
                for (w_idx, &preset_w) in HIGHLIGHT_OUTLINE_WIDTHS.iter().enumerate() {
                    slots.push(Slot::Btn {
                        hit: ElementVariantHit::HighlightOutlineWidth(w_idx),
                        width_pt: 21.0,
                        active: (width_pt - f64::from(preset_w)).abs() <= 0.35,
                    });
                }
            }
            slots.push(Slot::Sep);
            for (idx, &preset_alpha) in HIGHLIGHT_DIM_PRESETS.iter().enumerate() {
                slots.push(Slot::Btn {
                    hit: ElementVariantHit::HighlightDim(idx),
                    width_pt: 24.0,
                    active: dim_alpha.abs_diff(preset_alpha) <= 10,
                });
            }
        }
        DrawPrimitive::MagnifierLoupe { zoom, .. } => {
            for m in [LoupeDragMode::Lens, LoupeDragMode::Content] {
                slots.push(Slot::Btn {
                    hit: ElementVariantHit::LoupeDrag(m),
                    width_pt: 26.0,
                    active: loupe_drag_mode == m,
                });
            }
            slots.push(Slot::Sep);
            for (idx, &z) in LOUPE_ZOOMS.iter().enumerate() {
                slots.push(Slot::Btn {
                    hit: ElementVariantHit::LoupeZoom(idx),
                    width_pt: 34.0,
                    active: (*zoom - z).abs() <= 0.15,
                });
            }
        }
        DrawPrimitive::PixelateRect { block_px, .. }
        | DrawPrimitive::PixelateStroke { block_px, .. } => {
            let block_pt = ((*block_px as f64) / s).round() as u32;
            for (idx, &preset) in MOSAIC_BLOCK_SIZES.iter().enumerate() {
                slots.push(Slot::Btn {
                    hit: ElementVariantHit::MosaicBlock(idx),
                    width_pt: 26.0,
                    active: block_pt.abs_diff(preset) <= 2,
                });
            }
        }
        DrawPrimitive::StepCounter { number, .. } => {
            counter_label = Some(format!("#{number}"));
            slots.push(Slot::Btn {
                hit: ElementVariantHit::CounterStep(-1),
                width_pt: 24.0,
                active: false,
            });
            slots.push(Slot::Btn {
                hit: ElementVariantHit::CounterStep(0),
                width_pt: 38.0,
                active: true,
            });
            slots.push(Slot::Btn {
                hit: ElementVariantHit::CounterStep(1),
                width_pt: 24.0,
                active: false,
            });
        }
        DrawPrimitive::EmojiSticker { emoji, .. } => {
            emoji_glyph = Some(emoji.clone());
            slots.push(Slot::Btn {
                hit: ElementVariantHit::EmojiSwap,
                width_pt: 44.0,
                active: false,
            });
        }
        DrawPrimitive::TextSticker { style, .. } => {
            for st in TextStyle::ALL {
                slots.push(Slot::Btn {
                    hit: ElementVariantHit::TextStyle(st),
                    width_pt: 26.0,
                    active: *style == st,
                });
            }
        }
        DrawPrimitive::MarkerStroke { style, .. } => {
            for st in MarkerStyle::ALL {
                slots.push(Slot::Btn {
                    hit: ElementVariantHit::MarkerStyle(st),
                    width_pt: 26.0,
                    active: *style == st,
                });
            }
        }
    }

    if slots.is_empty() {
        return None;
    }

    let pad_x = px(5.0);
    let pad_y = px(4.0);
    let btn_h = px(24.0);
    let gap = px(3.0);
    let sep_w = px(9.0);
    let bar_h = btn_h + pad_y * 2;

    let mut content_w = 0_i32;
    for (i, slot) in slots.iter().enumerate() {
        match slot {
            Slot::Btn { width_pt, .. } => {
                content_w += px(*width_pt);
                if i + 1 < slots.len() && !matches!(slots[i + 1], Slot::Sep) {
                    content_w += gap;
                }
            }
            Slot::Sep => {
                content_w += sep_w;
            }
        }
    }
    let bar_w = content_w + pad_x * 2;
    let margin = px(8.0);
    let clearance = px(14.0);
    let mon_wi = i32::try_from(mon_w).unwrap_or(1);
    let mon_hi = i32::try_from(mon_h).unwrap_or(1);

    let b = primitive.bounds();
    let elem_x1 = selection.x + b.min_x.floor() as i32;
    let elem_y1 = selection.y + b.min_y.floor() as i32;
    let elem_x2 = selection.x + b.max_x.ceil() as i32;
    let elem_y2 = selection.y + b.max_y.ceil() as i32;
    let elem_cx = (elem_x1 + elem_x2) / 2;
    let elem_cy = (elem_y1 + elem_y2) / 2;

    let clamp_x = |x: i32| x.clamp(margin, (mon_wi - bar_w - margin).max(margin));
    let clamp_y = |y: i32| y.clamp(margin, (mon_hi - bar_h - margin).max(margin));
    let overlaps_any = |cand: PhysicalRect| {
        avoid_rects.iter().any(|r| {
            cand.x < r.x + i32::try_from(r.w).unwrap_or(0)
                && cand.x + i32::try_from(cand.w).unwrap_or(0) > r.x
                && cand.y < r.y + i32::try_from(r.h).unwrap_or(0)
                && cand.y + i32::try_from(cand.h).unwrap_or(0) > r.y
        })
    };
    let in_bounds = |x: i32, y: i32| {
        x >= margin && y >= margin && x + bar_w <= mon_wi - margin && y + bar_h <= mon_hi - margin
    };

    let candidates = [
        (clamp_x(elem_cx - bar_w / 2), elem_y1 - bar_h - clearance),
        (clamp_x(elem_cx - bar_w / 2), elem_y2 + clearance),
        (elem_x2 + clearance, clamp_y(elem_cy - bar_h / 2)),
        (elem_x1 - bar_w - clearance, clamp_y(elem_cy - bar_h / 2)),
    ];
    let mut chosen = PhysicalRect {
        x: clamp_x(elem_cx - bar_w / 2),
        y: clamp_y(elem_y1 - bar_h - clearance),
        w: u32::try_from(bar_w).unwrap_or(1),
        h: u32::try_from(bar_h).unwrap_or(1),
    };
    for (cx, cy) in candidates {
        let cand = PhysicalRect {
            x: cx,
            y: cy,
            w: u32::try_from(bar_w).unwrap_or(1),
            h: u32::try_from(bar_h).unwrap_or(1),
        };
        if in_bounds(cx, cy) && !overlaps_any(cand) {
            chosen = cand;
            break;
        }
    }

    let mut cur_x = chosen.x + pad_x;
    let btn_y = chosen.y + pad_y;
    let mut dividers_x = Vec::new();
    let mut items = Vec::with_capacity(slots.len());
    for (i, slot) in slots.iter().enumerate() {
        match *slot {
            Slot::Btn {
                hit,
                width_pt,
                active,
            } => {
                let w = px(width_pt);
                items.push((
                    HitBox {
                        rect: PhysicalRect {
                            x: cur_x,
                            y: btn_y,
                            w: u32::try_from(w).unwrap_or(1),
                            h: u32::try_from(btn_h).unwrap_or(1),
                        },
                        hit: ToolbarHit::Variant(hit),
                    },
                    active,
                ));
                cur_x += w;
                if i + 1 < slots.len() && !matches!(slots[i + 1], Slot::Sep) {
                    cur_x += gap;
                }
            }
            Slot::Sep => {
                dividers_x.push((
                    cur_x + sep_w / 2,
                    chosen.y + px(7.0),
                    chosen.y + bar_h - px(7.0),
                ));
                cur_x += sep_w;
            }
        }
    }

    Some(ElementVariantBarLayout {
        bar_rect: chosen,
        dividers_x,
        items,
        counter_label,
        radius_label,
        emoji_glyph,
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn compute_emoji_picker_layout(
    main_rect: PhysicalRect,
    sub_rect: Option<PhysicalRect>,
    sub_placed_below: bool,
    anchor_center_x: i32,
    mon_wi: i32,
    mon_hi: i32,
    s: f64,
    picker: EmojiPickerLayoutParams<'_>,
) -> EmojiPickerLayout {
    let px = |pt: f64| -> i32 { (pt * s).round() as i32 };
    let pu = |pt: f64| -> u32 { (pt * s).round().max(1.0) as u32 };

    let pad = px(10.0);
    let gap = px(3.0);
    let cell = px(31.0);
    let cols = EMOJI_PICKER_COLS as i32;
    let visible_rows = EMOJI_PICKER_VISIBLE_ROWS as i32;
    let grid_w = cols * cell + (cols - 1) * gap;
    let grid_h = visible_rows * cell + (visible_rows - 1) * gap;
    let scroll_w = px(6.0);
    let search_h = px(26.0);
    let cats_h = px(24.0);
    let pop_w = pad * 2 + grid_w + px(6.0) + scroll_w;
    let pop_h = pad + search_h + px(7.0) + cats_h + px(7.0) + grid_h + pad;
    let margin = px(10.0);

    let (pop_x, pop_y) = if let Some(anchor) = picker.anchor_rect {
        let anchor_cx = anchor.x + i32::try_from(anchor.w).unwrap_or(0) / 2;
        let anchor_right = anchor.x + i32::try_from(anchor.w).unwrap_or(0);
        let anchor_bottom = anchor.y + i32::try_from(anchor.h).unwrap_or(0);
        let gap_p = px(8.0);
        let centered_x =
            (anchor_cx - pop_w / 2).clamp(margin, (mon_wi - pop_w - margin).max(margin));
        let above_y = anchor.y - gap_p - pop_h;
        let below_y = anchor_bottom + gap_p;
        let right_x = anchor_right + gap_p;
        let left_x = anchor.x - gap_p - pop_w;
        let side_y = (anchor.y + i32::try_from(anchor.h).unwrap_or(0) / 2 - pop_h / 2)
            .clamp(margin, (mon_hi - pop_h - margin).max(margin));
        if above_y >= margin {
            (centered_x, above_y)
        } else if right_x + pop_w <= mon_wi - margin {
            (right_x, side_y)
        } else if left_x >= margin {
            (left_x, side_y)
        } else if below_y + pop_h <= mon_hi - margin {
            (centered_x, below_y)
        } else {
            (
                centered_x,
                above_y.clamp(margin, (mon_hi - pop_h - margin).max(margin)),
            )
        }
    } else {
        let pop_x =
            (anchor_center_x - pop_w / 3).clamp(margin, (mon_wi - pop_w - margin).max(margin));
        let sub_anchor = sub_rect.unwrap_or(main_rect);
        let (top_edge, bot_edge) = if sub_placed_below {
            (
                main_rect.y,
                sub_anchor.y + i32::try_from(sub_anchor.h).unwrap_or(0),
            )
        } else {
            (
                sub_anchor.y,
                main_rect.y + i32::try_from(main_rect.h).unwrap_or(0),
            )
        };
        let below_pop_y = bot_edge + px(8.0);
        let above_pop_y = top_edge - px(8.0) - pop_h;
        let pop_y = if !sub_placed_below && above_pop_y >= margin {
            above_pop_y
        } else if below_pop_y + pop_h <= mon_hi - margin {
            below_pop_y
        } else if above_pop_y >= margin {
            above_pop_y
        } else {
            (mon_hi - pop_h - margin).max(margin)
        };
        (pop_x, pop_y)
    };

    let popover_rect = PhysicalRect {
        x: pop_x,
        y: pop_y,
        w: u32::try_from(pop_w).unwrap_or(1),
        h: u32::try_from(pop_h).unwrap_or(1),
    };
    let mut boxes = Vec::with_capacity(64);
    let mut cy = pop_y + pad;

    let search_rect = PhysicalRect {
        x: pop_x + pad,
        y: cy,
        w: u32::try_from(pop_w - pad * 2).unwrap_or(1),
        h: u32::try_from(search_h).unwrap_or(1),
    };
    let clear_w = px(22.0);
    let search_clear_rect = if !picker.query.trim().is_empty() {
        let cr = PhysicalRect {
            x: search_rect.x + i32::try_from(search_rect.w).unwrap_or(0) - clear_w - px(2.0),
            y: cy + px(2.0),
            w: pu(20.0),
            h: u32::try_from(search_h - px(4.0)).unwrap_or(1),
        };
        boxes.push(HitBox {
            rect: cr,
            hit: ToolbarHit::EmojiSearchClear,
        });
        Some(cr)
    } else {
        None
    };
    boxes.push(HitBox {
        rect: search_rect,
        hit: ToolbarHit::EmojiSearchBox,
    });
    cy += search_h + px(7.0);

    let group_count = EMOJI_GROUPS.len() as i32;
    let cat_total_w = pop_w - pad * 2;
    let cat_gap = px(3.0);
    let cat_w = ((cat_total_w - (group_count - 1) * cat_gap) / group_count).max(px(20.0));
    let mut cx_cat = pop_x + pad;
    for g in 0..EMOJI_GROUPS.len() {
        boxes.push(HitBox {
            rect: PhysicalRect {
                x: cx_cat,
                y: cy,
                w: u32::try_from(cat_w).unwrap_or(1),
                h: u32::try_from(cats_h).unwrap_or(1),
            },
            hit: ToolbarHit::EmojiGroup(g),
        });
        cx_cat += cat_w + cat_gap;
    }
    cy += cats_h + px(7.0);

    let grid_rect = PhysicalRect {
        x: pop_x + pad,
        y: cy,
        w: u32::try_from(grid_w).unwrap_or(1),
        h: u32::try_from(grid_h).unwrap_or(1),
    };

    let all_matches = filter_unicode_emojis(picker.group_idx, picker.query);
    let total_rows = all_matches.len().div_ceil(EMOJI_PICKER_COLS).max(1);
    let max_scroll = total_rows.saturating_sub(EMOJI_PICKER_VISIBLE_ROWS);
    let scroll_row = picker.scroll_row.min(max_scroll);
    let start_idx = scroll_row * EMOJI_PICKER_COLS;
    let max_cells = EMOJI_PICKER_COLS * EMOJI_PICKER_VISIBLE_ROWS;

    let mut visible_emojis = Vec::with_capacity(max_cells);
    for (rel_i, emoji) in all_matches
        .iter()
        .skip(start_idx)
        .take(max_cells)
        .enumerate()
    {
        let r = (rel_i / EMOJI_PICKER_COLS) as i32;
        let c = (rel_i % EMOJI_PICKER_COLS) as i32;
        let ex = grid_rect.x + c * (cell + gap);
        let ey = grid_rect.y + r * (cell + gap);
        boxes.push(HitBox {
            rect: PhysicalRect {
                x: ex,
                y: ey,
                w: u32::try_from(cell).unwrap_or(1),
                h: u32::try_from(cell).unwrap_or(1),
            },
            hit: ToolbarHit::EmojiPickerItem(rel_i),
        });
        visible_emojis.push(emoji.as_str());
    }

    let scrollbar_track = PhysicalRect {
        x: grid_rect.x + grid_w + px(5.0),
        y: grid_rect.y,
        w: u32::try_from(scroll_w).unwrap_or(4),
        h: grid_rect.h,
    };
    let scrollbar_thumb = if total_rows > EMOJI_PICKER_VISIBLE_ROWS {
        let track_h = f64::from(grid_h);
        let frac_h = (EMOJI_PICKER_VISIBLE_ROWS as f64 / total_rows as f64).clamp(0.14, 1.0);
        let thumb_h = (track_h * frac_h).round().max(f64::from(px(18.0)));
        let frac_y = if max_scroll == 0 {
            0.0
        } else {
            scroll_row as f64 / max_scroll as f64
        };
        let thumb_y = grid_rect.y + ((track_h - thumb_h) * frac_y).round() as i32;
        Some(PhysicalRect {
            x: scrollbar_track.x,
            y: thumb_y,
            w: scrollbar_track.w,
            h: (thumb_h as u32).max(8),
        })
    } else {
        None
    };

    EmojiPickerLayout {
        popover_rect: Some(popover_rect),
        search_rect: Some(search_rect),
        search_clear_rect,
        scrollbar_track: Some(scrollbar_track),
        scrollbar_thumb,
        active_group: picker.group_idx.min(EMOJI_GROUPS.len() - 1),
        visible_emojis,
        boxes,
    }
}
