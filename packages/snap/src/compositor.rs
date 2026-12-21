use std::borrow::Cow;
use std::sync::Arc;

use rayon::prelude::*;
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, PixmapMut, Stroke, StrokeDash,
    Transform,
};

use crate::config::RuntimeSessionConfig;
use crate::coords::{CanvasLocalPt, PhysicalPx, PhysicalRect};
use crate::i18n::{Locale, ShortcutHudStrings, UiStrings, V3UiStrings, V4UiStrings, V6UiStrings};
use crate::pal::MonitorSnapshot;
use crate::plugin::aspect::AspectRatioPreset;
use crate::plugin::backdrop::BackdropStyle;
use crate::plugin::emoji::{
    EMOJI_GROUPS, EMOJI_PICKER_COLS, EMOJI_PICKER_VISIBLE_ROWS, filter_unicode_emojis,
};
use crate::plugin::highlight::{MAX_HIGHLIGHT_CORNER_RADIUS_PT, MIN_HIGHLIGHT_CORNER_RADIUS_PT};
use crate::plugin::mosaic::MosaicMode;
use crate::plugin::{
    ARROW_PALETTE, ARROW_WIDTHS, AnnotateShapeKind, ArrowStyle, COUNTER_SIZES, DrawPrimitive,
    EMOJI_SIZES, HIGHLIGHT_DIM_PRESETS, LOUPE_BORDER_WIDTHS, LOUPE_ZOOMS, LoupeDragMode,
    MARKER_WIDTHS, MOSAIC_BLOCK_SIZES, StickerKind, TEXT_FONT_SIZES,
};
use crate::render::emoji::render_emoji_sticker;
#[cfg(target_os = "macos")]
use crate::render::metal::{MmapU8Buffer, MmapU32Buffer};
use crate::render::parallel::{
    HighlightBox, apply_spotlight_highlights_argb_parallel,
    apply_spotlight_highlights_rgba_parallel, blit_dimmed_with_reveal_parallel,
    blit_dimmed_with_reveal_subrect, dim_pixel_argb, pack_rgb, rgba_to_argb_into_parallel,
};
use crate::render::sketch::{
    draw_callout_sticker, draw_marker_stroke, draw_sketch_arrow, draw_sketch_shape,
    draw_step_counter, draw_text_sticker,
};
use crate::scene::{AnnotationItem, CanvasBounds, SelectionShape, ShapeMask, build_shape_path};
use crate::text::TextEngine;
use crate::theme::PlatformTheme;

/// 跨平台像素缓冲 (macOS 优先匿名 `mmap`/`munmap` 绕过 `xzone` `Malloc Large (empty)` 缓存池, 释放即 100% 归还内核).
#[derive(Debug)]
pub enum PixelU32Buffer {
    #[cfg(target_os = "macos")]
    Mmap(MmapU32Buffer),
    Vec(Vec<u32>),
}

impl PixelU32Buffer {
    #[must_use]
    pub fn zeroed(len: usize) -> Self {
        #[cfg(target_os = "macos")]
        {
            if let Ok(mmap) = MmapU32Buffer::new(len) {
                return Self::Mmap(mmap);
            }
        }
        Self::Vec(vec![0xFF00_0000; len])
    }

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    #[must_use]
    pub fn from_vec(vec: Vec<u32>) -> Self {
        Self::Vec(vec)
    }

    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [u32] {
        match self {
            #[cfg(target_os = "macos")]
            Self::Mmap(m) => m.as_mut_slice(),
            Self::Vec(v) => v.as_mut_slice(),
        }
    }
}

impl std::ops::Deref for PixelU32Buffer {
    type Target = [u32];

    #[inline]
    fn deref(&self) -> &[u32] {
        match self {
            #[cfg(target_os = "macos")]
            Self::Mmap(m) => m,
            Self::Vec(v) => v,
        }
    }
}

impl AsRef<[u32]> for PixelU32Buffer {
    #[inline]
    fn as_ref(&self) -> &[u32] {
        self
    }
}

impl From<Vec<u32>> for PixelU32Buffer {
    #[inline]
    fn from(vec: Vec<u32>) -> Self {
        Self::from_vec(vec)
    }
}

const EXPORT_MMAP_THRESHOLD_BYTES: usize = 4 * 1024 * 1024;

enum ScratchBytes {
    #[cfg(target_os = "macos")]
    Mmap(MmapU8Buffer),
    Vec(Vec<u8>),
}

impl Default for ScratchBytes {
    fn default() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::Mmap(MmapU8Buffer::default())
        }
        #[cfg(not(target_os = "macos"))]
        {
            Self::Vec(Vec::new())
        }
    }
}

impl std::ops::Deref for ScratchBytes {
    type Target = [u8];

    #[inline]
    fn deref(&self) -> &[u8] {
        match self {
            #[cfg(target_os = "macos")]
            Self::Mmap(m) => m,
            Self::Vec(v) => v,
        }
    }
}

impl ScratchBytes {
    #[inline]
    fn ensure_len(&mut self, need: usize) {
        match self {
            #[cfg(target_os = "macos")]
            Self::Mmap(m) => {
                if m.try_ensure_len(need).is_err() {
                    *self = Self::Vec(vec![0; need]);
                }
            }
            Self::Vec(v) => {
                if v.len() < need {
                    v.resize(need, 0);
                }
            }
        }
    }

    #[inline]
    fn as_mut_slice(&mut self) -> &mut [u8] {
        match self {
            #[cfg(target_os = "macos")]
            Self::Mmap(m) => m,
            Self::Vec(v) => v.as_mut_slice(),
        }
    }

    /// 导出链路大缓冲 (>= 4 MiB) 优先使用匿名 `mmap` 克隆, Drop 即 100% 归还内核, 避免 `_warm` 驻留 `xzone` `Malloc Large`.
    fn from_slice_for_export(src: &[u8]) -> Self {
        if src.len() >= EXPORT_MMAP_THRESHOLD_BYTES {
            let mut buf = Self::default();
            buf.ensure_len(src.len());
            buf.as_mut_slice()[..src.len()].copy_from_slice(src);
            buf
        } else {
            Self::Vec(src.to_vec())
        }
    }
}

enum ScratchU32 {
    #[cfg(target_os = "macos")]
    Mmap(MmapU32Buffer),
    Vec(Vec<u32>),
}

impl Default for ScratchU32 {
    fn default() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::Mmap(MmapU32Buffer::new(0).unwrap_or_else(|_| unreachable!()))
        }
        #[cfg(not(target_os = "macos"))]
        {
            Self::Vec(Vec::new())
        }
    }
}

impl ScratchU32 {
    #[inline]
    fn ensure_len(&mut self, need: usize) {
        match self {
            #[cfg(target_os = "macos")]
            Self::Mmap(m) => {
                if m.len() < need {
                    let target = need.checked_next_multiple_of(4096);
                    let ok = target.is_some_and(|n| m.resize(n).is_ok());
                    if !ok {
                        *self = Self::Vec(vec![0; need]);
                    }
                }
            }
            Self::Vec(v) => {
                if v.len() < need {
                    v.resize(need, 0);
                }
            }
        }
    }

    #[inline]
    fn as_mut_slice(&mut self) -> &mut [u32] {
        match self {
            #[cfg(target_os = "macos")]
            Self::Mmap(m) => m.as_mut_slice(),
            Self::Vec(v) => v.as_mut_slice(),
        }
    }
}

const FROSTED_CACHE_SLOTS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FrostedCacheKey {
    cache_ptr: usize,
    rect: PhysicalRect,
    rad_bits: u32,
    blur_radius: i32,
    tint: [u8; 4],
    bg_fingerprint: u64,
}

struct FrostedCacheEntry {
    key: FrostedCacheKey,
    pixels: Vec<u32>,
    stamp: u64,
}

#[derive(Default)]
struct FrostedBackdropCache {
    entries: Vec<FrostedCacheEntry>,
    stamp: u64,
    #[cfg(test)]
    hits: u64,
}

impl FrostedBackdropCache {
    fn lookup(&mut self, key: FrostedCacheKey) -> Option<&[u32]> {
        self.stamp = self.stamp.saturating_add(1);
        let stamp = self.stamp;
        let idx = self.entries.iter().position(|e| e.key == key)?;
        self.entries[idx].stamp = stamp;
        #[cfg(test)]
        {
            self.hits += 1;
        }
        Some(&self.entries[idx].pixels)
    }

    fn insert(&mut self, key: FrostedCacheKey, pixels: Vec<u32>) {
        // 清空来自旧画布的陈旧面板缓存, 避免跨会话残留
        if self
            .entries
            .first()
            .is_some_and(|e| e.key.cache_ptr != key.cache_ptr)
        {
            self.entries.clear();
        }
        self.stamp = self.stamp.saturating_add(1);
        let stamp = self.stamp;
        if let Some(slot) = self
            .entries
            .iter_mut()
            .find(|e| e.key.rect == key.rect && e.key.tint == key.tint)
        {
            slot.key = key;
            slot.pixels = pixels;
            slot.stamp = stamp;
            return;
        }
        if self.entries.len() < FROSTED_CACHE_SLOTS {
            self.entries.push(FrostedCacheEntry { key, pixels, stamp });
        } else if let Some((oldest_idx, _)) =
            self.entries.iter().enumerate().min_by_key(|(_, e)| e.stamp)
        {
            self.entries[oldest_idx] = FrostedCacheEntry { key, pixels, stamp };
        }
    }
}

struct BufBaseState {
    buf_ptr: usize,
    cache_ptr: usize,
    mon_w: u32,
    mon_h: u32,
    reveal_rect: Option<PhysicalRect>,
    had_nonrect_mask: bool,
    had_selection_effects: bool,
    overlay_rects: Vec<PhysicalRect>,
    sentinel: [u32; 8],
}

#[inline]
fn sample_buf_sentinel(buf: &[u32], mon_w: u32, mon_h: u32) -> [u32; 8] {
    let w = mon_w as usize;
    let h = mon_h as usize;
    if w == 0 || h == 0 || buf.is_empty() {
        return [0; 8];
    }
    let last_x = w - 1;
    let last_y = h - 1;
    let mid_x = w / 2;
    let mid_y = h / 2;
    let coords = [
        (0, 0),
        (last_x, 0),
        (0, last_y),
        (last_x, last_y),
        (mid_x, 0),
        (mid_x, last_y),
        (0, mid_y),
        (last_x, mid_y),
    ];
    let mut out = [0_u32; 8];
    for (slot, (x, y)) in out.iter_mut().zip(coords) {
        let idx = y.saturating_mul(w).saturating_add(x);
        *slot = buf.get(idx).copied().unwrap_or(0);
    }
    out
}

#[inline]
fn expand_rect_clamped(r: PhysicalRect, pad: i32, mon_w: u32, mon_h: u32) -> PhysicalRect {
    let mw = i32::try_from(mon_w).unwrap_or(i32::MAX);
    let mh = i32::try_from(mon_h).unwrap_or(i32::MAX);
    let x1 = (r.x.saturating_sub(pad)).clamp(0, mw);
    let y1 = (r.y.saturating_sub(pad)).clamp(0, mh);
    let x2 =
        r.x.saturating_add(i32::try_from(r.w).unwrap_or(0))
            .saturating_add(pad)
            .clamp(x1, mw);
    let y2 =
        r.y.saturating_add(i32::try_from(r.h).unwrap_or(0))
            .saturating_add(pad)
            .clamp(y1, mh);
    PhysicalRect {
        x: x1,
        y: y1,
        w: u32::try_from(x2 - x1).unwrap_or(0),
        h: u32::try_from(y2 - y1).unwrap_or(0),
    }
}

/// 将矩形 `a \ b` (属于 `a` 但不属于 `b` 的区域) 精确分解为至多 4 条不重叠带状矩形, 用于拖拽选区时仅刷新变化边缘.
fn push_rect_diff(out: &mut Vec<PhysicalRect>, a: PhysicalRect, b: PhysicalRect) {
    let ax1 = a.x;
    let ay1 = a.y;
    let ax2 = a.x.saturating_add(i32::try_from(a.w).unwrap_or(0));
    let ay2 = a.y.saturating_add(i32::try_from(a.h).unwrap_or(0));
    let bx1 = b.x;
    let by1 = b.y;
    let bx2 = b.x.saturating_add(i32::try_from(b.w).unwrap_or(0));
    let by2 = b.y.saturating_add(i32::try_from(b.h).unwrap_or(0));

    let ix1 = ax1.max(bx1);
    let iy1 = ay1.max(by1);
    let ix2 = ax2.min(bx2);
    let iy2 = ay2.min(by2);
    if ix2 <= ix1 || iy2 <= iy1 {
        if a.w > 0 && a.h > 0 {
            out.push(a);
        }
        return;
    }
    if iy1 > ay1 {
        out.push(PhysicalRect {
            x: ax1,
            y: ay1,
            w: a.w,
            h: u32::try_from(iy1 - ay1).unwrap_or(0),
        });
    }
    if ay2 > iy2 {
        out.push(PhysicalRect {
            x: ax1,
            y: iy2,
            w: a.w,
            h: u32::try_from(ay2 - iy2).unwrap_or(0),
        });
    }
    let mid_h = u32::try_from(iy2 - iy1).unwrap_or(0);
    if mid_h > 0 {
        if ix1 > ax1 {
            out.push(PhysicalRect {
                x: ax1,
                y: iy1,
                w: u32::try_from(ix1 - ax1).unwrap_or(0),
                h: mid_h,
            });
        }
        if ax2 > ix2 {
            out.push(PhysicalRect {
                x: ix2,
                y: iy1,
                w: u32::try_from(ax2 - ix2).unwrap_or(0),
                h: mid_h,
            });
        }
    }
}

/// 将矩形四边细条带记录进脏区列表 (用于边框/虚线描边刷新而无需重涂窗口内部千万像素).
fn push_rect_border_strips(
    out: &mut Vec<PhysicalRect>,
    r: PhysicalRect,
    outer_pad: i32,
    inner_pad: i32,
    mon_w: u32,
    mon_h: u32,
) {
    if r.w == 0 || r.h == 0 {
        return;
    }
    let thick = outer_pad.saturating_add(inner_pad).max(1);
    let x1 = r.x.saturating_sub(outer_pad);
    let y1 = r.y.saturating_sub(outer_pad);
    let x2 =
        r.x.saturating_add(i32::try_from(r.w).unwrap_or(0))
            .saturating_add(outer_pad);
    let y2 =
        r.y.saturating_add(i32::try_from(r.h).unwrap_or(0))
            .saturating_add(outer_pad);
    let full_w = u32::try_from((x2 - x1).max(0)).unwrap_or(0);
    let full_h = u32::try_from((y2 - y1).max(0)).unwrap_or(0);
    let thick_u = u32::try_from(thick).unwrap_or(1);
    for strip in [
        PhysicalRect {
            x: x1,
            y: y1,
            w: full_w,
            h: thick_u,
        },
        PhysicalRect {
            x: x1,
            y: y2.saturating_sub(thick),
            w: full_w,
            h: thick_u,
        },
        PhysicalRect {
            x: x1,
            y: y1,
            w: thick_u,
            h: full_h,
        },
        PhysicalRect {
            x: x2.saturating_sub(thick),
            y: y1,
            w: thick_u,
            h: full_h,
        },
    ] {
        let clamped = strip.clamp_to_bounds(mon_w, mon_h);
        if clamped.w > 0 && clamped.h > 0 {
            out.push(clamped);
        }
    }
}

/// 供显示表面高速整屏拷贝与帧间缓冲复用的显示器缓存 (`0xFFRRGGBB`).
#[derive(Debug, Clone)]
pub struct MonitorCanvasCache {
    pub width_px: u32,
    pub height_px: u32,
    pub orig_argb: Arc<PixelU32Buffer>,
}

/// 帧间复用绘制与毛玻璃暂存缓冲 (macOS 大缓冲走匿名 `mmap`/`munmap` 零 `xzone` 残留, 稳态单帧堆分配 0 B).
#[derive(Default)]
pub struct OverlayScratch {
    blur_temp: ScratchU32,
    blur_col_sums: Vec<[u32; 3]>,
    blur_rgba: ScratchBytes,
    pixmap_buf: ScratchBytes,
    loupe_src: ScratchU32,
    backdrop_fg: ScratchU32,
    cached_shape_mask: Option<ShapeMask>,
    frosted_cache: FrostedBackdropCache,
    active_cache_ptr: usize,
    cur_overlay_rects: Vec<PhysicalRect>,
    buf_states: Vec<BufBaseState>,
}

impl OverlayScratch {
    #[inline]
    fn record_overlay_rect(&mut self, rect: PhysicalRect) {
        if rect.w > 0 && rect.h > 0 {
            self.cur_overlay_rects.push(rect);
        }
    }

    fn get_shape_mask(
        &mut self,
        shape: &SelectionShape,
        w: u32,
        h: u32,
        scale: f32,
    ) -> Option<&[u8]> {
        if shape.is_rect() || w == 0 || h == 0 {
            return None;
        }
        let needs_rebuild = !matches!(
            &self.cached_shape_mask,
            Some(m) if m.width == w && m.height == h && &m.shape == shape
        );
        if needs_rebuild {
            self.cached_shape_mask = Some(ShapeMask::rasterize(shape, w, h, scale));
        }
        self.cached_shape_mask.as_ref().map(|m| m.alpha.as_slice())
    }

    fn render_subrect(
        &mut self,
        buf: &mut [u32],
        mon_w: u32,
        mon_h: u32,
        target: PhysicalRect,
        pad: i32,
        draw: impl FnOnce(&mut PixmapMut<'_>, PhysicalRect),
    ) {
        let mw = i32::try_from(mon_w).unwrap_or(0);
        let mh = i32::try_from(mon_h).unwrap_or(0);
        let tw = i32::try_from(target.w).unwrap_or(0);
        let th = i32::try_from(target.h).unwrap_or(0);
        let sub_x = (target.x - pad).max(0);
        let sub_y = (target.y - pad).max(0);
        let sub_x2 = target.x.saturating_add(tw).saturating_add(pad).min(mw);
        let sub_y2 = target.y.saturating_add(th).saturating_add(pad).min(mh);
        if sub_x2 <= sub_x || sub_y2 <= sub_y {
            return;
        }
        let sub_w = u32::try_from(sub_x2 - sub_x).unwrap_or(0);
        let sub_h = u32::try_from(sub_y2 - sub_y).unwrap_or(0);
        let need = (sub_w as usize)
            .saturating_mul(sub_h as usize)
            .saturating_mul(4);
        if need == 0 {
            return;
        }
        self.pixmap_buf.ensure_len(need);
        let pixmap_slice = &mut self.pixmap_buf.as_mut_slice()[..need];
        pixmap_slice.fill(0);
        let Some(mut sub_pm) = PixmapMut::from_bytes(pixmap_slice, sub_w, sub_h) else {
            return;
        };
        let local_target = PhysicalRect {
            x: target.x - sub_x,
            y: target.y - sub_y,
            w: target.w,
            h: target.h,
        };
        draw(&mut sub_pm, local_target);
        let sub_rect = PhysicalRect {
            x: sub_x,
            y: sub_y,
            w: sub_w,
            h: sub_h,
        };
        blend_subrect_premultiplied(
            buf,
            mon_w,
            mon_h,
            sub_rect,
            &self.pixmap_buf.as_mut_slice()[..need],
        );
        self.record_overlay_rect(sub_rect);
    }
}

impl MonitorCanvasCache {
    #[must_use]
    pub fn from_snapshot(snap: &MonitorSnapshot) -> Self {
        let w = snap.meta.width_px;
        let h = snap.meta.height_px;
        let px_count = (w as usize).saturating_mul(h as usize);
        let mut orig_argb = PixelU32Buffer::zeroed(px_count);
        rgba_to_argb_into_parallel(&snap.rgba, orig_argb.as_mut_slice());
        Self {
            width_px: w,
            height_px: h,
            orig_argb: Arc::new(orig_argb),
        }
    }

    /// 直接从已按 `0xAA_RR_GG_BB` 排列的像素缓冲构造画布缓存 (macOS CGImage 直拷贝零 RGBA↔BGRA 换序, 无缝兼容 `PixelU32Buffer` 与 `Vec<u32>`).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    #[must_use]
    pub fn from_argb_u32(
        width_px: u32,
        height_px: u32,
        orig_argb: impl Into<PixelU32Buffer>,
    ) -> Self {
        Self {
            width_px,
            height_px,
            orig_argb: Arc::new(orig_argb.into()),
        }
    }
}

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
    MarkerWidth(usize),
    MarkerFreeWidth,
    MarkerTextSnap,
    CounterDec,
    CounterInc,
    CounterValuePill,
    CounterSize(usize),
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
    HighlightRounded(bool),
    HighlightRadiusStep(i8),
    HighlightOutline,
    HighlightDim(usize),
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
                let w_pill = px(24.0);
                let free_w = px(52.0);
                let snap_w = px(28.0);
                let pill_h = px(22.0);
                let sub_w = pad_x * 2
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
                let sy = sub_y + (sub_h - sw_size) / 2;
                push_swatches(&mut boxes, &mut sx, sy, true);
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                let py = sub_y + (sub_h - pill_h) / 2;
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
                let sz_pill = px(26.0);
                let free_w = px(52.0);
                let pill_h = px(22.0);
                let sub_w = pad_x * 2
                    + swatches_total_w
                    + sep_gap
                    + (TEXT_FONT_SIZES.len() as i32) * sz_pill
                    + (TEXT_FONT_SIZES.len() as i32) * gap
                    + free_w;
                let ideal_x = anchor_center_x - sub_w / 3;
                let sub_x = ideal_x.clamp(margin, (mon_wi - sub_w - margin).max(margin));
                let mut sx = sub_x + pad_x;
                let sy = sub_y + (sub_h - sw_size) / 2;
                push_swatches(&mut boxes, &mut sx, sy, true);
                sub_dividers_x.push((sx + sep_gap / 2, sub_y + px(8.0), sub_y + sub_h - px(8.0)));
                sx += sep_gap;
                let py = sub_y + (sub_h - pill_h) / 2;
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
                let sub_w = pad_x * 2 + pill_w * 6 + slider_w + gap * 5 + sep_gap;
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
fn layout_aspect_controls(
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
        DrawPrimitive::TextSticker { .. } | DrawPrimitive::MarkerStroke { .. } => return None,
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
fn compute_emoji_picker_layout(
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

/// 悬停吸附检测粒度: 整窗 vs 桌面 UI 元素.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SnapDetectMode {
    #[default]
    Window,
    Element,
}

/// 渲染一帧所需的叠加层状态快照.
pub struct OverlayRenderState<'a> {
    pub locale: Locale,
    pub is_hovering: bool,
    pub show_crosshair: bool,
    pub show_magnifier: bool,
    pub magnifier_focus: Option<PhysicalPx>,
    pub magnifier_zoom_idx: usize,
    pub show_tooltip: bool,
    pub show_hover_settings_hint: bool,
    pub show_shortcut_hud: bool,
    pub snap_detect_mode: SnapDetectMode,
    pub ax_trusted: bool,
    pub captured_cursor_px: Option<PhysicalPx>,
    pub history_indicator: Option<(usize, usize)>,
    pub snapped_window: Option<PhysicalRect>,
    pub snapped_app_name: Option<&'a str>,
    pub selection: Option<PhysicalRect>,
    pub selection_shape: &'a SelectionShape,
    pub shape_text_editing: bool,
    pub cursor_px: Option<PhysicalPx>,
    pub scale: f64,
    pub display_corner_radius_pt: f32,
    #[allow(dead_code)]
    pub safe_area_top_pt: f32,
    pub items: &'a [AnnotationItem],
    pub selected_ids: &'a [u64],
    pub marquee_local: Option<CanvasBounds>,
    pub preview: &'a [DrawPrimitive],
    pub active_tool: Option<ActiveTool>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub arrow_style: ArrowStyle,
    pub arrow_color_idx: usize,
    pub arrow_width_idx: Option<usize>,
    pub arrow_stroke_pt: f32,
    pub shape_kind_box: AnnotateShapeKind,
    pub shape_color_idx: usize,
    pub shape_width_idx: Option<usize>,
    pub shape_stroke_pt: f32,
    pub text_color_idx: usize,
    pub text_size_idx: Option<usize>,
    pub text_font_pt: f32,
    pub active_text_edit: Option<(CanvasLocalPt, &'a str, [u8; 4], f32, usize)>,
    pub active_text_preedit: Option<&'a str>,
    /// 正在内联重编辑的既有 `TextSticker` ID (渲染时跳过底层的旧文字副本, 防止叠画导致退格不可见).
    pub editing_text_item_id: Option<u64>,
    pub sticker_kind: StickerKind,
    pub sticker_color_idx: usize,
    pub sticker_pointer_mode: bool,
    pub emoji_selected: &'a str,
    pub emoji_size_idx: Option<usize>,
    pub emoji_size_pt: f32,
    pub emoji_search_query: &'a str,
    pub emoji_search_preedit: &'a str,
    pub emoji_search_focused: bool,
    pub emoji_picker_open: bool,
    pub mosaic_mode: MosaicMode,
    pub mosaic_block_idx: Option<usize>,
    pub mosaic_block_pt: u32,
    pub mosaic_brush_radius_pt: f32,
    pub highlight_rounded: bool,
    pub highlight_corner_radius_pt: f32,
    pub highlight_outline: bool,
    pub highlight_dim_alpha: u8,
    pub loupe_drag_mode: LoupeDragMode,
    pub loupe_zoom_idx: Option<usize>,
    pub loupe_zoom: f32,
    pub loupe_radius_pt: f32,
    pub loupe_border_idx: Option<usize>,
    pub loupe_border_pt: f32,
    pub shape_filled: bool,
    pub marker_color_idx: usize,
    pub marker_width_idx: Option<usize>,
    pub marker_width_pt: f32,
    pub marker_text_snap: bool,
    pub marker_hover_line: Option<CanvasBounds>,
    pub counter_next_number: u32,
    pub counter_color_idx: usize,
    pub counter_size_idx: Option<usize>,
    pub backdrop_style: BackdropStyle,
    pub backdrop_padding_pt: f32,
    pub backdrop_corner_radius_pt: f32,
    pub aspect_preset: AspectRatioPreset,
    pub aspect_menu_open: bool,
    pub aspect_editing_w: bool,
    pub aspect_editing_h: bool,
    pub aspect_width_input: &'a str,
    pub aspect_height_input: &'a str,
    pub external_names: &'a [String],
    pub hovered_toolbar: Option<ToolbarHit>,
    pub toolbar: &'a ToolbarLayout,
}

/// 8 个选区拉伸手柄 (返回手柄矩形列表, 供角 L 括号与边药丸绘制及拖拽点击测试共用).
#[must_use]
pub fn selection_handles(sel: PhysicalRect, scale: f64) -> [(HandleKind, PhysicalRect); 8] {
    let r = (7.5 * scale.clamp(1.0, 3.0)).round() as i32;
    let d = u32::try_from(r * 2 + 1).unwrap_or(15);
    let x1 = sel.x;
    let y1 = sel.y;
    let x2 = sel.x + i32::try_from(sel.w).unwrap_or(0);
    let y2 = sel.y + i32::try_from(sel.h).unwrap_or(0);
    let xm = (x1 + x2) / 2;
    let ym = (y1 + y2) / 2;
    let box_at = |cx: i32, cy: i32| PhysicalRect {
        x: cx - r,
        y: cy - r,
        w: d,
        h: d,
    };
    [
        (HandleKind::TopLeft, box_at(x1, y1)),
        (HandleKind::Top, box_at(xm, y1)),
        (HandleKind::TopRight, box_at(x2, y1)),
        (HandleKind::Right, box_at(x2, ym)),
        (HandleKind::BottomRight, box_at(x2, y2)),
        (HandleKind::Bottom, box_at(xm, y2)),
        (HandleKind::BottomLeft, box_at(x1, y2)),
        (HandleKind::Left, box_at(x1, ym)),
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandleKind {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

/// 将整个显示器的冻结画布渲染进 `softbuffer` 的 `0x00RRGGBB` 缓冲中.
pub fn render_overlay_frame(
    buf: &mut [u32],
    cache: &MonitorCanvasCache,
    state: &OverlayRenderState<'_>,
    scratch: &mut OverlayScratch,
) {
    let theme = PlatformTheme::native();
    let mon_w = cache.width_px;
    let mon_h = cache.height_px;
    let len = buf.len().min(cache.orig_argb.len());
    let s = state.scale.clamp(1.0, 3.0) as f32;

    let reveal_rect = if state.is_hovering {
        state.snapped_window
    } else {
        state.selection
    }
    .map(|r| r.clamp_to_bounds(mon_w, mon_h))
    .filter(|r| r.w > 0 && r.h > 0);

    let has_nonrect_mask = !state.is_hovering && !state.selection_shape.is_rect();
    if has_nonrect_mask && let Some(c) = reveal_rect {
        let _ = scratch.get_shape_mask(state.selection_shape, c.w, c.h, s);
    }
    let active_shape_mask: Option<&[u8]> = if has_nonrect_mask {
        scratch
            .cached_shape_mask
            .as_ref()
            .filter(|m| {
                reveal_rect.is_some_and(|c| {
                    m.width == c.w && m.height == c.h && &m.shape == state.selection_shape
                })
            })
            .map(|m| m.alpha.as_slice())
    } else {
        None
    };

    let has_loupe = !state.is_hovering
        && state
            .items
            .iter()
            .map(|it| &it.primitive)
            .chain(state.preview.iter())
            .any(|p| matches!(p, DrawPrimitive::MagnifierLoupe { .. }));
    let has_selection_effects = state.selection.is_some()
        && (!state.items.is_empty()
            || !state.preview.is_empty()
            || state.backdrop_style != BackdropStyle::None);

    let buf_ptr = buf.as_ptr() as usize;
    let cache_ptr = cache.orig_argb.as_ptr() as usize;
    scratch.active_cache_ptr = cache_ptr;
    scratch.cur_overlay_rects.clear();

    // 120Hz 增量局部脏区底板刷新: 当持久缓冲 `buf` 已存有上一帧且 8 点哨兵一致时,
    // 仅对上一帧叠加脏区 + 选区变化差集 (prev XOR cur) 局部恢复暗幕/亮区, 避免每帧全屏 4K 89 MB R/W 拷贝.
    let sentinel_now = sample_buf_sentinel(&buf[..len], mon_w, mon_h);
    let prev_state_idx = scratch.buf_states.iter().position(|st| {
        st.buf_ptr == buf_ptr
            && st.cache_ptr == cache_ptr
            && st.mon_w == mon_w
            && st.mon_h == mon_h
            && st.sentinel == sentinel_now
    });

    let mut did_incremental = false;
    if let Some(st_idx) = prev_state_idx {
        let prev = &scratch.buf_states[st_idx];
        let mut restore_rects: Vec<PhysicalRect> =
            Vec::with_capacity(prev.overlay_rects.len() + 12);
        restore_rects.extend_from_slice(&prev.overlay_rects);

        let needs_full_reveal_repaint = has_nonrect_mask
            || prev.had_nonrect_mask
            || has_selection_effects
            || prev.had_selection_effects;

        match (prev.reveal_rect, reveal_rect) {
            (Some(pr), Some(cr)) => {
                if needs_full_reveal_repaint {
                    if pr != cr {
                        push_rect_diff(&mut restore_rects, pr, cr);
                    }
                    restore_rects.push(cr);
                } else if pr != cr {
                    push_rect_diff(&mut restore_rects, pr, cr);
                    push_rect_diff(&mut restore_rects, cr, pr);
                }
            }
            (Some(pr), None) => restore_rects.push(pr),
            (None, Some(cr)) => restore_rects.push(cr),
            (None, None) => {}
        }

        let total_px = (mon_w as u64).saturating_mul(mon_h as u64);
        let dirty_px: u64 = restore_rects
            .iter()
            .map(|r| (r.w as u64).saturating_mul(r.h as u64))
            .sum();
        if total_px > 0 && dirty_px.saturating_mul(100) <= total_px.saturating_mul(65) {
            for clip in restore_rects {
                blit_dimmed_with_reveal_subrect(
                    &mut buf[..len],
                    &cache.orig_argb[..len],
                    mon_w,
                    mon_h,
                    clip,
                    reveal_rect,
                    active_shape_mask,
                );
            }
            did_incremental = true;
        }
    }

    if !did_incremental {
        // 多核单遍纯黑半透明暗幕 (50% 亮度, 零蓝偏) + 选区/异形蒙版/吸附窗原图无损揭示
        blit_dimmed_with_reveal_parallel(
            &mut buf[..len],
            &cache.orig_argb[..len],
            mon_w,
            reveal_rect,
            active_shape_mask,
        );
    }

    // 对选区执行马赛克像素块下采样 -> 局部聚光高亮 -> 局部聚光放大镜
    if let Some(sel) = state.selection {
        let clamped_sel = sel.clamp_to_bounds(mon_w, mon_h);
        if clamped_sel.w > 0 && clamped_sel.h > 0 {
            for prim in state
                .items
                .iter()
                .map(|it| &it.primitive)
                .chain(state.preview.iter())
            {
                apply_mosaic_to_argb(buf, &cache.orig_argb, mon_w, mon_h, clamped_sel, prim);
            }

            let has_highlight = state
                .items
                .iter()
                .map(|it| &it.primitive)
                .chain(state.preview.iter())
                .any(|p| matches!(p, DrawPrimitive::SpotlightHighlight { .. }));
            if has_highlight {
                let highlights: Vec<HighlightBox> = state
                    .items
                    .iter()
                    .map(|it| &it.primitive)
                    .chain(state.preview.iter())
                    .filter_map(|p| match *p {
                        DrawPrimitive::SpotlightHighlight {
                            x,
                            y,
                            w,
                            h,
                            corner_radius_px,
                            dim_alpha,
                            show_outline,
                        } => Some(HighlightBox {
                            x,
                            y,
                            w,
                            h,
                            radius: corner_radius_px,
                            dim_alpha,
                            show_outline,
                        }),
                        _ => None,
                    })
                    .collect();
                if !highlights.is_empty() {
                    apply_spotlight_highlights_argb_parallel(
                        buf,
                        mon_w,
                        clamped_sel,
                        &highlights,
                        active_shape_mask,
                    );
                }
            }

            if has_loupe {
                apply_spotlight_loupes_argb(
                    buf,
                    mon_w,
                    clamped_sel,
                    state.items,
                    state.preview,
                    s,
                    &mut scratch.loupe_src,
                    active_shape_mask,
                );
            }
        }
    }

    // 预计算悬浮毛玻璃面板位置 (选区靠顶时向内右下双轴退让, 永不遮挡边框与左上角手柄)
    let hud_strings = ShortcutHudStrings::for_locale(state.locale);
    let badge_info = if state.is_hovering {
        state.snapped_window.map(|win| {
            let base = match state.snapped_app_name {
                Some(name) if !name.trim().is_empty() => {
                    format!("{} · {} × {}", truncate_name(name.trim(), 22), win.w, win.h)
                }
                _ => format!("{} × {}", win.w, win.h),
            };
            let label = if state.snap_detect_mode == SnapDetectMode::Element {
                let tag = if state.ax_trusted {
                    hud_strings.mode_element
                } else {
                    hud_strings.mode_element_need_ax
                };
                format!("{tag} · {base}")
            } else {
                base
            };
            (win, label, false)
        })
    } else {
        state.selection.map(|sel| {
            let label = if let Some((idx1, total)) = state.history_indicator {
                format!(
                    "{} {idx1}/{total} · {} × {}",
                    hud_strings.history_prefix, sel.w, sel.h
                )
            } else {
                format!("{} × {}", sel.w, sel.h)
            };
            (sel, label, true)
        })
    };

    let badge_layout = badge_info.as_ref().map(|(rect, label, mono)| {
        let font_px = 11.5 * s;
        let (tw, th) = TextEngine::global().measure(label, font_px, *mono);
        let pad_x = 10.0 * s;
        let pad_y = 5.0 * s;
        let bw = (tw + pad_x * 2.0).ceil() as u32;
        let bh = (th + pad_y * 2.0).ceil() as u32;
        let max_bx =
            (i32::try_from(mon_w).unwrap_or(0) - i32::try_from(bw).unwrap_or(0) - 6).max(6);
        let max_by =
            (i32::try_from(mon_h).unwrap_or(0) - i32::try_from(bh).unwrap_or(0) - 6).max(6);
        let (bx, by) = if rect.y >= i32::try_from(bh).unwrap_or(0) + (12.0 * s) as i32 {
            (
                rect.x.clamp(6, max_bx),
                rect.y - i32::try_from(bh).unwrap_or(0) - (10.0 * s) as i32,
            )
        } else {
            (
                (rect.x + (12.0 * s) as i32).clamp(6, max_bx),
                (rect.y + (10.0 * s) as i32).clamp(6, max_by),
            )
        };
        (
            PhysicalRect {
                x: bx,
                y: by,
                w: bw,
                h: bh,
            },
            label.as_str(),
            *mono,
            font_px,
        )
    });

    let mag_focus = state.magnifier_focus.or(state.cursor_px);
    let magnifier_box = if state.show_magnifier {
        mag_focus.and_then(|c| {
            compute_magnifier_card(mon_w, mon_h, c, state.scale, state.magnifier_zoom_idx)
        })
    } else {
        None
    };

    let tooltip_layout = if !state.is_hovering && state.show_tooltip {
        compute_tooltip_layout(state, mon_w, mon_h, s)
    } else {
        None
    };

    let blur_r = (theme.blur_radius_pt * s).round() as i32;

    // 1. 选区矢量图元 + 实时虚线预览 + 多选标注编辑框 + 实时输入中文字 (仅在最小脏矩形 Subrect 内光栅化, 消除 4K 全屏重绘开销)
    if let Some(sel) = state.selection
        && let Some(dirty_rect) = compute_annotation_dirty_rect(sel, state, s)
    {
        let pad = (24.0 * s).ceil() as i32;
        let v4 = V4UiStrings::for_locale(state.locale);
        scratch.render_subrect(buf, mon_w, mon_h, dirty_rect, pad, |sel_pm, local_dirty| {
            let local_sel = PhysicalRect {
                x: sel.x - (dirty_rect.x - local_dirty.x),
                y: sel.y - (dirty_rect.y - local_dirty.y),
                w: sel.w,
                h: sel.h,
            };
            if let Some(hb) = state.marker_hover_line {
                let c = ARROW_PALETTE
                    .get(state.marker_color_idx)
                    .copied()
                    .unwrap_or(ARROW_PALETTE[0]);
                let hx = local_sel.x as f32 + hb.min_x;
                let hy = local_sel.y as f32 + hb.min_y;
                let hw = hb.width().max(4.0);
                let hh = hb.height().max(4.0);
                let r = (hh * 0.20).clamp(2.5, 10.0);
                if let Some(path) = rounded_rect_path(hx, hy, hw, hh, r) {
                    fill_solid_path(sel_pm, &path, [c[0], c[1], c[2], 30]);
                }
                stroke_rounded_rect(
                    sel_pm,
                    hx,
                    hy,
                    hw,
                    hh,
                    r,
                    [c[0], c[1], c[2], 145],
                    (1.25 * s).max(1.0),
                );
            }
            for item in state.items {
                if state.editing_text_item_id == Some(item.id) {
                    continue;
                }
                draw_vector_primitive(sel_pm, local_sel, &item.primitive);
            }
            for prim in state.preview {
                draw_vector_primitive(sel_pm, local_sel, prim);
                draw_mosaic_live_preview_outline(sel_pm, local_sel, prim, s, &theme);
                draw_highlight_live_preview_outline(sel_pm, local_sel, prim, s);
            }
            if let Some((tpos, tstr, tcol, tfpx, tcur)) = state.active_text_edit {
                draw_text_sticker(
                    sel_pm,
                    CanvasLocalPt {
                        x: local_sel.x as f32 + tpos.x,
                        y: local_sel.y as f32 + tpos.y,
                    },
                    tstr,
                    state.active_text_preedit,
                    tcol,
                    tfpx,
                    true,
                    Some(tcur),
                    Some(v4.text_placeholder),
                );
            }
            // 将标注与编辑中占位文本严格裁切到选区边界内 (与导出所见即所得一致)
            clip_pixmap_to_rect(sel_pm, local_sel);
            if state.backdrop_style == BackdropStyle::None {
                draw_selected_annotation_overlays(
                    sel_pm,
                    local_sel,
                    state.items,
                    state.selected_ids,
                    state.editing_text_item_id,
                    state.marquee_local,
                    s,
                    &theme,
                );
            }
        });
    }

    // 1b. 若开启「显示捕获的鼠标指针」, 所见即所得叠加冻结帧捕获光标箭头
    if let Some(c_px) = state.captured_cursor_px
        && c_px.x >= 0
        && c_px.y >= 0
        && c_px.x < i32::try_from(mon_w).unwrap_or(0)
        && c_px.y < i32::try_from(mon_h).unwrap_or(0)
    {
        let cw = (24.0 * s).ceil() as u32;
        let ch = (28.0 * s).ceil() as u32;
        let c_rect = PhysicalRect {
            x: c_px.x,
            y: c_px.y,
            w: cw,
            h: ch,
        };
        scratch.render_subrect(
            buf,
            mon_w,
            mon_h,
            c_rect,
            (6.0 * s).ceil() as i32,
            |pm, lr| {
                draw_captured_cursor_arrow(pm, lr.x as f32, lr.y as f32, s);
            },
        );
    }

    // 1c. 若启用背景美化 (`Backdrop`), 所见即所得实时渲染外扩背景、柔和投影与前景圆角/异形合成
    let live_backdrop_rect = if !state.is_hovering
        && state.backdrop_style != BackdropStyle::None
        && let Some(sel) = state.selection
    {
        let clamped_sel = sel.clamp_to_bounds(mon_w, mon_h);
        let bd_cfg = crate::plugin::backdrop::BackdropConfig {
            style: state.backdrop_style,
            padding_pt: state.backdrop_padding_pt,
            corner_radius_pt: state.backdrop_corner_radius_pt,
            scale: s,
        };
        let fg_need = (clamped_sel.w as usize).saturating_mul(clamped_sel.h as usize);
        scratch.backdrop_fg.ensure_len(fg_need);
        let OverlayScratch {
            backdrop_fg,
            cached_shape_mask,
            cur_overlay_rects,
            ..
        } = scratch;
        let backdrop_shape_mask: Option<&[u8]> = if has_nonrect_mask {
            cached_shape_mask
                .as_ref()
                .filter(|m| {
                    m.width == clamped_sel.w
                        && m.height == clamped_sel.h
                        && &m.shape == state.selection_shape
                })
                .map(|m| m.alpha.as_slice())
        } else {
            None
        };
        let vis = crate::plugin::backdrop::render_backdrop_preview_argb(
            buf,
            mon_w,
            mon_h,
            clamped_sel,
            &bd_cfg,
            backdrop_shape_mask,
            backdrop_fg.as_mut_slice(),
        );
        if let Some(vr) = vis
            && vr.w > 0
            && vr.h > 0
        {
            cur_overlay_rects.push(vr);
        }
        vis
    } else {
        None
    };

    // 1d. 若背景美化已绘制, 将选中标注虚线框与操作手柄叠绘于背景卡之上避免被遮挡
    if live_backdrop_rect.is_some()
        && let Some(sel) = state.selection
        && (!state.selected_ids.is_empty() || state.marquee_local.is_some())
        && let Some(dirty_rect) = compute_annotation_dirty_rect(sel, state, s)
    {
        let pad = (24.0 * s).ceil() as i32;
        scratch.render_subrect(buf, mon_w, mon_h, dirty_rect, pad, |sel_pm, local_dirty| {
            let local_sel = PhysicalRect {
                x: sel.x - (dirty_rect.x - local_dirty.x),
                y: sel.y - (dirty_rect.y - local_dirty.y),
                w: sel.w,
                h: sel.h,
            };
            draw_selected_annotation_overlays(
                sel_pm,
                local_sel,
                state.items,
                state.selected_ids,
                state.editing_text_item_id,
                state.marquee_local,
                s,
                &theme,
            );
        });
    }

    // 2. macOS 原生黑白交替 4pt 虚线选区轮廓 / 异形矢量描边 / 区分物理屏幕形状的窗口吸附边框
    if state.is_hovering {
        if let Some(win) = state.snapped_window {
            draw_window_snap_highlight(
                buf,
                &cache.orig_argb,
                scratch,
                mon_w,
                mon_h,
                win,
                s,
                state.display_corner_radius_pt,
                state.snap_detect_mode == SnapDetectMode::Element,
                &theme,
            );
            let outer_pad = (6.0 * s).ceil() as i32;
            let inner_pad = (6.0 * s).ceil() as i32;
            push_rect_border_strips(
                &mut scratch.cur_overlay_rects,
                win.clamp_to_bounds(mon_w, mon_h),
                outer_pad,
                inner_pad,
                mon_w,
                mon_h,
            );
            // 记录四角圆弧外暗角补丁方块, 确保退出悬停或切换窗口时四角零残影
            let c_sz = (36.0 * s).ceil() as u32;
            let w_clamped = win.clamp_to_bounds(mon_w, mon_h);
            let wx2 = w_clamped
                .x
                .saturating_add(i32::try_from(w_clamped.w).unwrap_or(0));
            let wy2 = w_clamped
                .y
                .saturating_add(i32::try_from(w_clamped.h).unwrap_or(0));
            let c_i = i32::try_from(c_sz).unwrap_or(0);
            for corner in [
                PhysicalRect {
                    x: w_clamped.x,
                    y: w_clamped.y,
                    w: c_sz,
                    h: c_sz,
                },
                PhysicalRect {
                    x: wx2 - c_i,
                    y: w_clamped.y,
                    w: c_sz,
                    h: c_sz,
                },
                PhysicalRect {
                    x: w_clamped.x,
                    y: wy2 - c_i,
                    w: c_sz,
                    h: c_sz,
                },
                PhysicalRect {
                    x: wx2 - c_i,
                    y: wy2 - c_i,
                    w: c_sz,
                    h: c_sz,
                },
            ] {
                let cc = corner.clamp_to_bounds(mon_w, mon_h);
                scratch.record_overlay_rect(cc);
            }
        }
    } else if let Some(sel) = state.selection {
        if let Some(bd_r) = live_backdrop_rect {
            // 背景美化预览开启时, 虚线框标记最终导出画布外框, 保持内部截图卡片圆角/异形与投影清晰无遮挡
            draw_dashed_rect_direct(buf, mon_w, mon_h, bd_r, s);
            let bpad = (4.0 * s).ceil() as i32;
            push_rect_border_strips(
                &mut scratch.cur_overlay_rects,
                bd_r.clamp_to_bounds(mon_w, mon_h),
                bpad,
                bpad,
                mon_w,
                mon_h,
            );
        } else {
            match state.selection_shape {
                SelectionShape::Rect | SelectionShape::Text(_) => {
                    draw_dashed_rect_direct(buf, mon_w, mon_h, sel, s);
                    let bpad = (4.0 * s).ceil() as i32;
                    push_rect_border_strips(
                        &mut scratch.cur_overlay_rects,
                        sel.clamp_to_bounds(mon_w, mon_h),
                        bpad,
                        bpad,
                        mon_w,
                        mon_h,
                    );
                }
                _ => {
                    draw_dashed_shape_outline(
                        buf,
                        scratch,
                        mon_w,
                        mon_h,
                        sel,
                        state.selection_shape,
                        s,
                    );
                    let exp = expand_rect_clamped(sel, (8.0 * s).ceil() as i32, mon_w, mon_h);
                    scratch.record_overlay_rect(exp);
                }
            }
        }

        // 未激活画图工具 (或切换形状/比例) 时绘制现代圆角 L 形角标与侧边药丸手柄
        if state.active_tool.is_none()
            || matches!(
                state.active_tool,
                Some(ActiveTool::Shape | ActiveTool::Aspect)
            )
        {
            let pad = (10.0 * s).ceil() as i32;
            for (kind, handle) in selection_handles(sel, state.scale) {
                scratch.render_subrect(buf, mon_w, mon_h, handle, pad, |h_pm, lh| {
                    draw_selection_handle_glyph(h_pm, lh, kind, s);
                });
            }
        }

        // 马赛克笔刷悬停圆环提示 (有界圆环 subrect)
        if state.active_tool == Some(ActiveTool::Mosaic)
            && state.mosaic_mode == MosaicMode::Brush
            && let Some(cursor) = state.cursor_px
            && sel.contains(cursor)
        {
            let r = (state.mosaic_brush_radius_pt * s).max(4.0);
            let ri = r.ceil() as i32 + (4.0 * s).ceil() as i32;
            let ring_rect = PhysicalRect {
                x: cursor.x - ri,
                y: cursor.y - ri,
                w: u32::try_from(ri * 2 + 1).unwrap_or(1),
                h: u32::try_from(ri * 2 + 1).unwrap_or(1),
            };
            scratch.render_subrect(buf, mon_w, mon_h, ring_rect, 2, |r_pm, lr| {
                let cx = lr.x as f32 + ri as f32 + 0.5;
                let cy = lr.y as f32 + ri as f32 + 0.5;
                draw_circle_stroke(r_pm, cx, cy, r, [0, 0, 0, 160], 2.2 * s);
                draw_circle_stroke(r_pm, cx, cy, r, [255, 255, 255, 235], 1.2 * s);
            });
        }

        // 3. 主/次工具栏: 毛玻璃背板 + 有界合集 subrect 光栅化
        if let Some(main_r) = state.toolbar.main_rect {
            apply_frosted_backdrop(
                buf,
                mon_w,
                mon_h,
                main_r,
                theme.toolbar_radius_pt * s,
                blur_r,
                theme.panel_tint,
                scratch,
            );
            if let Some(sub_r) = state.toolbar.sub_rect {
                apply_frosted_backdrop(
                    buf,
                    mon_w,
                    mon_h,
                    sub_r,
                    theme.sub_radius_pt * s,
                    blur_r,
                    theme.sub_panel_tint,
                    scratch,
                );
            }
            if let Some(ab_r) = state.toolbar.aspect_bar_rect {
                apply_frosted_backdrop(
                    buf,
                    mon_w,
                    mon_h,
                    ab_r,
                    theme.sub_radius_pt * s,
                    blur_r,
                    theme.sub_panel_tint,
                    scratch,
                );
            }
            if let Some(am_r) = state.toolbar.aspect_menu_rect {
                apply_frosted_backdrop(
                    buf,
                    mon_w,
                    mon_h,
                    am_r,
                    theme.sub_radius_pt * s,
                    blur_r,
                    theme.sub_panel_tint,
                    scratch,
                );
            }
            let merge_rect = |a: PhysicalRect, b: PhysicalRect| -> PhysicalRect {
                let x1 = a.x.min(b.x);
                let y1 = a.y.min(b.y);
                let x2 = (a.x + i32::try_from(a.w).unwrap_or(0))
                    .max(b.x + i32::try_from(b.w).unwrap_or(0));
                let y2 = (a.y + i32::try_from(a.h).unwrap_or(0))
                    .max(b.y + i32::try_from(b.h).unwrap_or(0));
                PhysicalRect {
                    x: x1,
                    y: y1,
                    w: u32::try_from((x2 - x1).max(1)).unwrap_or(1),
                    h: u32::try_from((y2 - y1).max(1)).unwrap_or(1),
                }
            };
            let mut union_r = main_r;
            if let Some(sub_r) = state.toolbar.sub_rect {
                union_r = merge_rect(union_r, sub_r);
            }
            if let Some(ab_r) = state.toolbar.aspect_bar_rect {
                union_r = merge_rect(union_r, ab_r);
            }
            if let Some(am_r) = state.toolbar.aspect_menu_rect {
                union_r = merge_rect(union_r, am_r);
            }
            scratch.render_subrect(
                buf,
                mon_w,
                mon_h,
                union_r,
                (12.0 * s).ceil() as i32,
                |tb_pm, local_union| {
                    let origin = PhysicalPx {
                        x: union_r.x - local_union.x,
                        y: union_r.y - local_union.y,
                    };
                    draw_toolbar(tb_pm, state, s, &theme, origin);
                },
            );
            if let Some(ep) = &state.toolbar.emoji_picker
                && let Some(pop_r) = ep.popover_rect
            {
                apply_frosted_backdrop(
                    buf,
                    mon_w,
                    mon_h,
                    pop_r,
                    theme.toolbar_radius_pt * s,
                    blur_r,
                    theme.panel_tint,
                    scratch,
                );
                scratch.render_subrect(
                    buf,
                    mon_w,
                    mon_h,
                    pop_r,
                    (12.0 * s).ceil() as i32,
                    |ep_pm, local_pop| {
                        let origin = PhysicalPx {
                            x: pop_r.x - local_pop.x,
                            y: pop_r.y - local_pop.y,
                        };
                        draw_emoji_picker_popover(ep_pm, state, ep, s, &theme, origin);
                    },
                );
            }
            if let Some(vb) = &state.toolbar.variant_bar {
                apply_frosted_backdrop(
                    buf,
                    mon_w,
                    mon_h,
                    vb.bar_rect,
                    theme.sub_radius_pt * s,
                    blur_r,
                    theme.sub_panel_tint,
                    scratch,
                );
                scratch.render_subrect(
                    buf,
                    mon_w,
                    mon_h,
                    vb.bar_rect,
                    (10.0 * s).ceil() as i32,
                    |vb_pm, local_bar| {
                        let vb_origin = PhysicalPx {
                            x: vb.bar_rect.x - local_bar.x,
                            y: vb.bar_rect.y - local_bar.y,
                        };
                        draw_element_variant_bar(vb_pm, state, vb, s, &theme, vb_origin);
                    },
                );
            }
        }
    }

    // 4. 全屏十字准星直写 (`O(W + H)`)
    if state.show_crosshair
        && let Some(cursor) = state.cursor_px
    {
        draw_crosshair_direct(buf, cursor, mon_w, mon_h, s);
        let ch_pad = (4.0 * s).ceil() as i32;
        let ch_span = u32::try_from(ch_pad * 2 + 1).unwrap_or(1);
        scratch.record_overlay_rect(
            PhysicalRect {
                x: 0,
                y: cursor.y.saturating_sub(ch_pad),
                w: mon_w,
                h: ch_span,
            }
            .clamp_to_bounds(mon_w, mon_h),
        );
        scratch.record_overlay_rect(
            PhysicalRect {
                x: cursor.x.saturating_sub(ch_pad),
                y: 0,
                w: ch_span,
                h: mon_h,
            }
            .clamp_to_bounds(mon_w, mon_h),
        );
    }

    // 5. 悬停角落 `⌘, 设置` 入口胶囊与智能避让辅助快捷键悬浮卡片
    let settings_rect_opt = if state.is_hovering {
        compute_hover_settings_rect(
            state.locale,
            mon_w,
            mon_h,
            state.scale,
            state.display_corner_radius_pt,
            state.show_hover_settings_hint,
        )
    } else {
        None
    };

    if state.is_hovering
        && state.show_shortcut_hud
        && let Some(hud_layout) = compute_shortcut_hud_layout(
            state,
            mon_w,
            mon_h,
            s,
            hud_strings,
            magnifier_box.as_ref().map(|m| m.card_rect),
            badge_layout.as_ref().map(|b| b.0),
            settings_rect_opt,
        )
    {
        apply_frosted_backdrop(
            buf,
            mon_w,
            mon_h,
            hud_layout.rect,
            10.0 * s,
            blur_r,
            [16, 16, 20, 206],
            scratch,
        );
        scratch.render_subrect(
            buf,
            mon_w,
            mon_h,
            hud_layout.rect,
            (8.0 * s).ceil() as i32,
            |hud_pm, local_r| {
                draw_shortcut_hud_card(hud_pm, local_r, &hud_layout, s, &theme);
            },
        );
    }

    if let Some(settings_r) = settings_rect_opt {
        let hovered = state.hovered_toolbar == Some(ToolbarHit::HoverSettings);
        let tint = if hovered {
            [52, 54, 62, 224]
        } else {
            [26, 26, 30, 198]
        };
        let rad = 9.0 * s;
        apply_frosted_backdrop(
            buf,
            mon_w,
            mon_h,
            settings_r,
            rad,
            (blur_r / 2).max(3),
            tint,
            scratch,
        );
        scratch.render_subrect(
            buf,
            mon_w,
            mon_h,
            settings_r,
            (8.0 * s).ceil() as i32,
            |top_pm, local_rect| {
                draw_panel_chrome(top_pm, local_rect, rad, &theme, true);
                let txt = UiStrings::for_locale(state.locale).hover_settings_chip;
                draw_centered_text(
                    top_pm,
                    local_rect,
                    txt,
                    11.0 * s,
                    [240, 242, 246, 255],
                    false,
                );
            },
        );
    }

    // 5. 顶层浮动 HUD Pass: 尺寸/应用名徽章、Tooltip、放大镜全部位于选区框线与十字准星之上
    if let Some((b_rect, label, mono, font_px)) = &badge_layout {
        apply_frosted_backdrop(
            buf,
            mon_w,
            mon_h,
            *b_rect,
            theme.badge_radius_pt * s,
            blur_r,
            [24, 24, 28, 200],
            scratch,
        );
        scratch.render_subrect(
            buf,
            mon_w,
            mon_h,
            *b_rect,
            (8.0 * s).ceil() as i32,
            |top_pm, local_rect| {
                draw_panel_chrome(top_pm, local_rect, theme.badge_radius_pt * s, &theme, false);
                draw_centered_text(
                    top_pm,
                    local_rect,
                    label,
                    *font_px,
                    [245, 245, 247, 255],
                    *mono,
                );
            },
        );
    }

    if !state.is_hovering
        && state.selection.is_some()
        && let Some((tt_rect, tt_text)) = &tooltip_layout
    {
        apply_frosted_backdrop(
            buf,
            mon_w,
            mon_h,
            *tt_rect,
            6.5 * s,
            (blur_r / 2).max(2),
            theme.tooltip_tint,
            scratch,
        );
        scratch.render_subrect(
            buf,
            mon_w,
            mon_h,
            *tt_rect,
            (12.0 * s).ceil() as i32,
            |top_pm, local_rect| {
                draw_panel_chrome(top_pm, local_rect, 6.5 * s, &theme, true);
                draw_centered_text(
                    top_pm,
                    local_rect,
                    tt_text,
                    11.0 * s,
                    [245, 245, 247, 255],
                    false,
                );
            },
        );
    }

    if let Some(mag) = &magnifier_box
        && let Some(cursor) = mag_focus
    {
        apply_frosted_backdrop(
            buf,
            mon_w,
            mon_h,
            mag.card_rect,
            theme.magnifier_radius_pt * s,
            blur_r,
            [22, 22, 26, 214],
            scratch,
        );
        draw_magnifier_pixels(buf, &cache.orig_argb, mon_w, mon_h, cursor, mag);

        let mw = i32::try_from(mon_w).unwrap_or(0);
        let mh = i32::try_from(mon_h).unwrap_or(0);
        let sample = if cursor.x >= 0 && cursor.x < mw && cursor.y >= 0 && cursor.y < mh {
            cache.orig_argb[(cursor.y as usize) * (mon_w as usize) + (cursor.x as usize)]
        } else {
            0
        };
        let sample_rgb = [
            ((sample >> 16) & 0xff) as u8,
            ((sample >> 8) & 0xff) as u8,
            (sample & 0xff) as u8,
        ];
        let grid_dx = mag.grid_rect.x - mag.card_rect.x;
        let grid_dy = mag.grid_rect.y - mag.card_rect.y;
        scratch.render_subrect(
            buf,
            mon_w,
            mon_h,
            mag.card_rect,
            (12.0 * s).ceil() as i32,
            |top_pm, local_card_rect| {
                let local_grid_rect = PhysicalRect {
                    x: local_card_rect.x + grid_dx,
                    y: local_card_rect.y + grid_dy,
                    w: mag.grid_rect.w,
                    h: mag.grid_rect.h,
                };
                draw_magnifier_overlay(
                    top_pm,
                    cursor,
                    sample_rgb,
                    local_card_rect,
                    local_grid_rect,
                    mag.fov_label,
                    s,
                    &theme,
                );
            },
        );
    }

    // 记录本帧持久缓冲状态与 8 点哨兵, 供下一帧 120Hz 增量局部刷新复用
    let next_sentinel = sample_buf_sentinel(&buf[..len], mon_w, mon_h);
    let recorded_rects = std::mem::take(&mut scratch.cur_overlay_rects);
    if let Some(slot) = scratch
        .buf_states
        .iter_mut()
        .find(|st| st.buf_ptr == buf_ptr)
    {
        slot.cache_ptr = cache_ptr;
        slot.mon_w = mon_w;
        slot.mon_h = mon_h;
        slot.reveal_rect = reveal_rect;
        slot.had_nonrect_mask = has_nonrect_mask;
        slot.had_selection_effects = has_selection_effects;
        slot.overlay_rects = recorded_rects;
        slot.sentinel = next_sentinel;
    } else {
        if scratch.buf_states.len() >= 4 {
            scratch.buf_states.remove(0);
        }
        scratch.buf_states.push(BufBaseState {
            buf_ptr,
            cache_ptr,
            mon_w,
            mon_h,
            reveal_rect,
            had_nonrect_mask: has_nonrect_mask,
            had_selection_effects: has_selection_effects,
            overlay_rects: recorded_rects,
            sentinel: next_sentinel,
        });
    }
}

/// 将选区裁剪并合成全部标注 (支持多形状透明 PNG 与捕获光标合成输出).
#[must_use]
pub fn export_selection_rgba(
    snap: &MonitorSnapshot,
    selection: PhysicalRect,
    items: &[AnnotationItem],
    shape: &SelectionShape,
    captured_cursor: Option<CanvasLocalPt>,
    scale: f32,
) -> (u32, u32, Vec<u8>) {
    let sel = selection.clamp_to_bounds(snap.meta.width_px, snap.meta.height_px);
    if sel.w == 0 || sel.h == 0 {
        return (1, 1, vec![0, 0, 0, 255]);
    }
    let out_w = sel.w;
    let out_h = sel.h;
    let mut out_rgba = vec![0_u8; (out_w as usize) * (out_h as usize) * 4];
    let src_stride = (snap.meta.width_px as usize) * 4;
    let dst_stride = (out_w as usize) * 4;

    for row in 0..(out_h as usize) {
        let src_y = (sel.y as usize) + row;
        let src_start = src_y * src_stride + (sel.x as usize) * 4;
        let dst_start = row * dst_stride;
        out_rgba[dst_start..dst_start + dst_stride]
            .copy_from_slice(&snap.rgba[src_start..src_start + dst_stride]);
    }

    composite_crop_rgba(
        &mut out_rgba,
        out_w,
        out_h,
        items,
        shape,
        captured_cursor,
        scale,
    );
    (out_w, out_h, out_rgba)
}

/// 从 `MonitorCanvasCache` 按选区裁剪并合成标注 (交互模式释放原始整屏 RGBA 缓冲后使用).
#[must_use]
pub fn export_selection_rgba_from_cache(
    cache: &MonitorCanvasCache,
    selection: PhysicalRect,
    items: &[AnnotationItem],
    shape: &SelectionShape,
    captured_cursor: Option<CanvasLocalPt>,
    scale: f32,
) -> (u32, u32, Vec<u8>) {
    let sel = selection.clamp_to_bounds(cache.width_px, cache.height_px);
    if sel.w == 0 || sel.h == 0 {
        return (1, 1, vec![0, 0, 0, 255]);
    }
    let out_w = sel.w;
    let out_h = sel.h;
    let mut out_rgba = vec![0_u8; (out_w as usize) * (out_h as usize) * 4];
    let src_stride = cache.width_px as usize;
    let dst_stride = (out_w as usize) * 4;

    for row in 0..(out_h as usize) {
        let src_start = ((sel.y as usize) + row) * src_stride + (sel.x as usize);
        let dst_start = row * dst_stride;
        let src_row = &cache.orig_argb[src_start..src_start + (out_w as usize)];
        let dst_row = &mut out_rgba[dst_start..dst_start + dst_stride];
        for (dst, &px) in dst_row
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(src_row.iter())
        {
            dst[0] = ((px >> 16) & 0xff) as u8;
            dst[1] = ((px >> 8) & 0xff) as u8;
            dst[2] = (px & 0xff) as u8;
            dst[3] = 255;
        }
    }

    composite_crop_rgba(
        &mut out_rgba,
        out_w,
        out_h,
        items,
        shape,
        captured_cursor,
        scale,
    );
    (out_w, out_h, out_rgba)
}

pub fn composite_crop_rgba(
    out_rgba: &mut [u8],
    out_w: u32,
    out_h: u32,
    items: &[AnnotationItem],
    shape: &SelectionShape,
    captured_cursor: Option<CanvasLocalPt>,
    scale: f32,
) {
    if !items.is_empty() {
        // 1. 先就地执行所有马赛克像素块下采样 (直接采样原始局部像素)
        let has_mosaic = items.iter().any(|it| {
            matches!(
                it.primitive,
                DrawPrimitive::PixelateRect { .. } | DrawPrimitive::PixelateStroke { .. }
            )
        });
        if has_mosaic {
            let frozen_crop = ScratchBytes::from_slice_for_export(out_rgba);
            let mut row_pts = Vec::new();
            for item in items {
                apply_mosaic_to_crop_rgba(
                    out_rgba,
                    &frozen_crop,
                    out_w,
                    out_h,
                    &item.primitive,
                    &mut row_pts,
                );
            }
        }

        // 2. 局部聚光高亮 (`SpotlightHighlight`): 多核并行压暗非高亮区, 框内保持 100% 原始亮度
        apply_spotlight_highlights_rgba_parallel(out_rgba, out_w, out_h, items);

        // 3. 局部聚光放大镜光学合成 (镜外 72%, 镜内 100% 双线性放大+白环+阴影)
        let has_loupe = items
            .iter()
            .any(|it| matches!(it.primitive, DrawPrimitive::MagnifierLoupe { .. }));
        if has_loupe {
            apply_spotlight_loupes_rgba(out_rgba, out_w, out_h, items);
        }

        // 4. 用 tiny-skia 叠加全部矢量/文字/贴纸/Emoji 图元 (选区相对坐标原点 0,0)
        let has_vectors = items.iter().any(|it| {
            matches!(
                it.primitive,
                DrawPrimitive::Arrow { .. }
                    | DrawPrimitive::ShapeAnnotate { .. }
                    | DrawPrimitive::MarkerStroke { .. }
                    | DrawPrimitive::StepCounter { .. }
                    | DrawPrimitive::TextSticker { .. }
                    | DrawPrimitive::CalloutSticker { .. }
                    | DrawPrimitive::EmojiSticker { .. }
            )
        });
        if has_vectors && let Some(mut pm) = tiny_skia::Pixmap::new(out_w, out_h) {
            let local_origin = PhysicalRect {
                x: 0,
                y: 0,
                w: out_w,
                h: out_h,
            };
            for item in items {
                draw_vector_primitive(&mut pm.as_mut(), local_origin, &item.primitive);
            }
            blend_pixmap_onto_rgba(out_rgba, out_w, out_h, pm.data(), 0, 0, out_w, out_h);
        }
    }

    // 4b. 若开启「显示捕获的鼠标指针」, 在小包围盒内渲染高质量矢量光标并合成
    if let Some(cursor_pt) = captured_cursor {
        let pad = (6.0 * scale).ceil();
        let x1 = (cursor_pt.x - pad).floor().max(0.0) as i32;
        let y1 = (cursor_pt.y - pad).floor().max(0.0) as i32;
        let x2 = (cursor_pt.x + 26.0 * scale + pad).ceil().min(out_w as f32) as i32;
        let y2 = (cursor_pt.y + 30.0 * scale + pad).ceil().min(out_h as f32) as i32;
        if x2 > x1 && y2 > y1 {
            let sw = (x2 - x1) as u32;
            let sh = (y2 - y1) as u32;
            if let Some(mut pm) = tiny_skia::Pixmap::new(sw, sh) {
                draw_captured_cursor_arrow(
                    &mut pm.as_mut(),
                    cursor_pt.x - x1 as f32,
                    cursor_pt.y - y1 as f32,
                    scale,
                );
                blend_pixmap_onto_rgba(out_rgba, out_w, out_h, pm.data(), x1, y1, sw, sh);
            }
        }
    }

    // 5. 若为异形选区 (圆角/椭圆/云朵/邮票/自定义文字), 裁出透明 PNG 通道 (`alpha = 0` 区域预清空 RGB 防泄漏)
    if shape.has_transparent_alpha() {
        let mask = ShapeMask::rasterize(shape, out_w, out_h, scale);
        mask.apply_to_rgba(out_rgba);
    }
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn blend_pixmap_span(dst_span: &mut [u8], src_span: &[u8]) {
    for (d_blk, s_blk) in dst_span.chunks_mut(32).zip(src_span.chunks(32)) {
        if s_blk.iter().all(|&b| b == 0) {
            continue;
        }
        for (dp, sp) in d_blk
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(s_blk.as_chunks::<4>().0.iter())
        {
            let sa = u16::from(sp[3]);
            if sa == 0 {
                continue;
            }
            if sa == 255 {
                dp[0] = sp[0];
                dp[1] = sp[1];
                dp[2] = sp[2];
                dp[3] = 255;
            } else {
                let inv = 255 - sa;
                let unmul = |c: u8| -> u8 { ((u16::from(c) * 255) / sa).min(255) as u8 };
                let sr = unmul(sp[0]);
                let sg = unmul(sp[1]);
                let sb = unmul(sp[2]);
                dp[0] = ((u16::from(sr) * sa + u16::from(dp[0]) * inv) / 255).min(255) as u8;
                dp[1] = ((u16::from(sg) * sa + u16::from(dp[1]) * inv) / 255).min(255) as u8;
                dp[2] = ((u16::from(sb) * sa + u16::from(dp[2]) * inv) / 255).min(255) as u8;
                dp[3] = 255;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn blend_pixmap_onto_rgba(
    out_rgba: &mut [u8],
    out_w: u32,
    out_h: u32,
    pm_data: &[u8],
    dx: i32,
    dy: i32,
    pm_w: u32,
    pm_h: u32,
) {
    let x_start = dx.max(0) as u32;
    let y_start = dy.max(0) as u32;
    let x_end = (dx + i32::try_from(pm_w).unwrap_or(0)).min(i32::try_from(out_w).unwrap_or(0));
    let y_end = (dy + i32::try_from(pm_h).unwrap_or(0)).min(i32::try_from(out_h).unwrap_or(0));
    if x_end <= i32::try_from(x_start).unwrap_or(0) || y_end <= i32::try_from(y_start).unwrap_or(0)
    {
        return;
    }
    let x_start_u = x_start as usize;
    let y_start_u = y_start as usize;
    let x_end_u = x_end as usize;
    let y_end_u = y_end as usize;
    let span_w = x_end_u - x_start_u;
    let rows_h = y_end_u - y_start_u;
    let sx_start = (x_start as i32 - dx) as usize;
    let sy_start = (y_start as i32 - dy) as usize;
    let out_stride = (out_w as usize) * 4;
    let src_stride = (pm_w as usize) * 4;
    let out_slice = &mut out_rgba[y_start_u * out_stride..y_end_u * out_stride];
    let src_slice = &pm_data[sy_start * src_stride..(sy_start + rows_h) * src_stride];

    if span_w * rows_h >= 65_536 {
        out_slice
            .par_chunks_mut(out_stride)
            .zip(src_slice.par_chunks(src_stride))
            .for_each(|(out_row, src_row)| {
                blend_pixmap_span(
                    &mut out_row[x_start_u * 4..x_end_u * 4],
                    &src_row[sx_start * 4..(sx_start + span_w) * 4],
                );
            });
    } else {
        for (out_row, src_row) in out_slice
            .chunks_mut(out_stride)
            .zip(src_slice.chunks(src_stride))
        {
            blend_pixmap_span(
                &mut out_row[x_start_u * 4..x_end_u * 4],
                &src_row[sx_start * 4..(sx_start + span_w) * 4],
            );
        }
    }
}

/// 绘制高保真 macOS 经典指针矢量图标 (柔和阴影 + crisp 纯白描边 + 实色纯黑箭头).
fn draw_captured_cursor_arrow(pm: &mut PixmapMut<'_>, x: f32, y: f32, scale: f32) {
    let build_arrow = |ox: f32, oy: f32| -> Option<tiny_skia::Path> {
        let s = scale.clamp(1.0, 3.0);
        let mut pb = PathBuilder::new();
        pb.move_to(ox, oy);
        pb.line_to(ox, oy + 15.2 * s);
        pb.line_to(ox + 3.8 * s, oy + 11.4 * s);
        pb.line_to(ox + 6.4 * s, oy + 17.4 * s);
        pb.line_to(ox + 8.6 * s, oy + 16.4 * s);
        pb.line_to(ox + 5.9 * s, oy + 10.5 * s);
        pb.line_to(ox + 11.2 * s, oy + 10.5 * s);
        pb.close();
        pb.finish()
    };

    let s = scale.clamp(1.0, 3.0);
    if let Some(shadow_path) = build_arrow(x + 0.9 * s, y + 1.5 * s) {
        let shadow_stroke = Stroke {
            width: 2.2 * s,
            line_join: LineJoin::Round,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        stroke_solid_path(pm, &shadow_path, [0, 0, 0, 82], &shadow_stroke);
        fill_solid_path(pm, &shadow_path, [0, 0, 0, 74]);
    }
    if let Some(path) = build_arrow(x, y) {
        let rim_stroke = Stroke {
            width: 2.1 * s,
            line_join: LineJoin::Round,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        stroke_solid_path(pm, &path, [255, 255, 255, 255], &rim_stroke);
        fill_solid_path(pm, &path, [14, 14, 16, 255]);
    }
}

enum HudKeyToken {
    Key(&'static str),
    Slash,
}

type HudRowTag = Option<(&'static str, bool, bool)>;

struct ShortcutHudLayout {
    rect: PhysicalRect,
    key_col_w_px: f32,
    row_h_px: f32,
    rows: Vec<(Vec<HudKeyToken>, &'static str, HudRowTag)>,
}

#[allow(clippy::too_many_arguments)]
fn compute_shortcut_hud_layout(
    state: &OverlayRenderState<'_>,
    mon_w: u32,
    mon_h: u32,
    s: f32,
    hud: ShortcutHudStrings,
    magnifier_rect: Option<PhysicalRect>,
    badge_rect: Option<PhysicalRect>,
    settings_rect: Option<PhysicalRect>,
) -> Option<ShortcutHudLayout> {
    if mon_w < (460.0 * s) as u32 || mon_h < (260.0 * s) as u32 {
        return None;
    }

    let primary_mod = if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl"
    };

    let mode_tag = if state.snap_detect_mode == SnapDetectMode::Element {
        let label = if state.ax_trusted {
            hud.mode_element
        } else {
            hud.mode_element_need_ax
        };
        Some((label, true, !state.ax_trusted))
    } else {
        Some((hud.mode_window, false, false))
    };

    let cursor_tag = if state.captured_cursor_px.is_some() {
        Some((hud.cursor_on_tag, true, false))
    } else {
        None
    };

    let rows = vec![
        (
            vec![
                HudKeyToken::Key("W"),
                HudKeyToken::Key("A"),
                HudKeyToken::Key("S"),
                HudKeyToken::Key("D"),
            ],
            hud.nudge_1px,
            None,
        ),
        (vec![HudKeyToken::Key("Tab")], hud.toggle_detect, mode_tag),
        (
            vec![HudKeyToken::Key(primary_mod), HudKeyToken::Key("A")],
            hud.select_fullscreen,
            None,
        ),
        (
            vec![
                HudKeyToken::Key("R"),
                HudKeyToken::Key("⇧"),
                HudKeyToken::Key("R"),
            ],
            hud.repeat_last,
            None,
        ),
        (
            vec![HudKeyToken::Key(","), HudKeyToken::Key(".")],
            hud.history_nav,
            None,
        ),
        (
            vec![
                HudKeyToken::Key("`"),
                HudKeyToken::Slash,
                HudKeyToken::Key("!"),
            ],
            hud.toggle_cursor,
            cursor_tag,
        ),
    ];

    let keycap_w = |label: &str| -> f32 {
        if label.chars().count() <= 1 {
            21.0 * s
        } else {
            let (tw, _) = TextEngine::global().measure(label, 10.5 * s, false);
            (tw + 12.0 * s).max(32.0 * s)
        }
    };
    let gap_k = 4.5 * s;
    let slash_w = 10.0 * s;

    let mut max_keys_w = 0.0_f32;
    let mut max_right_w = 0.0_f32;
    for (tokens, desc, tag) in &rows {
        let mut kw = 0.0_f32;
        for (i, tok) in tokens.iter().enumerate() {
            if i > 0 {
                kw += gap_k;
            }
            kw += match tok {
                HudKeyToken::Key(k) => keycap_w(k),
                HudKeyToken::Slash => slash_w,
            };
        }
        max_keys_w = max_keys_w.max(kw);

        let (dw, _) = TextEngine::global().measure(desc, 12.0 * s, false);
        let tag_w = if let Some((t, _, _)) = tag {
            let (tw, _) = TextEngine::global().measure(t, 10.0 * s, false);
            tw + 20.0 * s
        } else {
            0.0
        };
        max_right_w = max_right_w.max(dw + tag_w);
    }

    let pad_x = 14.0 * s;
    let pad_y = 12.0 * s;
    let col_gap = 12.0 * s;
    let row_h_px = 26.0 * s;
    let total_w = (pad_x * 2.0 + max_keys_w + col_gap + max_right_w).ceil() as u32;
    let total_h = (pad_y * 2.0 + (rows.len() as f32) * row_h_px).ceil() as u32;

    let margin = (20.0 * s).round() as i32;
    let mw_i = i32::try_from(mon_w).unwrap_or(0);
    let mh_i = i32::try_from(mon_h).unwrap_or(0);
    let w_i = i32::try_from(total_w).unwrap_or(0);
    let h_i = i32::try_from(total_h).unwrap_or(0);
    let left_x = margin;
    let right_x = (mw_i - w_i - margin).max(margin);
    let bottom_y = (mh_i - h_i - margin).max(margin);
    let br_y = match settings_rect {
        Some(sr) => (sr.y - h_i - (10.0 * s).round() as i32).max(margin),
        None => bottom_y,
    };
    let top_y = margin;

    let candidates = [
        PhysicalRect {
            x: left_x,
            y: bottom_y,
            w: total_w,
            h: total_h,
        },
        PhysicalRect {
            x: left_x,
            y: top_y,
            w: total_w,
            h: total_h,
        },
        PhysicalRect {
            x: right_x,
            y: br_y,
            w: total_w,
            h: total_h,
        },
        PhysicalRect {
            x: right_x,
            y: top_y,
            w: total_w,
            h: total_h,
        },
    ];

    let overlaps_padded = |a: PhysicalRect, b: PhysicalRect, pad: i32| -> bool {
        let ax2 = a.x + i32::try_from(a.w).unwrap_or(0);
        let ay2 = a.y + i32::try_from(a.h).unwrap_or(0);
        let bx2 = b.x + i32::try_from(b.w).unwrap_or(0);
        let by2 = b.y + i32::try_from(b.h).unwrap_or(0);
        a.x < bx2 + pad && ax2 + pad > b.x && a.y < by2 + pad && ay2 + pad > b.y
    };

    let mag_pad = (14.0 * s).round() as i32;
    let cur_pad = (24.0 * s).round() as i32;
    let badge_pad = (8.0 * s).round() as i32;

    let best_rect = candidates
        .into_iter()
        .min_by_key(|cand| {
            let mut penalty = 0_u32;
            if magnifier_rect.is_some_and(|mr| overlaps_padded(*cand, mr, mag_pad)) {
                penalty += 10_000;
            }
            if let Some(c) = state.cursor_px
                && c.x >= cand.x - cur_pad
                && c.x <= cand.x + w_i + cur_pad
                && c.y >= cand.y - cur_pad
                && c.y <= cand.y + h_i + cur_pad
            {
                penalty += 10_000;
            }
            if badge_rect.is_some_and(|br| overlaps_padded(*cand, br, badge_pad)) {
                penalty += 5_000;
            }
            if state
                .snapped_window
                .is_some_and(|wr| overlaps_padded(*cand, wr, 4))
            {
                penalty += 100;
            }
            penalty
        })
        .unwrap_or(candidates[0]);

    Some(ShortcutHudLayout {
        rect: best_rect,
        key_col_w_px: max_keys_w,
        row_h_px,
        rows,
    })
}

fn draw_shortcut_hud_card(
    pm: &mut PixmapMut<'_>,
    local_r: PhysicalRect,
    layout: &ShortcutHudLayout,
    s: f32,
    theme: &PlatformTheme,
) {
    draw_panel_chrome(pm, local_r, 10.0 * s, theme, true);

    let pad_x = 14.0 * s;
    let pad_y = 12.0 * s;
    let col_gap = 12.0 * s;
    let gap_k = 4.5 * s;
    let slash_w = 10.0 * s;
    let cap_h = 20.0 * s;
    let cap_r = 5.0 * s;

    let keycap_w = |label: &str| -> f32 {
        if label.chars().count() <= 1 {
            21.0 * s
        } else {
            let (tw, _) = TextEngine::global().measure(label, 10.5 * s, false);
            (tw + 12.0 * s).max(32.0 * s)
        }
    };

    let keys_right_x = local_r.x as f32 + pad_x + layout.key_col_w_px;
    let desc_x = keys_right_x + col_gap;

    for (row_idx, (tokens, desc, tag)) in layout.rows.iter().enumerate() {
        let row_y = local_r.y as f32 + pad_y + (row_idx as f32) * layout.row_h_px;
        let cap_y = row_y + (layout.row_h_px - cap_h) * 0.5;

        let mut row_kw = 0.0_f32;
        for (i, tok) in tokens.iter().enumerate() {
            if i > 0 {
                row_kw += gap_k;
            }
            row_kw += match tok {
                HudKeyToken::Key(k) => keycap_w(k),
                HudKeyToken::Slash => slash_w,
            };
        }
        let mut kx = keys_right_x - row_kw;
        for (i, tok) in tokens.iter().enumerate() {
            if i > 0 {
                kx += gap_k;
            }
            match tok {
                HudKeyToken::Key(k) => {
                    let kw = keycap_w(k);
                    let kr = PhysicalRect {
                        x: kx.round() as i32,
                        y: cap_y.round() as i32,
                        w: kw.round().max(1.0) as u32,
                        h: cap_h.round().max(1.0) as u32,
                    };
                    fill_rounded_rect(pm, kr, cap_r, [255, 255, 255, 20]);
                    stroke_rounded_rect(
                        pm,
                        kx,
                        cap_y,
                        kw,
                        cap_h,
                        cap_r,
                        [255, 255, 255, 198],
                        1.15 * s,
                    );
                    draw_centered_text(pm, kr, k, 10.5 * s, [250, 250, 254, 255], true);
                    kx += kw;
                }
                HudKeyToken::Slash => {
                    let sr = PhysicalRect {
                        x: kx.round() as i32,
                        y: cap_y.round() as i32,
                        w: slash_w.round().max(1.0) as u32,
                        h: cap_h.round().max(1.0) as u32,
                    };
                    draw_centered_text(pm, sr, "/", 11.5 * s, [215, 215, 224, 210], false);
                    kx += slash_w;
                }
            }
        }

        let (_, th) = TextEngine::global().measure(desc, 12.0 * s, false);
        let text_y = row_y + (layout.row_h_px - th) * 0.5;
        TextEngine::global().draw(
            pm,
            desc,
            desc_x,
            text_y,
            12.0 * s,
            [246, 246, 250, 255],
            false,
        );

        if let Some((tag_txt, active, warn)) = tag {
            let (dw, _) = TextEngine::global().measure(desc, 12.0 * s, false);
            let (tw, _) = TextEngine::global().measure(tag_txt, 10.0 * s, false);
            let pw = tw + 12.0 * s;
            let ph = 18.0 * s;
            let px = desc_x + dw + 8.0 * s;
            let py = row_y + (layout.row_h_px - ph) * 0.5;
            let pr = PhysicalRect {
                x: px.round() as i32,
                y: py.round() as i32,
                w: pw.round().max(1.0) as u32,
                h: ph.round().max(1.0) as u32,
            };
            let bg = if *warn {
                [255, 159, 10, 86]
            } else if *active {
                [10, 132, 255, 118]
            } else {
                [255, 255, 255, 24]
            };
            fill_rounded_rect(pm, pr, 4.5 * s, bg);
            draw_centered_text(pm, pr, tag_txt, 10.0 * s, [248, 248, 252, 255], false);
        }
    }
}

fn truncate_name(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in s.chars().enumerate() {
        if idx + 1 >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

#[inline]
fn bilinear_argb(src: &[u32], w: usize, h: usize, sx: f32, sy: f32) -> (f32, f32, f32) {
    let x0 = (sx.floor() as usize).min(w.saturating_sub(1));
    let y0 = (sy.floor() as usize).min(h.saturating_sub(1));
    let x1 = (x0 + 1).min(w.saturating_sub(1));
    let y1 = (y0 + 1).min(h.saturating_sub(1));
    let fx = (sx - x0 as f32).clamp(0.0, 1.0);
    let fy = (sy - y0 as f32).clamp(0.0, 1.0);
    let p00 = src[y0 * w + x0];
    let p10 = src[y0 * w + x1];
    let p01 = src[y1 * w + x0];
    let p11 = src[y1 * w + x1];
    let ch = |shift: u32| -> f32 {
        let c00 = ((p00 >> shift) & 0xff) as f32;
        let c10 = ((p10 >> shift) & 0xff) as f32;
        let c01 = ((p01 >> shift) & 0xff) as f32;
        let c11 = ((p11 >> shift) & 0xff) as f32;
        let top = c00 + (c10 - c00) * fx;
        let bot = c01 + (c11 - c01) * fx;
        top + (bot - top) * fy
    };
    (ch(16), ch(8), ch(0))
}

#[inline]
fn bilinear_rgba(src: &[u8], w: usize, h: usize, sx: f32, sy: f32) -> (f32, f32, f32) {
    let x0 = (sx.floor() as usize).min(w.saturating_sub(1));
    let y0 = (sy.floor() as usize).min(h.saturating_sub(1));
    let x1 = (x0 + 1).min(w.saturating_sub(1));
    let y1 = (y0 + 1).min(h.saturating_sub(1));
    let fx = (sx - x0 as f32).clamp(0.0, 1.0);
    let fy = (sy - y0 as f32).clamp(0.0, 1.0);
    let i00 = (y0 * w + x0) * 4;
    let i10 = (y0 * w + x1) * 4;
    let i01 = (y1 * w + x0) * 4;
    let i11 = (y1 * w + x1) * 4;
    let ch = |k: usize| -> f32 {
        let c00 = f32::from(src[i00 + k]);
        let c10 = f32::from(src[i10 + k]);
        let c01 = f32::from(src[i01 + k]);
        let c11 = f32::from(src[i11 + k]);
        let top = c00 + (c10 - c00) * fx;
        let bot = c01 + (c11 - c01) * fx;
        top + (bot - top) * fy
    };
    (ch(0), ch(1), ch(2))
}

#[inline]
fn loupe_pixel_composite(
    dx: f32,
    dy: f32,
    r: f32,
    ring_w: f32,
    shadow_spread: f32,
    bg_rgb: (f32, f32, f32),
    sample_rgb: impl FnOnce() -> (f32, f32, f32),
) -> Option<(u8, u8, u8)> {
    let dist = dx.hypot(dy);
    if dist > r + 0.8 {
        let sdist = dx.hypot(dy - shadow_spread * 0.22);
        if sdist < r + shadow_spread {
            let t = ((sdist - r.max(1.0)) / shadow_spread).clamp(0.0, 1.0);
            let s_alpha = (1.0 - t) * (1.0 - t) * 0.44;
            let inv = 1.0 - s_alpha;
            return Some((
                (bg_rgb.0 * inv).round().clamp(0.0, 255.0) as u8,
                (bg_rgb.1 * inv).round().clamp(0.0, 255.0) as u8,
                (bg_rgb.2 * inv).round().clamp(0.0, 255.0) as u8,
            ));
        }
        return None;
    }

    let (zr, zg, zb) = sample_rgb();
    let r_in = (r - ring_w).max(2.0);
    if dist <= r_in - 0.6 {
        return Some((
            zr.round().clamp(0.0, 255.0) as u8,
            zg.round().clamp(0.0, 255.0) as u8,
            zb.round().clamp(0.0, 255.0) as u8,
        ));
    }

    // 环内侧抗锯齿 + 外侧微妙深灰发丝边 (让白环在纯白底上也清透分明)
    let inner_blend = ((dist - (r_in - 0.6)) / 1.2).clamp(0.0, 1.0);
    let ir = zr + (255.0 - zr) * inner_blend;
    let ig = zg + (255.0 - zg) * inner_blend;
    let ib = zb + (255.0 - zb) * inner_blend;

    let outer_edge_cov = ((r + 0.6 - dist) / 1.2).clamp(0.0, 1.0);
    let is_rim = dist > r - 0.9;
    let (rr, rg, rb) = if is_rim {
        let rim_mix = ((dist - (r - 0.9)) / 0.9).clamp(0.0, 1.0) * 0.35;
        (
            ir * (1.0 - rim_mix),
            ig * (1.0 - rim_mix),
            ib * (1.0 - rim_mix),
        )
    } else {
        (ir, ig, ib)
    };
    let fr = bg_rgb.0 + (rr - bg_rgb.0) * outer_edge_cov;
    let fg = bg_rgb.1 + (rg - bg_rgb.1) * outer_edge_cov;
    let fb = bg_rgb.2 + (rb - bg_rgb.2) * outer_edge_cov;
    Some((
        fr.round().clamp(0.0, 255.0) as u8,
        fg.round().clamp(0.0, 255.0) as u8,
        fb.round().clamp(0.0, 255.0) as u8,
    ))
}

#[allow(clippy::too_many_arguments)]
fn apply_spotlight_loupes_argb(
    buf: &mut [u32],
    mon_w: u32,
    sel: PhysicalRect,
    items: &[AnnotationItem],
    preview: &[DrawPrimitive],
    _scale: f32,
    loupe_src: &mut ScratchU32,
    shape_mask: Option<&[u8]>,
) {
    let sw = sel.w as usize;
    let sh = sel.h as usize;
    let need = sw * sh;
    if need == 0 {
        return;
    }
    loupe_src.ensure_len(need);
    let loupe_slice = &mut loupe_src.as_mut_slice()[..need];
    let stride = mon_w as usize;
    for ry in 0..sh {
        let row_off = ((sel.y as usize) + ry) * stride + (sel.x as usize);
        if row_off + sw > buf.len() {
            break;
        }
        loupe_slice[ry * sw..(ry + 1) * sw].copy_from_slice(&buf[row_off..row_off + sw]);
        let mask_row_start = ry * sw;
        // 选区非放大镜基底压暗至 ~72% (184 / 256), 与外部 50% 形成清晰的三级光影梯度
        for (rx, px) in buf[row_off..row_off + sw].iter_mut().enumerate() {
            if shape_mask.is_some_and(|m| m.get(mask_row_start + rx).copied().unwrap_or(255) == 0) {
                continue;
            }
            *px = dim_pixel_argb(*px, 184);
        }
    }
    let loupe_src: &[u32] = loupe_slice;

    let max_x = sw as f32 - 1.001;
    let max_y = sh as f32 - 1.001;
    for prim in items.iter().map(|it| &it.primitive).chain(preview.iter()) {
        let DrawPrimitive::MagnifierLoupe {
            center,
            sample_center,
            radius_px,
            zoom,
            border_px,
        } = prim
        else {
            continue;
        };
        let r = radius_px.clamp(16.0, 420.0);
        let z = zoom.clamp(1.2, 6.0);
        let ring_w = border_px.clamp(1.0, 24.0);
        let shadow_spread = (r * 0.14).clamp(6.0, 18.0);
        let bound = r + ring_w + shadow_spread + 2.0;

        let x1 = (center.x - bound).floor().max(0.0) as i32;
        let x2 = (center.x + bound).ceil().min(sw as f32) as i32;
        let y1 = (center.y - bound).floor().max(0.0) as i32;
        let y2 = (center.y + bound).ceil().min(sh as f32) as i32;

        for ly in y1..y2 {
            let row_off = ((sel.y + ly) as usize) * stride + (sel.x as usize);
            let dy = ly as f32 + 0.5 - center.y;
            let mask_row = (ly as usize) * sw;
            for lx in x1..x2 {
                if shape_mask
                    .is_some_and(|m| m.get(mask_row + (lx as usize)).copied().unwrap_or(255) == 0)
                {
                    continue;
                }
                let idx = row_off + (lx as usize);
                if idx >= buf.len() {
                    continue;
                }
                let bg = buf[idx];
                let bg_rgb = (
                    ((bg >> 16) & 0xff) as f32,
                    ((bg >> 8) & 0xff) as f32,
                    (bg & 0xff) as f32,
                );
                let dx = lx as f32 + 0.5 - center.x;
                if let Some((nr, ng, nb)) =
                    loupe_pixel_composite(dx, dy, r, ring_w, shadow_spread, bg_rgb, || {
                        let sx = (sample_center.x + dx / z).clamp(0.0, max_x);
                        let sy = (sample_center.y + dy / z).clamp(0.0, max_y);
                        bilinear_argb(loupe_src, sw, sh, sx, sy)
                    })
                {
                    buf[idx] = pack_rgb(nr, ng, nb);
                }
            }
        }
    }
}

fn apply_spotlight_loupes_rgba(
    out_rgba: &mut [u8],
    out_w: u32,
    out_h: u32,
    items: &[AnnotationItem],
) {
    let w = out_w as usize;
    let h = out_h as usize;
    if w == 0 || h == 0 {
        return;
    }
    let orig_crop = ScratchBytes::from_slice_for_export(out_rgba);
    for px in out_rgba.as_chunks_mut::<4>().0.iter_mut() {
        px[0] = ((u16::from(px[0]) * 184) >> 8) as u8;
        px[1] = ((u16::from(px[1]) * 184) >> 8) as u8;
        px[2] = ((u16::from(px[2]) * 184) >> 8) as u8;
    }

    let max_x = w as f32 - 1.001;
    let max_y = h as f32 - 1.001;
    for item in items {
        let DrawPrimitive::MagnifierLoupe {
            center,
            sample_center,
            radius_px,
            zoom,
            border_px,
        } = &item.primitive
        else {
            continue;
        };
        let r = radius_px.clamp(16.0, 420.0);
        let z = zoom.clamp(1.2, 6.0);
        let ring_w = border_px.clamp(1.0, 24.0);
        let shadow_spread = (r * 0.14).clamp(6.0, 18.0);
        let bound = r + ring_w + shadow_spread + 2.0;

        let x1 = (center.x - bound).floor().max(0.0) as i32;
        let x2 = (center.x + bound).ceil().min(w as f32) as i32;
        let y1 = (center.y - bound).floor().max(0.0) as i32;
        let y2 = (center.y + bound).ceil().min(h as f32) as i32;

        for ly in y1..y2 {
            let dy = ly as f32 + 0.5 - center.y;
            for lx in x1..x2 {
                let off = ((ly as usize) * w + (lx as usize)) * 4;
                if off + 3 >= out_rgba.len() {
                    continue;
                }
                let bg_rgb = (
                    f32::from(out_rgba[off]),
                    f32::from(out_rgba[off + 1]),
                    f32::from(out_rgba[off + 2]),
                );
                let dx = lx as f32 + 0.5 - center.x;
                if let Some((nr, ng, nb)) =
                    loupe_pixel_composite(dx, dy, r, ring_w, shadow_spread, bg_rgb, || {
                        let sx = (sample_center.x + dx / z).clamp(0.0, max_x);
                        let sy = (sample_center.y + dy / z).clamp(0.0, max_y);
                        bilinear_rgba(&orig_crop, w, h, sx, sy)
                    })
                {
                    out_rgba[off] = nr;
                    out_rgba[off + 1] = ng;
                    out_rgba[off + 2] = nb;
                    out_rgba[off + 3] = 255;
                }
            }
        }
    }
}

/// 窗口吸附圆角柔光描边几何:
/// - `x1..x2, y1..y2` 与 `corner_radii`: 真实高亮透出区 (四边 0px 内缩、无暗条、点击选区零跳变);
/// - `stroke_*` 与 `stroke_corner_radii`: 可见柔光描边路径 (仅对触屏物理边界微内缩 `3pt` 并采用同心圆角半径, 避免 MBP 圆角玻璃裁断白色描边).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SnapHighlightGeometry {
    pub x1: i32,
    pub y1: i32,
    pub x2: i32,
    pub y2: i32,
    /// 四角独立透出圆角半径 (物理像素): `[左上, 右上, 右下, 左下]`.
    pub corner_radii: [i32; 4],
    pub stroke_x1: i32,
    pub stroke_y1: i32,
    pub stroke_x2: i32,
    pub stroke_y2: i32,
    /// 四角独立描边圆角半径 (物理像素): `[左上, 右上, 右下, 左下]`.
    pub stroke_corner_radii: [i32; 4],
}

/// 依显示器物理形状(如 MacBook Pro 连续圆角 vs 外接直角屏)与吸附模式(窗口 vs UI 元素)计算高亮框几何:
/// 透出区四边严格与真实窗口边界 1:1 齐平 (零内缩、无暗幕遮边、点击选区零跳变);
/// 仅绘制的高亮描边在触屏物理边缘内缩 `3pt` 并配同心圆角 `max(physical_corner_radius_pt - 3.0, base_rad_pt)`, 保证圆角屏四边与弯角 100% 完整不断裂.
#[allow(clippy::too_many_lines)]
pub(crate) fn compute_snap_highlight_geometry(
    mon_w: u32,
    mon_h: u32,
    win: PhysicalRect,
    s: f32,
    base_rad_pt: f32,
    display_corner_radius_pt: f32,
    is_element_snap: bool,
) -> Option<SnapHighlightGeometry> {
    if win.w < 4 || win.h < 4 {
        return None;
    }
    let mw = i32::try_from(mon_w).unwrap_or(0);
    let mh = i32::try_from(mon_h).unwrap_or(0);
    let x1 = win.x.clamp(0, mw);
    let y1 = win.y.clamp(0, mh);
    let x2 = (win.x + i32::try_from(win.w).unwrap_or(0)).clamp(x1, mw);
    let y2 = (win.y + i32::try_from(win.h).unwrap_or(0)).clamp(y1, mh);
    if x2 - x1 < 4 || y2 - y1 < 4 {
        return None;
    }

    let eff_w = (x2 - x1) as f32;
    let eff_h = (y2 - y1) as f32;
    let max_rad = (eff_w * 0.44).min(eff_h * 0.44);

    if is_element_snap {
        let r = (base_rad_pt * s).min(max_rad).round() as i32;
        return Some(SnapHighlightGeometry {
            x1,
            y1,
            x2,
            y2,
            corner_radii: [r, r, r, r],
            stroke_x1: x1,
            stroke_y1: y1,
            stroke_x2: x2,
            stroke_y2: y2,
            stroke_corner_radii: [r, r, r, r],
        });
    }

    let edge_tol = (3.0 * s).round() as i32;
    let touch_l = x1 <= edge_tol;
    let touch_t = y1 <= edge_tol;
    let touch_r = x2 >= (mw - edge_tol);
    let touch_b = y2 >= (mh - edge_tol);

    let min_dim_pt = (eff_w.min(eff_h)) / s.max(1.0);
    let adaptive_base_pt = if min_dim_pt < 260.0 {
        base_rad_pt.min((min_dim_pt * 0.08).clamp(8.0, 14.0))
    } else {
        base_rad_pt
    };
    let base_rad = adaptive_base_pt * s;

    let is_rounded_display = display_corner_radius_pt > 0.5;
    let corner_screen_rad = if is_rounded_display {
        (display_corner_radius_pt * s).max(base_rad)
    } else {
        0.0
    };
    let r_tl = if touch_l && touch_t {
        corner_screen_rad
    } else {
        base_rad
    }
    .min(max_rad)
    .round() as i32;
    let r_tr = if touch_r && touch_t {
        corner_screen_rad
    } else {
        base_rad
    }
    .min(max_rad)
    .round() as i32;
    let r_br = if touch_r && touch_b {
        corner_screen_rad
    } else {
        base_rad
    }
    .min(max_rad)
    .round() as i32;
    let r_bl = if touch_l && touch_b {
        corner_screen_rad
    } else {
        base_rad
    }
    .min(max_rad)
    .round() as i32;

    // 仅对可见描边在触屏物理边做 3pt 安全内缩并采用同心圆角半径, 避免 MBP 玻璃圆角与屏幕边框吃掉白边/外阴影
    let stroke_inset_pt = 3.0_f32;
    let stroke_inset = (stroke_inset_pt * s).round() as i32;
    let cand_sx1 = if touch_l { x1 + stroke_inset } else { x1 };
    let cand_sy1 = if touch_t { y1 + stroke_inset } else { y1 };
    let cand_sx2 = if touch_r { x2 - stroke_inset } else { x2 };
    let cand_sy2 = if touch_b { y2 - stroke_inset } else { y2 };
    let (stroke_x1, stroke_y1, stroke_x2, stroke_y2) =
        if cand_sx2 - cand_sx1 >= 4 && cand_sy2 - cand_sy1 >= 4 {
            (cand_sx1, cand_sy1, cand_sx2, cand_sy2)
        } else {
            (x1, y1, x2, y2)
        };
    let stroke_max_rad =
        (((stroke_x2 - stroke_x1) as f32) * 0.44).min(((stroke_y2 - stroke_y1) as f32) * 0.44);
    let stroke_corner_screen_rad = if is_rounded_display {
        (display_corner_radius_pt - stroke_inset_pt).max(adaptive_base_pt) * s
    } else {
        0.0
    };
    let sr_tl = if touch_l && touch_t {
        stroke_corner_screen_rad
    } else {
        base_rad
    }
    .min(stroke_max_rad)
    .round() as i32;
    let sr_tr = if touch_r && touch_t {
        stroke_corner_screen_rad
    } else {
        base_rad
    }
    .min(stroke_max_rad)
    .round() as i32;
    let sr_br = if touch_r && touch_b {
        stroke_corner_screen_rad
    } else {
        base_rad
    }
    .min(stroke_max_rad)
    .round() as i32;
    let sr_bl = if touch_l && touch_b {
        stroke_corner_screen_rad
    } else {
        base_rad
    }
    .min(stroke_max_rad)
    .round() as i32;

    Some(SnapHighlightGeometry {
        x1,
        y1,
        x2,
        y2,
        corner_radii: [r_tl, r_tr, r_br, r_bl],
        stroke_x1,
        stroke_y1,
        stroke_x2,
        stroke_y2,
        stroke_corner_radii: [sr_tl, sr_tr, sr_br, sr_bl],
    })
}

/// Simultaneously dim areas outside rounded corners, draw direct straight border edges, and render 4 independent corner subrects without whole-screen allocation.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn draw_window_snap_highlight(
    buf: &mut [u32],
    orig_argb: &[u32],
    scratch: &mut OverlayScratch,
    mon_w: u32,
    mon_h: u32,
    win: PhysicalRect,
    s: f32,
    display_corner_radius_pt: f32,
    is_element_snap: bool,
    theme: &PlatformTheme,
) {
    let mw = i32::try_from(mon_w).unwrap_or(0);
    let mh = i32::try_from(mon_h).unwrap_or(0);
    let base_rad_pt = if is_element_snap {
        theme.element_snap_radius_pt
    } else {
        theme.window_snap_radius_pt
    };

    let Some(geom) = compute_snap_highlight_geometry(
        mon_w,
        mon_h,
        win,
        s,
        base_rad_pt,
        display_corner_radius_pt,
        is_element_snap,
    ) else {
        return;
    };
    let SnapHighlightGeometry {
        x1,
        y1,
        x2,
        y2,
        corner_radii: [r_tl, r_tr, r_br, r_bl],
        stroke_x1,
        stroke_y1,
        stroke_x2,
        stroke_y2,
        stroke_corner_radii: [sr_tl, sr_tr, sr_br, sr_bl],
    } = geom;

    let stride = mon_w as usize;

    // 将方形 reveal_rect 在四角各自独立圆弧外露出的像素恢复为暗幕, 保持四边 0px 零暗条
    let corner_centers = [
        (r_tl, x1, y1, x1 + r_tl, y1 + r_tl),
        (r_tr, x2 - r_tr, y1, x2 - r_tr, y1 + r_tr),
        (r_bl, x1, y2 - r_bl, x1 + r_bl, y2 - r_bl),
        (r_br, x2 - r_br, y2 - r_br, x2 - r_br, y2 - r_br),
    ];
    for (r_c, bx, by, cx, cy) in corner_centers {
        if r_c < 2 {
            continue;
        }
        let fr = r_c as f32;
        let fr2 = fr * fr;
        for dy in 0..r_c {
            let py = by + dy;
            if py < 0 || py >= mh {
                continue;
            }
            let fdy = (py as f32 + 0.5) - (cy as f32);
            let fdy2 = fdy * fdy;
            let row = (py as usize) * stride;
            for dx in 0..r_c {
                let px = bx + dx;
                if px < 0 || px >= mw {
                    continue;
                }
                let fdx = (px as f32 + 0.5) - (cx as f32);
                if fdx * fdx + fdy2 > fr2 {
                    let idx = row + (px as usize);
                    if idx < buf.len() && idx < orig_argb.len() {
                        buf[idx] = dim_pixel_argb(orig_argb[idx], 128);
                    }
                }
            }
        }
    }

    let glow_w = (2.0 * s).round().max(1.0) as i32;
    let core_w = (1.5 * s).round().max(1.0) as i32;
    let glow_c = theme.window_snap_shadow;
    let core_c = theme.window_snap_border;

    // 1. 纯中性黑白双层窗口边框直线段 (触屏边已做 3pt 同心内缩, 各角半径各自独立衔接)
    if stroke_x2 - stroke_x1 > sr_tl + sr_tr {
        let sx = stroke_x1 + sr_tl;
        let ex = stroke_x2 - sr_tr;
        fill_argb_rect_blend(
            buf,
            mon_w,
            mon_h,
            sx,
            stroke_y1 - glow_w,
            ex,
            stroke_y1,
            glow_c,
        );
        fill_argb_rect_blend(
            buf,
            mon_w,
            mon_h,
            sx,
            stroke_y1,
            ex,
            stroke_y1 + core_w,
            core_c,
        );
    }
    if stroke_x2 - stroke_x1 > sr_bl + sr_br {
        let sx = stroke_x1 + sr_bl;
        let ex = stroke_x2 - sr_br;
        fill_argb_rect_blend(
            buf,
            mon_w,
            mon_h,
            sx,
            stroke_y2,
            ex,
            stroke_y2 + glow_w,
            glow_c,
        );
        fill_argb_rect_blend(
            buf,
            mon_w,
            mon_h,
            sx,
            stroke_y2 - core_w,
            ex,
            stroke_y2,
            core_c,
        );
    }
    if stroke_y2 - stroke_y1 > sr_tl + sr_bl {
        let sy = stroke_y1 + sr_tl;
        let ey = stroke_y2 - sr_bl;
        fill_argb_rect_blend(
            buf,
            mon_w,
            mon_h,
            stroke_x1 - glow_w,
            sy,
            stroke_x1,
            ey,
            glow_c,
        );
        fill_argb_rect_blend(
            buf,
            mon_w,
            mon_h,
            stroke_x1,
            sy,
            stroke_x1 + core_w,
            ey,
            core_c,
        );
    }
    if stroke_y2 - stroke_y1 > sr_tr + sr_br {
        let sy = stroke_y1 + sr_tr;
        let ey = stroke_y2 - sr_br;
        fill_argb_rect_blend(
            buf,
            mon_w,
            mon_h,
            stroke_x2,
            sy,
            stroke_x2 + glow_w,
            ey,
            glow_c,
        );
        fill_argb_rect_blend(
            buf,
            mon_w,
            mon_h,
            stroke_x2 - core_w,
            sy,
            stroke_x2,
            ey,
            core_c,
        );
    }

    // 2. 四角微 subrect 圆弧 (各角依 `sr_c` 独立绘制, 与物理圆角同心贴合)
    let pad = glow_w + 2;
    let corner_rects = [
        (0_u8, sr_tl, stroke_x1, stroke_y1),
        (1_u8, sr_tr, stroke_x2 - sr_tr, stroke_y1),
        (2_u8, sr_br, stroke_x2 - sr_br, stroke_y2 - sr_br),
        (3_u8, sr_bl, stroke_x1, stroke_y2 - sr_bl),
    ];
    let k = 0.552_284_8_f32;
    let arc_layers = [
        (-(glow_w as f32 * 0.5), glow_w as f32, glow_c),
        (core_w as f32 * 0.5, core_w as f32, core_c),
    ];

    for (corner_id, r_c, rx, ry) in corner_rects {
        if r_c < 2 {
            continue;
        }
        let cw = u32::try_from(r_c).unwrap_or(1);
        let c_rect = PhysicalRect {
            x: rx,
            y: ry,
            w: cw,
            h: cw,
        };
        scratch.render_subrect(buf, mon_w, mon_h, c_rect, pad, |pm, lc| {
            let fx = lc.x as f32;
            let fy = lc.y as f32;
            let fr = r_c as f32;
            for (inset, stroke_w, color) in arc_layers {
                let ar = (fr - inset).max(1.0);
                let ck = ar * k;
                let mut pb = PathBuilder::new();
                match corner_id {
                    0 => {
                        pb.move_to(fx + inset, fy + fr);
                        pb.cubic_to(
                            fx + inset,
                            fy + fr - ck,
                            fx + fr - ck,
                            fy + inset,
                            fx + fr,
                            fy + inset,
                        );
                    }
                    1 => {
                        pb.move_to(fx, fy + inset);
                        pb.cubic_to(
                            fx + ck,
                            fy + inset,
                            fx + fr - inset,
                            fy + fr - ck,
                            fx + fr - inset,
                            fy + fr,
                        );
                    }
                    2 => {
                        pb.move_to(fx + fr - inset, fy);
                        pb.cubic_to(
                            fx + fr - inset,
                            fy + ck,
                            fx + ck,
                            fy + fr - inset,
                            fx,
                            fy + fr - inset,
                        );
                    }
                    _ => {
                        pb.move_to(fx + fr, fy + fr - inset);
                        pb.cubic_to(
                            fx + fr - ck,
                            fy + fr - inset,
                            fx + inset,
                            fy + ck,
                            fx + inset,
                            fy,
                        );
                    }
                }
                if let Some(path) = pb.finish() {
                    let st = Stroke {
                        width: stroke_w,
                        line_cap: LineCap::Butt,
                        ..Stroke::default()
                    };
                    stroke_solid_path(pm, &path, color, &st);
                }
            }
        });
    }
}

/// 计算背板区域下层全量像素 64-bit 指纹 (按双像素 `u64` 步进, 600×40 面板 <8µs), 任意单像素变化均精确失效毛玻璃缓存.
#[inline]
fn fingerprint_frosted_bg(
    buf: &[u32],
    stride: usize,
    x0: usize,
    y0: usize,
    rw: usize,
    rh: usize,
) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for y in 0..rh {
        let row_start = (y0 + y) * stride + x0;
        let row = &buf[row_start..row_start + rw];
        let (pairs, rem) = row.as_chunks::<2>();
        for &[a, b] in pairs {
            let word = u64::from(a) | (u64::from(b) << 32);
            h = (h ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
        if let Some(&last) = rem.first() {
            h = (h ^ u64::from(last)).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
    h ^ (h >> 33)
}

/// 对浮动面板圆角区域执行毛玻璃模糊 + 玻璃着色 (支持静态背板指纹缓存 0 模糊复用; 未命中时 macOS 优先走 `Accelerate/vImageBoxConvolve_ARGB8888` 3 遍 NEON+AMX 硬件近似高斯模糊, 非 macOS 无缝回退 CPU 双遍滑动窗口均值模糊).
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn apply_frosted_backdrop(
    buf: &mut [u32],
    mon_w: u32,
    mon_h: u32,
    rect: PhysicalRect,
    radius: f32,
    blur_radius: i32,
    tint: [u8; 4],
    scratch: &mut OverlayScratch,
) {
    let clamped = rect.clamp_to_bounds(mon_w, mon_h);
    if clamped.w < 2 || clamped.h < 2 {
        return;
    }
    scratch.record_overlay_rect(clamped);
    let rw = clamped.w as usize;
    let rh = clamped.h as usize;
    let x0 = clamped.x as usize;
    let y0 = clamped.y as usize;
    let stride = mon_w as usize;
    let need = rw * rh;
    let r = blur_radius.clamp(1, 16) as usize;

    let bg_fingerprint = fingerprint_frosted_bg(buf, stride, x0, y0, rw, rh);
    let cache_key = FrostedCacheKey {
        cache_ptr: scratch.active_cache_ptr,
        rect: clamped,
        rad_bits: radius.to_bits(),
        blur_radius: r as i32,
        tint,
        bg_fingerprint,
    };
    if let Some(cached) = scratch.frosted_cache.lookup(cache_key)
        && cached.len() == need
    {
        for ry in 0..rh {
            let dst_row = &mut buf[(y0 + ry) * stride + x0..(y0 + ry) * stride + x0 + rw];
            dst_row.copy_from_slice(&cached[ry * rw..(ry + 1) * rw]);
        }
        return;
    }

    let rad = radius.min(rw as f32 * 0.5).min(rh as f32 * 0.5);
    let ta = u32::from(tint[3]);
    let inv = 255 - ta;
    let tr = u32::from(tint[0]) * ta;
    let tg = u32::from(tint[1]) * ta;
    let tb = u32::from(tint[2]) * ta;
    let rw_f = rw as f32;
    let rh_f = rh as f32;

    // 优先尝试硬件加速 `vImage` 模糊 (macOS NEON+AMX; 非 macOS 返回 false 回退下方 CPU 滑动窗口路径)
    let rgba_need = need * 4;
    scratch.blur_rgba.ensure_len(rgba_need);
    let rgba = &mut scratch.blur_rgba.as_mut_slice()[..rgba_need];
    for ry in 0..rh {
        let src_row = &buf[(y0 + ry) * stride + x0..(y0 + ry) * stride + x0 + rw];
        let dst_row = &mut rgba[ry * rw * 4..(ry + 1) * rw * 4];
        for (px, dst) in src_row
            .iter()
            .zip(dst_row.as_chunks_mut::<4>().0.iter_mut())
        {
            dst[0] = ((px >> 16) & 0xff) as u8;
            dst[1] = ((px >> 8) & 0xff) as u8;
            dst[2] = (px & 0xff) as u8;
            dst[3] = 255;
        }
    }
    if crate::pal::box_blur_rgba_in_place(rgba, clamped.w, clamped.h, r as u32) {
        for ry in 0..rh {
            let src_row = &rgba[ry * rw * 4..(ry + 1) * rw * 4];
            let dst_row = &mut buf[(y0 + ry) * stride + x0..(y0 + ry) * stride + x0 + rw];
            let fy = ry as f32 + 0.5;
            let dy = if fy < rad {
                rad - fy
            } else if fy > rh_f - rad {
                fy - (rh_f - rad)
            } else {
                0.0
            };
            if dy == 0.0 || rad <= 0.5 {
                for (dst, src) in dst_row.iter_mut().zip(src_row.as_chunks::<4>().0.iter()) {
                    let nr = (u32::from(src[0]) * inv + tr) >> 8;
                    let ng = (u32::from(src[1]) * inv + tg) >> 8;
                    let nb = (u32::from(src[2]) * inv + tb) >> 8;
                    *dst = 0xFF00_0000 | (nr << 16) | (ng << 8) | nb;
                }
            } else {
                let dy2 = dy * dy;
                for (rx, (dst, src)) in dst_row
                    .iter_mut()
                    .zip(src_row.as_chunks::<4>().0.iter())
                    .enumerate()
                {
                    let fx = rx as f32 + 0.5;
                    let dx = if fx < rad {
                        rad - fx
                    } else if fx > rw_f - rad {
                        fx - (rw_f - rad)
                    } else {
                        0.0
                    };
                    if dx == 0.0 {
                        let nr = (u32::from(src[0]) * inv + tr) >> 8;
                        let ng = (u32::from(src[1]) * inv + tg) >> 8;
                        let nb = (u32::from(src[2]) * inv + tb) >> 8;
                        *dst = 0xFF00_0000 | (nr << 16) | (ng << 8) | nb;
                        continue;
                    }
                    let dist = (dx * dx + dy2).sqrt() - rad;
                    if dist <= -0.5 {
                        let nr = (u32::from(src[0]) * inv + tr) >> 8;
                        let ng = (u32::from(src[1]) * inv + tg) >> 8;
                        let nb = (u32::from(src[2]) * inv + tb) >> 8;
                        *dst = 0xFF00_0000 | (nr << 16) | (ng << 8) | nb;
                    } else if dist < 0.5 {
                        let cov = ((0.5 - dist).clamp(0.0, 1.0) * 256.0).round() as u32;
                        let icov = 256 - cov;
                        let nr = (u32::from(src[0]) * inv + tr) >> 8;
                        let ng = (u32::from(src[1]) * inv + tg) >> 8;
                        let nb = (u32::from(src[2]) * inv + tb) >> 8;
                        let bg = *dst;
                        let fr = (nr * cov + ((bg >> 16) & 0xff) * icov) >> 8;
                        let fg = (ng * cov + ((bg >> 8) & 0xff) * icov) >> 8;
                        let fb = (nb * cov + (bg & 0xff) * icov) >> 8;
                        *dst = 0xFF00_0000 | (fr << 16) | (fg << 8) | fb;
                    }
                }
            }
        }
        if need <= 262_144 {
            let mut snapshot = vec![0_u32; need];
            for ry in 0..rh {
                let src_row = &buf[(y0 + ry) * stride + x0..(y0 + ry) * stride + x0 + rw];
                snapshot[ry * rw..(ry + 1) * rw].copy_from_slice(src_row);
            }
            scratch.frosted_cache.insert(cache_key, snapshot);
        }
        return;
    }

    scratch.blur_temp.ensure_len(need);
    let temp = &mut scratch.blur_temp.as_mut_slice()[..need];

    let mut recips = [0_u64; 34];
    for (c, slot) in recips.iter_mut().enumerate().skip(1) {
        *slot = (1_u64 << 32).div_ceil(c as u64);
    }
    let div = |sum: u32, c: usize| -> u32 { ((u64::from(sum) * recips[c.min(33)]) >> 32) as u32 };
    let full_span = 2 * r + 1;
    for ry in 0..rh {
        let row_start = (y0 + ry) * stride + x0;
        let row = &buf[row_start..row_start + rw];
        let out_row = &mut temp[ry * rw..(ry + 1) * rw];
        let init_hi = r.min(rw - 1);
        let (mut sr, mut sg, mut sb) = (0_u32, 0_u32, 0_u32);
        for &px in &row[..=init_hi] {
            sr += (px >> 16) & 0xff;
            sg += (px >> 8) & 0xff;
            sb += px & 0xff;
        }
        let left_end = r.min(rw - 1);
        for rx in 0..=left_end {
            if rx > 0 && rx + r < rw {
                let enter = row[rx + r];
                sr += (enter >> 16) & 0xff;
                sg += (enter >> 8) & 0xff;
                sb += enter & 0xff;
            }
            let x_hi = (rx + r).min(rw - 1);
            let c = x_hi + 1;
            out_row[rx] = (div(sr, c) << 16) | (div(sg, c) << 8) | div(sb, c);
        }
        let right_start = rw.saturating_sub(r);
        if left_end + 1 < right_start {
            for rx in (left_end + 1)..right_start {
                let leave = row[rx - r - 1];
                let enter = row[rx + r];
                sr = sr - ((leave >> 16) & 0xff) + ((enter >> 16) & 0xff);
                sg = sg - ((leave >> 8) & 0xff) + ((enter >> 8) & 0xff);
                sb = sb - (leave & 0xff) + (enter & 0xff);
                out_row[rx] =
                    (div(sr, full_span) << 16) | (div(sg, full_span) << 8) | div(sb, full_span);
            }
        }
        for rx in (left_end + 1).max(right_start)..rw {
            if rx > r {
                let leave = row[rx - r - 1];
                sr -= (leave >> 16) & 0xff;
                sg -= (leave >> 8) & 0xff;
                sb -= leave & 0xff;
            }
            if rx + r < rw {
                let enter = row[rx + r];
                sr += (enter >> 16) & 0xff;
                sg += (enter >> 8) & 0xff;
                sb += enter & 0xff;
            }
            let x_lo = rx.saturating_sub(r);
            let x_hi = (rx + r).min(rw - 1);
            let c = x_hi - x_lo + 1;
            out_row[rx] = (div(sr, c) << 16) | (div(sg, c) << 8) | div(sb, c);
        }
    }

    if scratch.blur_col_sums.len() < rw {
        scratch.blur_col_sums.resize(rw, [0; 3]);
    }
    let col_sums = &mut scratch.blur_col_sums[..rw];
    col_sums.fill([0; 3]);
    let init_hi = r.min(rh - 1);
    for sy in 0..=init_hi {
        let row = &temp[sy * rw..(sy + 1) * rw];
        for (sum, &px) in col_sums.iter_mut().zip(row.iter()) {
            sum[0] += (px >> 16) & 0xff;
            sum[1] += (px >> 8) & 0xff;
            sum[2] += px & 0xff;
        }
    }

    for ry in 0..rh {
        if ry > r {
            let leave_row = &temp[(ry - r - 1) * rw..(ry - r) * rw];
            for (sum, &px) in col_sums.iter_mut().zip(leave_row.iter()) {
                sum[0] -= (px >> 16) & 0xff;
                sum[1] -= (px >> 8) & 0xff;
                sum[2] -= px & 0xff;
            }
        }
        if ry > 0 && ry + r < rh {
            let enter_row = &temp[(ry + r) * rw..(ry + r + 1) * rw];
            for (sum, &px) in col_sums.iter_mut().zip(enter_row.iter()) {
                sum[0] += (px >> 16) & 0xff;
                sum[1] += (px >> 8) & 0xff;
                sum[2] += px & 0xff;
            }
        }
        let y_lo = ry.saturating_sub(r);
        let y_hi = (ry + r).min(rh - 1);
        let vc = y_hi - y_lo + 1;
        let dst_row = &mut buf[(y0 + ry) * stride + x0..(y0 + ry) * stride + x0 + rw];

        let fy = ry as f32 + 0.5;
        let dy = if fy < rad {
            rad - fy
        } else if fy > rh_f - rad {
            fy - (rh_f - rad)
        } else {
            0.0
        };
        if dy == 0.0 || rad <= 0.5 {
            for (dst, sum) in dst_row.iter_mut().zip(col_sums.iter()) {
                let nr = (div(sum[0], vc) * inv + tr) >> 8;
                let ng = (div(sum[1], vc) * inv + tg) >> 8;
                let nb = (div(sum[2], vc) * inv + tb) >> 8;
                *dst = 0xFF00_0000 | (nr << 16) | (ng << 8) | nb;
            }
        } else {
            let dy2 = dy * dy;
            for (rx, (dst, sum)) in dst_row.iter_mut().zip(col_sums.iter()).enumerate() {
                let fx = rx as f32 + 0.5;
                let dx = if fx < rad {
                    rad - fx
                } else if fx > rw_f - rad {
                    fx - (rw_f - rad)
                } else {
                    0.0
                };
                if dx == 0.0 {
                    let nr = (div(sum[0], vc) * inv + tr) >> 8;
                    let ng = (div(sum[1], vc) * inv + tg) >> 8;
                    let nb = (div(sum[2], vc) * inv + tb) >> 8;
                    *dst = 0xFF00_0000 | (nr << 16) | (ng << 8) | nb;
                    continue;
                }
                let dist = (dx * dx + dy2).sqrt() - rad;
                if dist <= -0.5 {
                    let nr = (div(sum[0], vc) * inv + tr) >> 8;
                    let ng = (div(sum[1], vc) * inv + tg) >> 8;
                    let nb = (div(sum[2], vc) * inv + tb) >> 8;
                    *dst = 0xFF00_0000 | (nr << 16) | (ng << 8) | nb;
                } else if dist < 0.5 {
                    let cov = ((0.5 - dist).clamp(0.0, 1.0) * 256.0).round() as u32;
                    let icov = 256 - cov;
                    let nr = (div(sum[0], vc) * inv + tr) >> 8;
                    let ng = (div(sum[1], vc) * inv + tg) >> 8;
                    let nb = (div(sum[2], vc) * inv + tb) >> 8;
                    let bg = *dst;
                    let fr = (nr * cov + ((bg >> 16) & 0xff) * icov) >> 8;
                    let fg = (ng * cov + ((bg >> 8) & 0xff) * icov) >> 8;
                    let fb = (nb * cov + (bg & 0xff) * icov) >> 8;
                    *dst = 0xFF00_0000 | (fr << 16) | (fg << 8) | fb;
                }
            }
        }
    }
    if need <= 262_144 {
        let mut snapshot = vec![0_u32; need];
        for ry in 0..rh {
            let src_row = &buf[(y0 + ry) * stride + x0..(y0 + ry) * stride + x0 + rw];
            snapshot[ry * rw..(ry + 1) * rw].copy_from_slice(src_row);
        }
        scratch.frosted_cache.insert(cache_key, snapshot);
    }
}

fn apply_mosaic_to_argb(
    buf: &mut [u32],
    orig_argb: &[u32],
    mon_w: u32,
    mon_h: u32,
    sel: PhysicalRect,
    prim: &DrawPrimitive,
) {
    match prim {
        DrawPrimitive::PixelateRect {
            x,
            y,
            w,
            h,
            block_px,
        } => {
            let block = (*block_px).max(4) as i32;
            let x1 = (sel.x + x.floor() as i32).max(sel.x);
            let y1 = (sel.y + y.floor() as i32).max(sel.y);
            let x2 = (sel.x + (x + w).ceil() as i32).min(sel.x + i32::try_from(sel.w).unwrap_or(0));
            let y2 = (sel.y + (y + h).ceil() as i32).min(sel.y + i32::try_from(sel.h).unwrap_or(0));
            pixelate_grid_argb(
                buf, orig_argb, mon_w, mon_h, sel, x1, y1, x2, y2, block, None,
            );
        }
        DrawPrimitive::PixelateStroke {
            points,
            radius_px,
            block_px,
        } => {
            if points.is_empty() {
                return;
            }
            let block = (*block_px).max(4) as i32;
            let r = radius_px.max(4.0);
            let (mut min_x, mut min_y, mut max_x, mut max_y) =
                (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for p in points {
                min_x = min_x.min(p.x - r);
                min_y = min_y.min(p.y - r);
                max_x = max_x.max(p.x + r);
                max_y = max_y.max(p.y + r);
            }
            let x1 = (sel.x + min_x.floor() as i32).max(sel.x);
            let y1 = (sel.y + min_y.floor() as i32).max(sel.y);
            let x2 = (sel.x + max_x.ceil() as i32).min(sel.x + i32::try_from(sel.w).unwrap_or(0));
            let y2 = (sel.y + max_y.ceil() as i32).min(sel.y + i32::try_from(sel.h).unwrap_or(0));
            pixelate_grid_argb(
                buf,
                orig_argb,
                mon_w,
                mon_h,
                sel,
                x1,
                y1,
                x2,
                y2,
                block,
                Some((points.as_slice(), r * r)),
            );
        }
        DrawPrimitive::Arrow { .. }
        | DrawPrimitive::ShapeAnnotate { .. }
        | DrawPrimitive::MarkerStroke { .. }
        | DrawPrimitive::StepCounter { .. }
        | DrawPrimitive::TextSticker { .. }
        | DrawPrimitive::CalloutSticker { .. }
        | DrawPrimitive::EmojiSticker { .. }
        | DrawPrimitive::MagnifierLoupe { .. }
        | DrawPrimitive::SpotlightHighlight { .. } => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn pixelate_grid_argb(
    buf: &mut [u32],
    orig_argb: &[u32],
    mon_w: u32,
    mon_h: u32,
    sel: PhysicalRect,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    block: i32,
    stroke: Option<(&[CanvasLocalPt], f32)>,
) {
    if x2 <= x1 || y2 <= y1 {
        return;
    }
    let mw = i32::try_from(mon_w).unwrap_or(0);
    let mh = i32::try_from(mon_h).unwrap_or(0);
    let stride = mon_w as usize;
    let bx_start = ((x1 - sel.x) / block) * block + sel.x;
    let by_start = ((y1 - sel.y) / block) * block + sel.y;

    let mut by = by_start;
    while by < y2 {
        let cy = (by + block / 2).clamp(0, mh.saturating_sub(1));
        let sample_row = (cy as usize) * stride;
        let px_y1 = by.max(y1).max(0);
        let px_y2 = (by + block).min(y2).min(mh);
        let mut bx = bx_start;
        while bx < x2 {
            let cx = (bx + block / 2).clamp(0, mw.saturating_sub(1));
            let active = match stroke {
                None => true,
                Some((pts, r_sq)) => {
                    let lx = (cx - sel.x) as f32;
                    let ly = (cy - sel.y) as f32;
                    pts.iter().any(|p| {
                        let dx = lx - p.x;
                        let dy = ly - p.y;
                        dx * dx + dy * dy <= r_sq
                    })
                }
            };
            if active && sample_row + (cx as usize) < orig_argb.len() {
                let color = orig_argb[sample_row + (cx as usize)];
                let px_x1 = bx.max(x1).max(0) as usize;
                let px_x2 = (bx + block).min(x2).min(mw) as usize;
                if px_x2 > px_x1 {
                    for py in px_y1..px_y2 {
                        let row_off = (py as usize) * stride;
                        if row_off + px_x2 <= buf.len() {
                            buf[row_off + px_x1..row_off + px_x2].fill(color);
                        }
                    }
                }
            }
            bx += block;
        }
        by += block;
    }
}

struct MosaicRegionParams<'a> {
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    block: i32,
    stroke: Option<(&'a [CanvasLocalPt], f32)>,
}

fn apply_mosaic_to_crop_rgba(
    out_rgba: &mut [u8],
    orig_crop: &[u8],
    w: u32,
    h: u32,
    prim: &DrawPrimitive,
    row_pts: &mut Vec<CanvasLocalPt>,
) {
    let wi = i32::try_from(w).unwrap_or(0);
    let hi = i32::try_from(h).unwrap_or(0);
    let params = match prim {
        DrawPrimitive::PixelateRect {
            x,
            y,
            w: rw,
            h: rh,
            block_px,
        } => MosaicRegionParams {
            x1: (x.floor() as i32).clamp(0, wi),
            y1: (y.floor() as i32).clamp(0, hi),
            x2: ((x + rw).ceil() as i32).clamp(0, wi),
            y2: ((y + rh).ceil() as i32).clamp(0, hi),
            block: (*block_px).clamp(4, 256) as i32,
            stroke: None,
        },
        DrawPrimitive::PixelateStroke {
            points,
            radius_px,
            block_px,
        } => {
            if points.is_empty() {
                return;
            }
            let r = radius_px.max(4.0);
            let (mut min_x, mut min_y, mut max_x, mut max_y) =
                (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for p in points {
                min_x = min_x.min(p.x - r);
                min_y = min_y.min(p.y - r);
                max_x = max_x.max(p.x + r);
                max_y = max_y.max(p.y + r);
            }
            MosaicRegionParams {
                x1: (min_x.floor() as i32).clamp(0, wi),
                y1: (min_y.floor() as i32).clamp(0, hi),
                x2: (max_x.ceil() as i32).clamp(0, wi),
                y2: (max_y.ceil() as i32).clamp(0, hi),
                block: (*block_px).clamp(4, 256) as i32,
                stroke: Some((points.as_slice(), r)),
            }
        }
        DrawPrimitive::Arrow { .. }
        | DrawPrimitive::ShapeAnnotate { .. }
        | DrawPrimitive::MarkerStroke { .. }
        | DrawPrimitive::StepCounter { .. }
        | DrawPrimitive::TextSticker { .. }
        | DrawPrimitive::CalloutSticker { .. }
        | DrawPrimitive::EmojiSticker { .. }
        | DrawPrimitive::MagnifierLoupe { .. }
        | DrawPrimitive::SpotlightHighlight { .. } => return,
    };

    let (x1, y1, x2, y2, block, stroke) = (
        params.x1,
        params.y1,
        params.x2,
        params.y2,
        params.block,
        params.stroke,
    );

    let stride_bytes = (w as usize) * 4;
    let bx_start = (x1 / block) * block;
    let by_start = (y1 / block) * block;
    let mut by = by_start;
    while by < y2 {
        let px_y1 = by.max(y1) as usize;
        let px_y2 = (by + block).min(y2) as usize;
        if px_y2 > px_y1 {
            let cy = (by + block / 2).clamp(0, hi.saturating_sub(1)) as f32;
            let row_band_r_sq = if let Some((pts, r)) = stroke {
                row_pts.clear();
                for &p in pts {
                    if (cy - p.y).abs() <= r {
                        row_pts.push(p);
                    }
                }
                if row_pts.is_empty() {
                    by += block;
                    continue;
                }
                Some(r * r)
            } else {
                None
            };
            let mut bx = bx_start;
            while bx < x2 {
                let px_x1 = bx.max(x1) as usize;
                let px_x2 = (bx + block).min(x2) as usize;
                if px_x2 > px_x1 {
                    let cx = (bx + block / 2).clamp(0, wi.saturating_sub(1)) as f32;
                    let active = match row_band_r_sq {
                        None => true,
                        Some(r_sq) => row_pts.iter().any(|p| {
                            let dx = cx - p.x;
                            let dy = cy - p.y;
                            dx * dx + dy * dy <= r_sq
                        }),
                    };
                    if active {
                        let span = (px_x2 - px_x1) as u32;
                        let cnt = ((px_y2 - px_y1) as u32) * span;
                        let (mut sr, mut sg, mut sb) = (0_u32, 0_u32, 0_u32);
                        let row_b1 = px_x1 * 4;
                        let row_b2 = px_x2 * 4;
                        for py in px_y1..px_y2 {
                            let row_slice =
                                &orig_crop[py * stride_bytes + row_b1..py * stride_bytes + row_b2];
                            for px in row_slice.as_chunks::<4>().0 {
                                sr += u32::from(px[0]);
                                sg += u32::from(px[1]);
                                sb += u32::from(px[2]);
                            }
                        }
                        if let (Some(ar), Some(ag), Some(ab)) = (
                            sr.checked_div(cnt),
                            sg.checked_div(cnt),
                            sb.checked_div(cnt),
                        ) {
                            let (ar, ag, ab) = (ar as u8, ag as u8, ab as u8);
                            for py in px_y1..px_y2 {
                                let dst_slice = &mut out_rgba
                                    [py * stride_bytes + row_b1..py * stride_bytes + row_b2];
                                for px in dst_slice.as_chunks_mut::<4>().0 {
                                    px[0] = ar;
                                    px[1] = ag;
                                    px[2] = ab;
                                }
                            }
                        }
                    }
                }
                bx += block;
            }
        }
        by += block;
    }
}

/// 实时绘制马赛克选区边框提示: 无论底图多黑/多白, 一眼看清正在覆盖的准确范围.
fn draw_mosaic_live_preview_outline(
    pm: &mut PixmapMut<'_>,
    sel: PhysicalRect,
    prim: &DrawPrimitive,
    scale: f32,
    theme: &PlatformTheme,
) {
    let DrawPrimitive::PixelateRect { x, y, w, h, .. } = prim else {
        return;
    };
    if *w < 4.0 || *h < 4.0 {
        return;
    }
    let rx = sel.x as f32 + *x;
    let ry = sel.y as f32 + *y;
    let Some(rect) = tiny_skia::Rect::from_xywh(rx, ry, *w, *h) else {
        return;
    };
    let path = PathBuilder::from_rect(rect);

    let dash = StrokeDash::new(vec![6.0 * scale, 4.0 * scale], 0.0);
    for (color, width) in [
        ([0, 0, 0, 175], 2.2 * scale),
        ([255, 255, 255, 240], 1.3 * scale),
    ] {
        let stroke = Stroke {
            width,
            dash: dash.clone(),
            ..Stroke::default()
        };
        stroke_solid_path(pm, &path, color, &stroke);
    }

    // 四个高亮角标 + 实时像素尺寸小标签
    let tick = (7.0 * scale).min(*w * 0.35).min(*h * 0.35);
    let corner_color = [theme.accent[0], theme.accent[1], theme.accent[2], 255];
    let corner_stroke = Stroke {
        width: 2.0 * scale,
        line_cap: tiny_skia::LineCap::Square,
        ..Stroke::default()
    };
    let mut pb = PathBuilder::new();
    pb.move_to(rx, ry + tick);
    pb.line_to(rx, ry);
    pb.line_to(rx + tick, ry);
    pb.move_to(rx + *w - tick, ry);
    pb.line_to(rx + *w, ry);
    pb.line_to(rx + *w, ry + tick);
    pb.move_to(rx, ry + *h - tick);
    pb.line_to(rx, ry + *h);
    pb.line_to(rx + tick, ry + *h);
    pb.move_to(rx + *w - tick, ry + *h);
    pb.line_to(rx + *w, ry + *h);
    pb.line_to(rx + *w, ry + *h - tick);
    if let Some(cp) = pb.finish() {
        stroke_solid_path(pm, &cp, corner_color, &corner_stroke);
    }

    let dim_txt = format!("{} × {}", w.round() as u32, h.round() as u32);
    let font_px = 10.0 * scale;
    let (tw, _) = TextEngine::global().measure(&dim_txt, font_px, true);
    let px = 6.0 * scale;
    let py = 3.0 * scale;
    let tag_r = PhysicalRect {
        x: rx.round() as i32,
        y: (ry - font_px * 1.2 - py * 2.0 - 4.0 * scale).round() as i32,
        w: (tw + px * 2.0).ceil() as u32,
        h: (font_px * 1.2 + py * 2.0).ceil() as u32,
    };
    if tag_r.y >= sel.y {
        fill_rounded_rect(pm, tag_r, 4.0 * scale, [16, 16, 20, 210]);
        TextEngine::global().draw(
            pm,
            &dim_txt,
            tag_r.x as f32 + px,
            tag_r.y as f32 + py,
            font_px,
            [245, 245, 247, 255],
            true,
        );
    }
}

fn draw_highlight_live_preview_outline(
    pm: &mut PixmapMut<'_>,
    sel: PhysicalRect,
    prim: &DrawPrimitive,
    scale: f32,
) {
    let DrawPrimitive::SpotlightHighlight {
        x,
        y,
        w,
        h,
        corner_radius_px,
        ..
    } = prim
    else {
        return;
    };
    if *w < 4.0 || *h < 4.0 {
        return;
    }
    let rx = sel.x as f32 + *x;
    let ry = sel.y as f32 + *y;
    let path = if *corner_radius_px > 0.5 {
        rounded_rect_path(rx, ry, *w, *h, *corner_radius_px)
    } else {
        tiny_skia::Rect::from_xywh(rx, ry, *w, *h).map(PathBuilder::from_rect)
    };
    let Some(path) = path else {
        return;
    };
    let dash = StrokeDash::new(vec![5.0 * scale, 4.0 * scale], 0.0);
    for (color, width) in [
        ([0, 0, 0, 175], 2.0 * scale),
        ([255, 255, 255, 240], 1.15 * scale),
    ] {
        let stroke = Stroke {
            width,
            dash: dash.clone(),
            ..Stroke::default()
        };
        stroke_solid_path(pm, &path, color, &stroke);
    }
}

fn clip_pixmap_to_rect(pm: &mut PixmapMut<'_>, rect: PhysicalRect) {
    let pw = pm.width() as usize;
    let ph = pm.height() as usize;
    let x0 = usize::try_from(rect.x.max(0)).unwrap_or(0).min(pw);
    let y0 = usize::try_from(rect.y.max(0)).unwrap_or(0).min(ph);
    let x1 = usize::try_from(
        rect.x
            .saturating_add(i32::try_from(rect.w).unwrap_or(0))
            .max(0),
    )
    .unwrap_or(0)
    .min(pw);
    let y1 = usize::try_from(
        rect.y
            .saturating_add(i32::try_from(rect.h).unwrap_or(0))
            .max(0),
    )
    .unwrap_or(0)
    .min(ph);
    let data = pm.data_mut();
    let row_bytes = pw * 4;
    if y0 > 0 {
        data[..y0 * row_bytes].fill(0);
    }
    if y1 < ph {
        data[y1 * row_bytes..].fill(0);
    }
    if x0 > 0 || x1 < pw {
        for y in y0..y1 {
            let row = &mut data[y * row_bytes..(y + 1) * row_bytes];
            if x0 > 0 {
                row[..x0 * 4].fill(0);
            }
            if x1 < pw {
                row[x1 * 4..].fill(0);
            }
        }
    }
}

fn compute_annotation_dirty_rect(
    sel: PhysicalRect,
    state: &OverlayRenderState<'_>,
    scale: f32,
) -> Option<PhysicalRect> {
    if state.active_text_edit.is_some() {
        return Some(sel);
    }
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    let mut include_bounds = |b: CanvasBounds| {
        if b.max_x >= b.min_x && b.max_y >= b.min_y {
            min_x = min_x.min(b.min_x);
            min_y = min_y.min(b.min_y);
            max_x = max_x.max(b.max_x);
            max_y = max_y.max(b.max_y);
        }
    };
    if let Some(hb) = state.marker_hover_line {
        include_bounds(hb);
    }
    if let Some(mq) = state.marquee_local {
        include_bounds(mq);
    }
    for item in state.items {
        include_bounds(item.primitive.bounds());
    }
    for prim in state.preview {
        include_bounds(prim.bounds());
    }
    if min_x >= max_x || min_y >= max_y {
        return None;
    }
    let margin = 10.0 * scale;
    let gx1 = (sel.x as f32 + min_x - margin).floor() as i32;
    let gy1 = (sel.y as f32 + min_y - margin).floor() as i32;
    let gx2 = (sel.x as f32 + max_x + margin).ceil() as i32;
    let gy2 = (sel.y as f32 + max_y + margin).ceil() as i32;
    Some(PhysicalRect {
        x: gx1,
        y: gy1,
        w: u32::try_from((gx2 - gx1).max(1)).unwrap_or(1),
        h: u32::try_from((gy2 - gy1).max(1)).unwrap_or(1),
    })
}

#[allow(clippy::too_many_arguments)]
fn draw_selected_annotation_overlays(
    pm: &mut PixmapMut<'_>,
    sel: PhysicalRect,
    items: &[AnnotationItem],
    selected_ids: &[u64],
    editing_text_item_id: Option<u64>,
    marquee_local: Option<CanvasBounds>,
    scale: f32,
    theme: &PlatformTheme,
) {
    let sx = sel.x as f32;
    let sy = sel.y as f32;
    if !selected_ids.is_empty() {
        let dash = StrokeDash::new(vec![5.0 * scale, 3.5 * scale], 0.0);
        for item in items {
            if !selected_ids.contains(&item.id) || editing_text_item_id == Some(item.id) {
                continue;
            }
            let outline_path = match item.primitive {
                DrawPrimitive::SpotlightHighlight {
                    x,
                    y,
                    w,
                    h,
                    corner_radius_px,
                    ..
                } if corner_radius_px > 0.5 => {
                    let eff_r = corner_radius_px.min(w.min(h) * 0.5);
                    rounded_rect_path(sx + x, sy + y, w.max(6.0), h.max(6.0), eff_r)
                }
                _ => {
                    let b = item.primitive.bounds();
                    let bw = b.width().max(6.0);
                    let bh = b.height().max(6.0);
                    tiny_skia::Rect::from_xywh(sx + b.min_x, sy + b.min_y, bw, bh)
                        .map(PathBuilder::from_rect)
                }
            };
            if let Some(path) = outline_path {
                stroke_solid_path(
                    pm,
                    &path,
                    [0, 0, 0, 160],
                    &Stroke {
                        width: 2.0 * scale,
                        dash: dash.clone(),
                        ..Stroke::default()
                    },
                );
                stroke_solid_path(
                    pm,
                    &path,
                    [theme.accent[0], theme.accent[1], theme.accent[2], 235],
                    &Stroke {
                        width: 1.2 * scale,
                        dash: dash.clone(),
                        ..Stroke::default()
                    },
                );
            }
            if let Some((a, e)) = item.primitive.arrow_handles() {
                for pt in [a, e] {
                    let hx = sx + pt.x;
                    let hy = sy + pt.y;
                    let hr = 4.6 * scale;
                    draw_circle(pm, hx, hy + 0.7 * scale, hr + 1.0 * scale, [0, 0, 0, 100]);
                    draw_circle(pm, hx, hy, hr, [255, 255, 255, 255]);
                    draw_circle_stroke(pm, hx, hy, hr, theme.accent, 1.5 * scale);
                }
            } else if selected_ids.len() == 1 {
                for (_, pt) in item.primitive.resize_handles() {
                    let hx = sx + pt.x;
                    let hy = sy + pt.y;
                    let hr = 4.2 * scale;
                    draw_circle(pm, hx, hy + 0.65 * scale, hr + 0.9 * scale, [0, 0, 0, 100]);
                    draw_circle(pm, hx, hy, hr, [255, 255, 255, 255]);
                    draw_circle_stroke(pm, hx, hy, hr, theme.accent, 1.35 * scale);
                }
                if let Some((center, tip, _)) = item.primitive.sticker_pointer_handle() {
                    let tx = sx + tip.x;
                    let ty = sy + tip.y;
                    let cx = sx + center.x;
                    let cy = sy + center.y;
                    let mut pb = PathBuilder::new();
                    pb.move_to(cx, cy);
                    pb.line_to(tx, ty);
                    if let Some(p) = pb.finish() {
                        stroke_solid_path(
                            pm,
                            &p,
                            [theme.accent[0], theme.accent[1], theme.accent[2], 140],
                            &Stroke {
                                width: 1.2 * scale,
                                ..Stroke::default()
                            },
                        );
                    }
                    let hr = 4.5 * scale;
                    draw_circle(pm, tx, ty + 0.65 * scale, hr + 0.9 * scale, [0, 0, 0, 100]);
                    draw_circle(
                        pm,
                        tx,
                        ty,
                        hr,
                        [theme.accent[0], theme.accent[1], theme.accent[2], 255],
                    );
                    draw_circle_stroke(pm, tx, ty, hr, [255, 255, 255, 255], 1.35 * scale);
                }
            }
            if let DrawPrimitive::MagnifierLoupe {
                center,
                sample_center,
                radius_px,
                zoom,
                ..
            } = item.primitive
                && (sample_center.x - center.x).hypot(sample_center.y - center.y) > 2.0
            {
                let scx = sx + sample_center.x;
                let scy = sy + sample_center.y;
                let lcx = sx + center.x;
                let lcy = sy + center.y;
                let src_r = (radius_px / zoom.clamp(1.2, 6.0)).clamp(5.0 * scale, radius_px);
                let mut pb = PathBuilder::new();
                pb.move_to(scx, scy);
                pb.line_to(lcx, lcy);
                if let Some(guide) = pb.finish() {
                    stroke_solid_path(
                        pm,
                        &guide,
                        [255, 255, 255, 190],
                        &Stroke {
                            width: 1.4 * scale,
                            dash: dash.clone(),
                            ..Stroke::default()
                        },
                    );
                }
                draw_circle_stroke(pm, scx, scy, src_r, [0, 0, 0, 160], 2.4 * scale);
                draw_circle_stroke(pm, scx, scy, src_r, [10, 132, 255, 235], 1.4 * scale);
                draw_circle(pm, scx, scy, 2.5 * scale, [255, 255, 255, 240]);
            }
        }
    }

    if let Some(mq) = marquee_local
        && let Some(rect) = tiny_skia::Rect::from_xywh(
            sx + mq.min_x,
            sy + mq.min_y,
            mq.width().max(1.0),
            mq.height().max(1.0),
        )
    {
        let path = PathBuilder::from_rect(rect);
        fill_solid_path(
            pm,
            &path,
            [theme.accent[0], theme.accent[1], theme.accent[2], 36],
        );
        stroke_solid_path(
            pm,
            &path,
            [theme.accent[0], theme.accent[1], theme.accent[2], 225],
            &Stroke {
                width: 1.2 * scale,
                ..Stroke::default()
            },
        );
    }
}

fn draw_vector_primitive(pm: &mut PixmapMut<'_>, sel: PhysicalRect, prim: &DrawPrimitive) {
    let ox = sel.x as f32;
    let oy = sel.y as f32;
    match prim {
        DrawPrimitive::Arrow {
            start,
            end,
            color,
            stroke_px,
            style,
        } => {
            draw_sketch_arrow(
                pm,
                ox + start.x,
                oy + start.y,
                ox + end.x,
                oy + end.y,
                *color,
                *stroke_px,
                *style,
            );
        }
        DrawPrimitive::ShapeAnnotate {
            kind,
            filled,
            x,
            y,
            w,
            h,
            color,
            stroke_px,
        } => {
            draw_sketch_shape(
                pm,
                *kind,
                *filled,
                ox + *x,
                oy + *y,
                *w,
                *h,
                *color,
                *stroke_px,
            );
        }
        DrawPrimitive::TextSticker {
            pos,
            text,
            color,
            font_px,
        } => {
            draw_text_sticker(
                pm,
                CanvasLocalPt {
                    x: ox + pos.x,
                    y: oy + pos.y,
                },
                text,
                None,
                *color,
                *font_px,
                false,
                None,
                None,
            );
        }
        DrawPrimitive::CalloutSticker {
            center,
            size_px,
            kind,
            color,
            pointer_angle,
        } => {
            draw_callout_sticker(
                pm,
                CanvasLocalPt {
                    x: ox + center.x,
                    y: oy + center.y,
                },
                *size_px,
                *kind,
                *color,
                *pointer_angle,
            );
        }
        DrawPrimitive::EmojiSticker {
            center,
            size_px,
            emoji,
        } => {
            render_emoji_sticker(
                pm,
                CanvasLocalPt {
                    x: ox + center.x,
                    y: oy + center.y,
                },
                *size_px,
                emoji,
            );
        }
        DrawPrimitive::MarkerStroke {
            points,
            color,
            width_px,
            snapped,
        } => {
            if ox == 0.0 && oy == 0.0 {
                draw_marker_stroke(pm, points, *color, *width_px, *snapped);
            } else {
                let shifted: Vec<CanvasLocalPt> = points
                    .iter()
                    .map(|p| CanvasLocalPt {
                        x: ox + p.x,
                        y: oy + p.y,
                    })
                    .collect();
                draw_marker_stroke(pm, &shifted, *color, *width_px, *snapped);
            }
        }
        DrawPrimitive::StepCounter {
            center,
            number,
            color,
            radius_px,
        } => {
            draw_step_counter(
                pm,
                CanvasLocalPt {
                    x: ox + center.x,
                    y: oy + center.y,
                },
                *number,
                *color,
                *radius_px,
            );
        }
        _ => {}
    }
}

fn solid_paint(color: [u8; 4], anti_alias: bool) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(color[0], color[1], color[2], color[3]));
    paint.anti_alias = anti_alias;
    paint
}

fn fill_solid_path(pm: &mut PixmapMut<'_>, path: &tiny_skia::Path, color: [u8; 4]) {
    let paint = solid_paint(color, true);
    pm.fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
}

fn stroke_solid_path(
    pm: &mut PixmapMut<'_>,
    path: &tiny_skia::Path,
    color: [u8; 4],
    stroke: &Stroke,
) {
    let paint = solid_paint(color, true);
    pm.stroke_path(path, &paint, stroke, Transform::identity(), None);
}

fn draw_centered_text(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    text: &str,
    font_px: f32,
    color: [u8; 4],
    mono: bool,
) {
    let (tw, th) = TextEngine::global().measure(text, font_px, mono);
    let tx = rect.x as f32 + (rect.w as f32 - tw) * 0.5;
    let ty = rect.y as f32 + (rect.h as f32 - th) * 0.5;
    TextEngine::global().draw(pm, text, tx, ty, font_px, color, mono);
}

fn fill_rect(pm: &mut PixmapMut<'_>, r: PhysicalRect, color: [u8; 4]) {
    if r.w == 0 || r.h == 0 {
        return;
    }
    let Some(rect) = tiny_skia::Rect::from_xywh(r.x as f32, r.y as f32, r.w as f32, r.h as f32)
    else {
        return;
    };
    let paint = solid_paint(color, false);
    pm.fill_rect(rect, &paint, Transform::identity(), None);
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<tiny_skia::Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let rad = radius.min(w * 0.5).min(h * 0.5).max(0.0);
    let k = rad * 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(x + rad, y);
    pb.line_to(x + w - rad, y);
    pb.cubic_to(x + w - rad + k, y, x + w, y + rad - k, x + w, y + rad);
    pb.line_to(x + w, y + h - rad);
    pb.cubic_to(
        x + w,
        y + h - rad + k,
        x + w - rad + k,
        y + h,
        x + w - rad,
        y + h,
    );
    pb.line_to(x + rad, y + h);
    pb.cubic_to(x + rad - k, y + h, x, y + h - rad + k, x, y + h - rad);
    pb.line_to(x, y + rad);
    pb.cubic_to(x, y + rad - k, x + rad - k, y, x + rad, y);
    pb.close();
    pb.finish()
}

fn fill_rounded_rect(pm: &mut PixmapMut<'_>, r: PhysicalRect, radius: f32, color: [u8; 4]) {
    if r.w == 0 || r.h == 0 {
        return;
    }
    if let Some(path) = rounded_rect_path(r.x as f32, r.y as f32, r.w as f32, r.h as f32, radius) {
        fill_solid_path(pm, &path, color);
    }
}

#[allow(clippy::too_many_arguments)]
fn stroke_rounded_rect(
    pm: &mut PixmapMut<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    color: [u8; 4],
    width: f32,
) {
    if let Some(path) = rounded_rect_path(x, y, w, h, radius) {
        let stroke = Stroke {
            width,
            ..Stroke::default()
        };
        stroke_solid_path(pm, &path, color, &stroke);
    }
}

/// 为毛玻璃面板画柔和多层投影 + 外细暗描边 + 内高光镜面边线.
fn draw_panel_chrome(
    pm: &mut PixmapMut<'_>,
    r: PhysicalRect,
    radius: f32,
    theme: &PlatformTheme,
    heavy_shadow: bool,
) {
    let x = r.x as f32;
    let y = r.y as f32;
    let w = r.w as f32;
    let h = r.h as f32;

    if heavy_shadow {
        let base_a = f32::from(theme.shadow_alpha);
        for (expand, dy, mul) in [(6.0_f32, 4.0_f32, 0.28_f32), (2.5_f32, 2.0_f32, 0.52_f32)] {
            let alpha = (base_a * mul).round() as u8;
            stroke_rounded_rect(
                pm,
                x - expand * 0.5,
                y - expand * 0.5 + dy,
                w + expand,
                h + expand,
                radius + expand * 0.4,
                [0, 0, 0, alpha],
                expand,
            );
        }
    }

    // 1px 外暗描边 + 1px 内高光环
    stroke_rounded_rect(
        pm,
        x - 0.5,
        y - 0.5,
        w + 1.0,
        h + 1.0,
        radius + 0.5,
        theme.panel_outer_hairline,
        1.0,
    );
    stroke_rounded_rect(
        pm,
        x + 0.5,
        y + 0.5,
        (w - 1.0).max(1.0),
        (h - 1.0).max(1.0),
        (radius - 0.5).max(0.0),
        theme.panel_inner_rim,
        1.0,
    );
}

#[allow(clippy::too_many_arguments)]
fn fill_argb_rect_blend(
    buf: &mut [u32],
    mon_w: u32,
    mon_h: u32,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    rgba: [u8; 4],
) {
    let mw = i32::try_from(mon_w).unwrap_or(0);
    let mh = i32::try_from(mon_h).unwrap_or(0);
    let cx1 = x1.max(0);
    let cy1 = y1.max(0);
    let cx2 = x2.min(mw);
    let cy2 = y2.min(mh);
    if cx2 <= cx1 || cy2 <= cy1 || rgba[3] == 0 {
        return;
    }
    let a = u32::from(rgba[3]);
    let stride = mon_w as usize;
    if a == 255 {
        let px = pack_rgb(rgba[0], rgba[1], rgba[2]);
        for y in cy1..cy2 {
            let s = (y as usize) * stride;
            if s + (cx2 as usize) <= buf.len() {
                buf[s + (cx1 as usize)..s + (cx2 as usize)].fill(px);
            }
        }
        return;
    }
    let inv = 255 - a;
    let sr = u32::from(rgba[0]) * a;
    let sg = u32::from(rgba[1]) * a;
    let sb = u32::from(rgba[2]) * a;
    for y in cy1..cy2 {
        let s = (y as usize) * stride;
        let row_end = (s + (cx2 as usize)).min(buf.len());
        let row_start = (s + (cx1 as usize)).min(row_end);
        for px in &mut buf[row_start..row_end] {
            let bg = *px;
            let nr = (sr + ((bg >> 16) & 0xff) * inv) / 255;
            let ng = (sg + ((bg >> 8) & 0xff) * inv) / 255;
            let nb = (sb + (bg & 0xff) * inv) / 255;
            *px = 0xFF00_0000 | (nr << 16) | (ng << 8) | nb;
        }
    }
}

/// macOS 原生黑白交替 `4pt` 虚线选区边框 + 外部 `1px` 阴影描边 (`O(W + H)` 零分配直写).
fn draw_dashed_rect_direct(buf: &mut [u32], mon_w: u32, mon_h: u32, r: PhysicalRect, scale: f32) {
    let rw = i32::try_from(r.w).unwrap_or(0);
    let rh = i32::try_from(r.h).unwrap_or(0);
    let mw = i32::try_from(mon_w).unwrap_or(0);
    let mh = i32::try_from(mon_h).unwrap_or(0);
    if rw < 2 || rh < 2 {
        return;
    }
    let t = (1.0 * scale).round().max(1.0) as i32;
    let out_t = t;
    let x1 = r.x;
    let y1 = r.y;
    let x2 = r.x + rw;
    let y2 = r.y + rh;

    // 柔和暗影外衬, 确保纯白背景下黑白虚线仍 crisp 分明
    fill_argb_rect_blend(
        buf,
        mon_w,
        mon_h,
        x1 - out_t,
        y1 - out_t,
        x2 + out_t,
        y1,
        [0, 0, 0, 88],
    );
    fill_argb_rect_blend(
        buf,
        mon_w,
        mon_h,
        x1 - out_t,
        y2,
        x2 + out_t,
        y2 + out_t,
        [0, 0, 0, 88],
    );
    fill_argb_rect_blend(buf, mon_w, mon_h, x1 - out_t, y1, x1, y2, [0, 0, 0, 88]);
    fill_argb_rect_blend(buf, mon_w, mon_h, x2, y1, x2 + out_t, y2, [0, 0, 0, 88]);

    let period = (4.0 * scale).round().max(3.0) as i32;
    let period2 = period * 2;
    let white = pack_rgb(252, 252, 254);
    let dark = pack_rgb(28, 28, 32);
    let stride = mon_w as usize;

    let paint_h_line = |buf: &mut [u32], sy: i32| {
        for py in sy..(sy + t) {
            if py < 0 || py >= mh {
                continue;
            }
            let row = (py as usize) * stride;
            let cx1 = x1.max(0);
            let cx2 = x2.min(mw);
            for px in cx1..cx2 {
                let idx = row + (px as usize);
                if idx < buf.len() {
                    let phase = (px - x1).rem_euclid(period2);
                    buf[idx] = if phase < period { white } else { dark };
                }
            }
        }
    };
    let paint_v_line = |buf: &mut [u32], sx: i32| {
        let cy1 = (y1 + t).max(0);
        let cy2 = (y2 - t).min(mh);
        for py in cy1..cy2 {
            let phase = (py - y1).rem_euclid(period2);
            let c = if phase < period { white } else { dark };
            let row = (py as usize) * stride;
            for px in sx..(sx + t) {
                if px >= 0 && px < mw {
                    let idx = row + (px as usize);
                    if idx < buf.len() {
                        buf[idx] = c;
                    }
                }
            }
        }
    };

    paint_h_line(buf, y1);
    paint_h_line(buf, (y2 - t).max(y1));
    paint_v_line(buf, x1);
    paint_v_line(buf, (x2 - t).max(x1));
}

/// 异形选区 (圆角/椭圆/云朵/邮票) 黑白交替 4pt 虚线边缘描边.
fn draw_dashed_shape_outline(
    buf: &mut [u32],
    scratch: &mut OverlayScratch,
    mon_w: u32,
    mon_h: u32,
    sel: PhysicalRect,
    shape: &SelectionShape,
    scale: f32,
) {
    let pad = (4.0 * scale).ceil() as i32;
    scratch.render_subrect(buf, mon_w, mon_h, sel, pad, |pm, ls| {
        let Some(local_path) = build_shape_path(shape, ls.w as f32, ls.h as f32, scale) else {
            return;
        };
        let Some(path) = local_path.transform(Transform::from_translate(ls.x as f32, ls.y as f32))
        else {
            return;
        };
        let dash_len = (4.0 * scale).max(3.0);
        let w_stroke = Stroke {
            width: (1.5 * scale).max(1.2),
            dash: StrokeDash::new(vec![dash_len, dash_len], 0.0),
            ..Stroke::default()
        };
        let b_stroke = Stroke {
            width: (1.5 * scale).max(1.2),
            dash: StrokeDash::new(vec![dash_len, dash_len], dash_len),
            ..Stroke::default()
        };
        stroke_solid_path(pm, &path, [24, 24, 28, 225], &b_stroke);
        stroke_solid_path(pm, &path, [252, 252, 254, 245], &w_stroke);
    });
}

fn draw_crosshair_direct(buf: &mut [u32], cursor: PhysicalPx, mon_w: u32, mon_h: u32, scale: f32) {
    let mw = i32::try_from(mon_w).unwrap_or(0);
    let mh = i32::try_from(mon_h).unwrap_or(0);
    let shadow_w = (1.0 * scale + 1.0).round().max(2.0) as i32;
    let line_w = (1.0 * scale).round().max(1.0) as i32;
    let sy1 = cursor.y - shadow_w / 2;
    let sy2 = sy1 + shadow_w;
    let sx1 = cursor.x - shadow_w / 2;
    let sx2 = sx1 + shadow_w;
    fill_argb_rect_blend(buf, mon_w, mon_h, 0, sy1, mw, sy2, [0, 0, 0, 72]);
    fill_argb_rect_blend(buf, mon_w, mon_h, sx1, 0, sx2, sy1, [0, 0, 0, 72]);
    fill_argb_rect_blend(buf, mon_w, mon_h, sx1, sy2, sx2, mh, [0, 0, 0, 72]);

    let ly1 = cursor.y - (line_w - 1) / 2;
    let ly2 = ly1 + line_w;
    let lx1 = cursor.x - (line_w - 1) / 2;
    let lx2 = lx1 + line_w;
    fill_argb_rect_blend(buf, mon_w, mon_h, 0, ly1, mw, ly2, [255, 255, 255, 165]);
    fill_argb_rect_blend(buf, mon_w, mon_h, lx1, 0, lx2, ly1, [255, 255, 255, 165]);
    fill_argb_rect_blend(buf, mon_w, mon_h, lx1, ly2, lx2, mh, [255, 255, 255, 165]);
}

fn blend_subrect_premultiplied(
    dst: &mut [u32],
    mon_w: u32,
    mon_h: u32,
    rect: PhysicalRect,
    src_rgba_premul: &[u8],
) {
    let mw = i32::try_from(mon_w).unwrap_or(0);
    let mh = i32::try_from(mon_h).unwrap_or(0);
    let stride = mon_w as usize;
    let rw = rect.w as usize;
    let rh = rect.h as usize;
    let ry_start = (0_i32.max(-rect.y) as usize).min(rh);
    let ry_end = ((mh - rect.y).max(0) as usize).min(rh);
    let rx_start = (0_i32.max(-rect.x) as usize).min(rw);
    let rx_end = ((mw - rect.x).max(0) as usize).min(rw);
    if ry_end <= ry_start || rx_end <= rx_start {
        return;
    }
    let dx0 = (rect.x + rx_start as i32) as usize;
    let span = rx_end - rx_start;
    for ry in ry_start..ry_end {
        let dst_row = ((rect.y + ry as i32) as usize) * stride + dx0;
        let src_row = (ry * rw + rx_start) * 4;
        if dst_row + span > dst.len() || src_row + span * 4 > src_rgba_premul.len() {
            continue;
        }
        for (dst_px, s) in dst[dst_row..dst_row + span].iter_mut().zip(
            src_rgba_premul[src_row..src_row + span * 4]
                .as_chunks::<4>()
                .0,
        ) {
            let sa = u32::from(s[3]);
            if sa == 0 {
                continue;
            }
            if sa == 255 {
                *dst_px = pack_rgb(s[0], s[1], s[2]);
                continue;
            }
            let inv = 255 - sa;
            let bg = *dst_px;
            let nr = (u32::from(s[0]) + ((((bg >> 16) & 0xff) * inv) >> 8)).min(255);
            let ng = (u32::from(s[1]) + ((((bg >> 8) & 0xff) * inv) >> 8)).min(255);
            let nb = (u32::from(s[2]) + (((bg & 0xff) * inv) >> 8)).min(255);
            *dst_px = 0xFF00_0000 | (nr << 16) | (ng << 8) | nb;
        }
    }
}

/// 放大镜视野/倍率预设: `(每原像素显示逻辑 pt, 采样半径, 视野角标)`.
pub const MAG_PRESETS: [(f64, i32, &str); 3] = [
    (2.5, 26, "53px · ↕"),
    (4.0, 16, "33px · ↕"),
    (6.0, 11, "23px · ↕"),
];

struct MagnifierCard {
    card_rect: PhysicalRect,
    grid_rect: PhysicalRect,
    zoom: i32,
    grid_radius: i32,
    fov_label: &'static str,
}

fn compute_magnifier_card(
    mon_w: u32,
    mon_h: u32,
    cursor: PhysicalPx,
    scale: f64,
    zoom_idx: usize,
) -> Option<MagnifierCard> {
    let s = scale.clamp(1.0, 3.0);
    let (zoom_pt, grid_radius, fov_label) =
        MAG_PRESETS.get(zoom_idx).copied().unwrap_or(MAG_PRESETS[1]);
    let zoom = (zoom_pt * s).round().max(3.0) as i32;
    let grid_size = (grid_radius * 2 + 1) * zoom;
    let pad = (6.0 * s).round() as i32;
    let footer_h = (34.0 * s).round() as i32;
    let card_w = grid_size + pad * 2;
    let card_h = grid_size + pad * 2 + footer_h;
    let grid_x = pad;
    let offset = (20.0 * s).round() as i32;
    let margin = (10.0 * s).round() as i32;

    let mw = i32::try_from(mon_w).unwrap_or(0);
    let mh = i32::try_from(mon_h).unwrap_or(0);
    if mw < card_w + margin * 2 || mh < card_h + margin * 2 {
        return None;
    }

    let bx = if cursor.x + offset + card_w + margin <= mw {
        cursor.x + offset
    } else {
        cursor.x - offset - card_w
    }
    .clamp(margin, mw - card_w - margin);

    let by = if cursor.y + offset + card_h + margin <= mh {
        cursor.y + offset
    } else {
        cursor.y - offset - card_h
    }
    .clamp(margin, mh - card_h - margin);

    Some(MagnifierCard {
        card_rect: PhysicalRect {
            x: bx,
            y: by,
            w: u32::try_from(card_w).unwrap_or(1),
            h: u32::try_from(card_h).unwrap_or(1),
        },
        grid_rect: PhysicalRect {
            x: bx + grid_x,
            y: by + pad,
            w: u32::try_from(grid_size).unwrap_or(1),
            h: u32::try_from(grid_size).unwrap_or(1),
        },
        zoom,
        grid_radius,
        fov_label,
    })
}

fn draw_magnifier_pixels(
    buf: &mut [u32],
    orig_argb: &[u32],
    mon_w: u32,
    mon_h: u32,
    cursor: PhysicalPx,
    mag: &MagnifierCard,
) {
    let mw = i32::try_from(mon_w).unwrap_or(0);
    let mh = i32::try_from(mon_h).unwrap_or(0);
    let zoom = mag.zoom;
    let gr = mag.grid_radius;
    let gx0 = mag.grid_rect.x;
    let gy0 = mag.grid_rect.y;

    for gy in -gr..=gr {
        for gx in -gr..=gr {
            let sx = cursor.x + gx;
            let sy = cursor.y + gy;
            let sample = if sx >= 0 && sx < mw && sy >= 0 && sy < mh {
                orig_argb[(sy as usize) * (mon_w as usize) + (sx as usize)]
            } else {
                0x0016_161a
            };
            let px0 = gx0 + (gx + gr) * zoom;
            let py0 = gy0 + (gy + gr) * zoom;
            for dy in 0..zoom {
                let row = ((py0 + dy) as usize) * (mon_w as usize);
                for dx in 0..zoom {
                    let is_grid = dx == 0 || dy == 0;
                    let is_center = gx == 0
                        && gy == 0
                        && (dx == 0 || dy == 0 || dx == zoom - 1 || dy == zoom - 1);
                    // 全视窗贯通十字准星导轨: 让中心行/列在整张放大镜内直接拉出水平与垂直对齐线
                    let is_sight_rail = (gy == 0 && (dy == 0 || dy == zoom - 1))
                        || (gx == 0 && (dx == 0 || dx == zoom - 1));
                    let px = if is_center {
                        0xff38_bdf8
                    } else if is_sight_rail {
                        let r = ((((sample >> 16) & 0xff) * 140) + 56 * 116) >> 8;
                        let g = ((((sample >> 8) & 0xff) * 140) + 189 * 116) >> 8;
                        let b = (((sample & 0xff) * 140) + 248 * 116) >> 8;
                        0xFF00_0000 | (r << 16) | (g << 8) | b
                    } else if is_grid && zoom >= 5 {
                        let r = (((sample >> 16) & 0xff) * 218) >> 8;
                        let g = (((sample >> 8) & 0xff) * 218) >> 8;
                        let b = ((sample & 0xff) * 218) >> 8;
                        0xFF00_0000 | (r << 16) | (g << 8) | b
                    } else {
                        sample | 0xFF00_0000
                    };
                    let idx = row + (px0 + dx) as usize;
                    if idx < buf.len() {
                        buf[idx] = px;
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_magnifier_overlay(
    pm: &mut PixmapMut<'_>,
    cursor: PhysicalPx,
    sample_rgb: [u8; 3],
    local_card_rect: PhysicalRect,
    local_grid_rect: PhysicalRect,
    fov_label: &str,
    scale: f32,
    theme: &PlatformTheme,
) {
    draw_panel_chrome(
        pm,
        local_card_rect,
        theme.magnifier_radius_pt * scale,
        theme,
        true,
    );
    stroke_rounded_rect(
        pm,
        local_grid_rect.x as f32 + 0.5,
        local_grid_rect.y as f32 + 0.5,
        (local_grid_rect.w as f32 - 1.0).max(1.0),
        (local_grid_rect.h as f32 - 1.0).max(1.0),
        3.0 * scale,
        [255, 255, 255, 72],
        1.0,
    );

    let [sr, sg, sb] = sample_rgb;
    let footer_y =
        (local_grid_rect.y + i32::try_from(local_grid_rect.h).unwrap_or(0)) as f32 + 6.0 * scale;
    let text_left = local_grid_rect.x as f32 + 1.0 * scale;
    let swatch_r = 4.0 * scale;
    let swatch_cx = text_left + swatch_r;
    let swatch_cy = footer_y + 5.5 * scale;
    draw_circle(pm, swatch_cx, swatch_cy, swatch_r, [sr, sg, sb, 255]);
    draw_circle_stroke(
        pm,
        swatch_cx,
        swatch_cy,
        swatch_r,
        [255, 255, 255, 160],
        1.0,
    );

    let hex = format!("#{sr:02X}{sg:02X}{sb:02X}");
    TextEngine::global().draw(
        pm,
        &hex,
        swatch_cx + swatch_r + 5.0 * scale,
        footer_y,
        10.5 * scale,
        [245, 245, 247, 255],
        true,
    );

    let (fw, _) = TextEngine::global().measure(fov_label, 9.0 * scale, true);
    let fov_x = (local_grid_rect.x + i32::try_from(local_grid_rect.w).unwrap_or(0)) as f32
        - 2.0 * scale
        - fw;
    TextEngine::global().draw(
        pm,
        fov_label,
        fov_x.max(swatch_cx + swatch_r + 48.0 * scale),
        footer_y + 1.0 * scale,
        9.0 * scale,
        [120, 210, 255, 210],
        true,
    );

    let pos_txt = format!("{},{} · C HEX", cursor.x, cursor.y);
    TextEngine::global().draw(
        pm,
        &pos_txt,
        text_left,
        footer_y + 15.5 * scale,
        9.0 * scale,
        [176, 178, 188, 255],
        true,
    );
}

fn compute_tooltip_layout(
    state: &OverlayRenderState<'_>,
    mon_w: u32,
    mon_h: u32,
    s: f32,
) -> Option<(PhysicalRect, Cow<'static, str>)> {
    let hovered = state.hovered_toolbar?;
    let hit_box = state
        .toolbar
        .boxes
        .iter()
        .chain(
            state
                .toolbar
                .emoji_picker
                .iter()
                .flat_map(|ep| ep.boxes.iter()),
        )
        .chain(
            state
                .toolbar
                .variant_bar
                .iter()
                .flat_map(|vb| vb.items.iter().map(|(b, _)| b)),
        )
        .find(|b| b.hit == hovered)?;
    let ui = UiStrings::for_locale(state.locale);
    let v3 = V3UiStrings::for_locale(state.locale);
    let v4 = V4UiStrings::for_locale(state.locale);
    let v6 = V6UiStrings::for_locale(state.locale);
    let label: Cow<'static, str> = match hovered {
        ToolbarHit::Button(ToolbarButton::Select) => {
            Cow::Owned(format!("{} · {}", v3.select, v3.select_tip))
        }
        ToolbarHit::Button(ToolbarButton::Shape) => Cow::Owned(format!("{}  G", v3.shape)),
        ToolbarHit::Button(ToolbarButton::PixelSnap) => Cow::Borrowed(v6.pixel_snap_tip),
        ToolbarHit::Button(ToolbarButton::Arrow) => Cow::Borrowed(v4.arrow_tip),
        ToolbarHit::Button(ToolbarButton::ShapeAnnotate) => Cow::Borrowed(v4.shape_box_tip),
        ToolbarHit::Button(ToolbarButton::Marker) => Cow::Borrowed(v6.marker_tip),
        ToolbarHit::Button(ToolbarButton::Counter) => Cow::Borrowed(v6.counter_tip),
        ToolbarHit::Button(ToolbarButton::Text) => Cow::Borrowed(v4.text_tip),
        ToolbarHit::Button(ToolbarButton::Sticker) => Cow::Borrowed(v4.sticker_tip),
        ToolbarHit::Button(ToolbarButton::Emoji) => Cow::Borrowed(v4.emoji_tip),
        ToolbarHit::Button(ToolbarButton::Mosaic) => Cow::Owned(format!("{}  M", ui.mosaic)),
        ToolbarHit::Button(ToolbarButton::Highlight) => Cow::Owned(format!("{}  H", v3.highlight)),
        ToolbarHit::Button(ToolbarButton::Loupe) => Cow::Borrowed(v4.loupe_tip),
        ToolbarHit::Button(ToolbarButton::Backdrop) => Cow::Borrowed(v6.backdrop_tip),
        ToolbarHit::Button(ToolbarButton::Aspect) => Cow::Borrowed(v6.aspect_tip),
        ToolbarHit::Button(ToolbarButton::Undo) => Cow::Owned(format!("{}  Cmd+Z", ui.undo)),
        ToolbarHit::Button(ToolbarButton::Redo) => Cow::Owned(format!("{}  Shift+Cmd+Z", ui.redo)),
        ToolbarHit::Button(ToolbarButton::Ocr) => Cow::Borrowed(v4.ocr_tip),
        ToolbarHit::Button(ToolbarButton::Scroll) => Cow::Borrowed(v4.scroll_tip),
        ToolbarHit::Button(ToolbarButton::Pin) => Cow::Owned(format!("{}  P", ui.pin)),
        ToolbarHit::Button(ToolbarButton::Save) => {
            Cow::Owned(format!("{}  S / Shift+Enter", ui.save))
        }
        ToolbarHit::Button(ToolbarButton::SaveOptimized) => Cow::Borrowed(v6.save_optimized_tip),
        ToolbarHit::Button(ToolbarButton::Cancel) => Cow::Owned(format!("{}  Esc", ui.cancel)),
        ToolbarHit::Button(ToolbarButton::Copy) => Cow::Owned(format!("{}  Enter", ui.copy)),
        ToolbarHit::Button(ToolbarButton::External(idx)) => {
            let name = state
                .external_names
                .get(idx)
                .map_or("Plugin", String::as_str);
            Cow::Owned(name.to_string())
        }
        ToolbarHit::ShapeKind(idx) => {
            let kind_lbl = match idx {
                0 => v3.shape_rect,
                1 => v3.shape_rounded,
                2 => v3.shape_ellipse,
                3 => v3.shape_cloud,
                4 => v3.shape_stamp,
                _ => v3.shape_text,
            };
            Cow::Owned(format!("{kind_lbl} · {}", v3.shape_tip))
        }
        ToolbarHit::ShapeTextBox => Cow::Borrowed(v3.shape_tip),
        ToolbarHit::ArrowStyleKind(st) => {
            let kind_lbl = match st {
                ArrowStyle::Single => v4.arrow_single,
                ArrowStyle::Double => v4.arrow_double,
                ArrowStyle::Line => v4.arrow_line,
            };
            Cow::Owned(format!("{kind_lbl} · Tab"))
        }
        ToolbarHit::ShapeBoxKind(k) => {
            let kind_lbl = match k {
                AnnotateShapeKind::Rect => v4.shape_box_rect,
                AnnotateShapeKind::Ellipse => v4.shape_box_ellipse,
            };
            Cow::Owned(format!("{kind_lbl} · Tab"))
        }
        ToolbarHit::ShapeBoxFilled(filled) => Cow::Borrowed(if filled {
            v6.shape_filled_tip
        } else {
            v6.shape_outline_tip
        }),
        ToolbarHit::ShapeBoxWidth(_) | ToolbarHit::ShapeBoxFreeWidth => {
            Cow::Borrowed(v4.shape_box_tip)
        }
        ToolbarHit::MarkerWidth(_) | ToolbarHit::MarkerFreeWidth => Cow::Borrowed(v6.marker_tip),
        ToolbarHit::MarkerTextSnap => Cow::Borrowed(v6.marker_text_snap_tip),
        ToolbarHit::CounterDec | ToolbarHit::CounterInc | ToolbarHit::CounterValuePill => {
            Cow::Owned(format!(
                "{} #{}",
                v6.counter_label, state.counter_next_number
            ))
        }
        ToolbarHit::CounterSize(_) => Cow::Borrowed(v6.counter_tip),
        ToolbarHit::BackdropStyle(BackdropStyle::None) => Cow::Borrowed(v6.backdrop_none),
        ToolbarHit::BackdropStyle(BackdropStyle::SelfBlur) => Cow::Borrowed(v6.backdrop_blur),
        ToolbarHit::BackdropStyle(_) => Cow::Borrowed(v6.backdrop_tip),
        ToolbarHit::BackdropPadStep(_) => Cow::Owned(format!(
            "{}: {}pt",
            v6.backdrop_padding,
            state.backdrop_padding_pt.round() as i32
        )),
        ToolbarHit::BackdropRadiusToggle => Cow::Owned(format!(
            "{} · R{}pt",
            v6.backdrop_tip,
            state.backdrop_corner_radius_pt.round() as i32
        )),
        ToolbarHit::AspectWidthField
        | ToolbarHit::AspectHeightField
        | ToolbarHit::AspectDropdownToggle => Cow::Borrowed(v6.aspect_tip),
        ToolbarHit::AspectSwap => Cow::Borrowed(v6.aspect_swap_tip),
        ToolbarHit::AspectPresetItem(p) => Cow::Borrowed(p.localized_label(state.locale)),
        ToolbarHit::TextFontSize(_) | ToolbarHit::TextFreeSize => Cow::Borrowed(v4.text_tip),
        ToolbarHit::StickerCallout(_) => Cow::Borrowed(v4.sticker_tip),
        ToolbarHit::StickerPointerToggle => Cow::Borrowed(v4.sticker_pointer_tip),
        ToolbarHit::EmojiPickerToggle | ToolbarHit::EmojiSize(_) | ToolbarHit::EmojiFreeSize => {
            Cow::Borrowed(v4.emoji_tip)
        }
        ToolbarHit::EmojiPickerItem(rel_idx) => {
            if let Some(ep) = &state.toolbar.emoji_picker
                && let Some(&em_str) = ep.visible_emojis.get(rel_idx)
                && let Some(e) = emojis::get(em_str)
            {
                Cow::Owned(e.name().to_string())
            } else {
                Cow::Borrowed(v4.emoji_tip)
            }
        }
        ToolbarHit::EmojiGroup(g) => {
            let name = match g {
                0 => "Smileys & Emotion",
                1 => "People & Body",
                2 => "Animals & Nature",
                3 => "Food & Drink",
                4 => "Travel & Places",
                5 => "Activities",
                6 => "Objects",
                7 => "Symbols",
                _ => "Flags",
            };
            Cow::Borrowed(name)
        }
        ToolbarHit::MosaicMode(MosaicMode::Rect) => {
            Cow::Owned(format!("{} · {}  Tab", ui.mosaic_box, ui.mosaic_box_tip))
        }
        ToolbarHit::MosaicMode(MosaicMode::Brush) => Cow::Owned(format!(
            "{} · {}  Tab",
            ui.mosaic_brush, ui.mosaic_brush_tip
        )),
        ToolbarHit::ArrowFreeWidth | ToolbarHit::MosaicBlock(_) | ToolbarHit::MosaicFreeSize => {
            Cow::Borrowed(ui.mosaic_free)
        }
        ToolbarHit::HighlightRounded(rounded) => Cow::Owned(format!(
            "{} · {}",
            if rounded {
                v3.highlight_rounded
            } else {
                v3.highlight_sharp
            },
            v3.highlight_tip
        )),
        ToolbarHit::HighlightRadiusSlider => Cow::Owned(format!(
            "{} ({}px)",
            v4.highlight_radius_tip,
            state.highlight_corner_radius_pt.round() as i32
        )),
        ToolbarHit::HighlightOutline => Cow::Borrowed(v3.highlight_outline),
        ToolbarHit::HighlightDimPreset(idx) => {
            let txt = match idx {
                0 => v3.highlight_soft,
                1 => v3.highlight_medium,
                _ => v3.highlight_deep,
            };
            Cow::Owned(format!("{txt} · {}", v3.highlight_tip))
        }
        ToolbarHit::LoupeDragToggle(mode) => {
            let m_txt = match mode {
                LoupeDragMode::Lens => v4.loupe_mode_lens,
                LoupeDragMode::Content => v4.loupe_mode_content,
            };
            Cow::Owned(format!("{m_txt} · Tab"))
        }
        ToolbarHit::LoupeZoom(_) | ToolbarHit::LoupeFreeRadius => {
            Cow::Owned(format!("{}  ({:.1}×)", v4.loupe_tip, state.loupe_zoom))
        }
        ToolbarHit::LoupeBorder(_) | ToolbarHit::LoupeFreeBorder => Cow::Owned(format!(
            "{}: {}px · {}",
            v4.loupe_border,
            state.loupe_border_pt.round() as i32,
            v4.loupe_tip
        )),
        ToolbarHit::Variant(v) => match v {
            ElementVariantHit::ArrowStyle(st) => Cow::Borrowed(match st {
                ArrowStyle::Single => v4.arrow_single,
                ArrowStyle::Double => v4.arrow_double,
                ArrowStyle::Line => v4.arrow_line,
            }),
            ElementVariantHit::ShapeKind(k) => Cow::Borrowed(match k {
                AnnotateShapeKind::Rect => v4.shape_box_rect,
                AnnotateShapeKind::Ellipse => v4.shape_box_ellipse,
            }),
            ElementVariantHit::ShapeFilled(filled) => Cow::Borrowed(if filled {
                v6.shape_filled_tip
            } else {
                v6.shape_outline_tip
            }),
            ElementVariantHit::StickerKind(_) => Cow::Borrowed(v4.sticker_tip),
            ElementVariantHit::StickerPointer => Cow::Borrowed(v4.sticker_pointer_tip),
            ElementVariantHit::HighlightRounded(rounded) => Cow::Borrowed(if rounded {
                v3.highlight_rounded
            } else {
                v3.highlight_sharp
            }),
            ElementVariantHit::HighlightRadiusStep(_) => Cow::Owned(format!(
                "{} ({}px)",
                v4.highlight_radius_tip,
                state.highlight_corner_radius_pt.round() as i32
            )),
            ElementVariantHit::HighlightOutline => Cow::Borrowed(v3.highlight_outline),
            ElementVariantHit::HighlightDim(idx) => Cow::Borrowed(match idx {
                0 => v3.highlight_soft,
                1 => v3.highlight_medium,
                _ => v3.highlight_deep,
            }),
            ElementVariantHit::LoupeDrag(mode) => Cow::Borrowed(match mode {
                LoupeDragMode::Lens => v4.loupe_mode_lens,
                LoupeDragMode::Content => v4.loupe_mode_content,
            }),
            ElementVariantHit::LoupeZoom(idx) => {
                let z = LOUPE_ZOOMS.get(idx).copied().unwrap_or(2.0);
                Cow::Owned(format!("{z:.1}×"))
            }
            ElementVariantHit::MosaicBlock(idx) => {
                let blk = MOSAIC_BLOCK_SIZES.get(idx).copied().unwrap_or(14);
                Cow::Owned(format!("{} {blk}px", ui.mosaic))
            }
            ElementVariantHit::CounterStep(_) => Cow::Borrowed(v6.counter_label),
            ElementVariantHit::EmojiSwap => Cow::Borrowed(v4.emoji_tip),
        },
        _ => return None,
    };

    let font_px = 11.0 * s;
    let (tw, th) = TextEngine::global().measure(&label, font_px, false);
    let pad_x = 9.0 * s;
    let pad_y = 4.5 * s;
    let tw_u = (tw + pad_x * 2.0).ceil() as u32;
    let th_u = (th + pad_y * 2.0).ceil() as u32;

    let main_r = state.toolbar.main_rect?;
    let center_x = hit_box.rect.x + i32::try_from(hit_box.rect.w).unwrap_or(0) / 2;
    let max_x = (i32::try_from(mon_w).unwrap_or(0) - i32::try_from(tw_u).unwrap_or(0) - 6).max(6);
    let tx = (center_x - i32::try_from(tw_u).unwrap_or(0) / 2).clamp(6, max_x);

    let gap = (8.0 * s).round() as i32;
    let mon_hi = i32::try_from(mon_h).unwrap_or(0);
    let sel = state.selection;
    let main_is_below_sel = sel.is_some_and(|sr| {
        let sel_bot = sr.y + i32::try_from(sr.h).unwrap_or(0);
        main_r.y >= sel_bot - (6.0 * s) as i32
    });

    let th_i = i32::try_from(th_u).unwrap_or(0);
    let pop_rect_opt = state
        .toolbar
        .emoji_picker
        .as_ref()
        .and_then(|ep| ep.popover_rect);
    let top_bar_y = state
        .toolbar
        .sub_rect
        .map_or(main_r.y, |sr| main_r.y.min(sr.y));
    let hit_in_emoji_picker = matches!(
        hovered,
        ToolbarHit::EmojiPickerItem(_)
            | ToolbarHit::EmojiGroup(_)
            | ToolbarHit::EmojiSearchBox
            | ToolbarHit::EmojiSearchClear
    );

    let hit_in_sub = !matches!(hovered, ToolbarHit::Button(_));
    let mut ty = if matches!(hovered, ToolbarHit::Variant(_))
        && let Some(vb) = &state.toolbar.variant_bar
    {
        let above_vb = vb.bar_rect.y - th_i - gap;
        let below_vb = vb.bar_rect.y + i32::try_from(vb.bar_rect.h).unwrap_or(0) + gap;
        if above_vb >= 6 {
            above_vb
        } else {
            below_vb.min(mon_hi - th_i - 6)
        }
    } else if hit_in_emoji_picker && let Some(pop_r) = pop_rect_opt {
        let below_pop = pop_r.y + i32::try_from(pop_r.h).unwrap_or(0) + gap;
        let above_bars = top_bar_y - th_i - gap;
        if below_pop + th_i <= mon_hi - 6 {
            below_pop
        } else if above_bars >= 6 {
            above_bars
        } else {
            (pop_r.y - th_i - gap).max(6)
        }
    } else if hit_in_sub {
        if let Some(sub_r) = state.toolbar.sub_rect {
            if state.toolbar.sub_placed_below {
                let below_sub = sub_r.y + i32::try_from(sub_r.h).unwrap_or(0) + gap;
                if below_sub + th_i <= mon_hi - 6 {
                    below_sub
                } else {
                    (main_r.y - th_i - gap).max(6)
                }
            } else {
                (sub_r.y - th_i - gap).max(6)
            }
        } else {
            (main_r.y - th_i - gap).max(6)
        }
    } else if !state.toolbar.sub_placed_below && state.toolbar.sub_rect.is_some() {
        let below_main = main_r.y + i32::try_from(main_r.h).unwrap_or(0) + gap;
        if below_main + th_i <= mon_hi - 6 {
            below_main
        } else {
            (main_r.y - th_i - gap).max(6)
        }
    } else if main_is_below_sel {
        let anchor_bot = match state.toolbar.sub_rect {
            Some(sub_r) if state.toolbar.sub_placed_below => {
                sub_r.y + i32::try_from(sub_r.h).unwrap_or(0)
            }
            _ => main_r.y + i32::try_from(main_r.h).unwrap_or(0),
        };
        let below_all = anchor_bot + gap;
        if below_all + th_i <= mon_hi - 6 {
            below_all
        } else if let Some(sr) = sel {
            let sel_bot = sr.y + i32::try_from(sr.h).unwrap_or(0);
            (sel_bot - th_i - (14.0 * s).round() as i32).max(sr.y + (10.0 * s).round() as i32)
        } else {
            (main_r.y - th_i - (16.0 * s).round() as i32).max(6)
        }
    } else {
        let above_main = main_r.y - th_i - (12.0 * s).round() as i32;
        if above_main >= 6 {
            above_main
        } else {
            (main_r.y + i32::try_from(main_r.h).unwrap_or(0) + gap).min(mon_hi - th_i - 6)
        }
    };

    // Emoji 选择器打开时, 若工具栏提示条与其重叠, 主动翻转至工具栏上方或选盘下方, 避免遮挡搜索框与表情网格
    if let Some(pop_r) = pop_rect_opt {
        let cand = PhysicalRect {
            x: tx,
            y: ty,
            w: tw_u,
            h: th_u,
        };
        let overlaps_pop = cand.x < pop_r.x + i32::try_from(pop_r.w).unwrap_or(0)
            && cand.x + i32::try_from(cand.w).unwrap_or(0) > pop_r.x
            && cand.y < pop_r.y + i32::try_from(pop_r.h).unwrap_or(0)
            && cand.y + i32::try_from(cand.h).unwrap_or(0) > pop_r.y;
        if overlaps_pop {
            let above_bars = top_bar_y - th_i - gap;
            let below_pop = pop_r.y + i32::try_from(pop_r.h).unwrap_or(0) + gap;
            if above_bars >= 6 {
                ty = above_bars;
            } else if below_pop + th_i <= mon_hi - 6 {
                ty = below_pop;
            }
        }
    }

    Some((
        PhysicalRect {
            x: tx,
            y: ty,
            w: tw_u,
            h: th_u,
        },
        label,
    ))
}

fn format_compact_pt(val: f32) -> String {
    let rounded = (val * 10.0).round() / 10.0;
    if (rounded - rounded.round()).abs() < 0.05 {
        format!("{}", rounded.round() as i32)
    } else {
        format!("{rounded:.1}")
    }
}

#[allow(clippy::too_many_lines)]
fn draw_toolbar(
    pm: &mut PixmapMut<'_>,
    state: &OverlayRenderState<'_>,
    scale: f32,
    theme: &PlatformTheme,
    origin: PhysicalPx,
) {
    let shift = |r: PhysicalRect| PhysicalRect {
        x: r.x - origin.x,
        y: r.y - origin.y,
        w: r.w,
        h: r.h,
    };
    let Some(main_rect) = state.toolbar.main_rect.map(shift) else {
        return;
    };
    draw_panel_chrome(pm, main_rect, theme.toolbar_radius_pt * scale, theme, true);

    for &div in &state.toolbar.dividers_x {
        draw_toolbar_divider(pm, origin, div, scale, theme);
    }

    if let Some(sub_rect) = state.toolbar.sub_rect.map(shift) {
        draw_panel_chrome(pm, sub_rect, theme.sub_radius_pt * scale, theme, true);
        draw_popover_notch(
            pm,
            sub_rect,
            state.toolbar.anchor_center_x - origin.x,
            state.toolbar.sub_placed_below,
            scale,
            theme,
        );
        for &div in &state.toolbar.sub_dividers_x {
            draw_toolbar_divider(pm, origin, div, scale, theme);
        }
    }

    draw_aspect_chrome(pm, state, scale, theme, origin);

    let v3 = V3UiStrings::for_locale(state.locale);

    for item in &state.toolbar.boxes {
        let is_hovered = state.hovered_toolbar == Some(item.hit);
        let rect = shift(item.rect);
        match item.hit {
            ToolbarHit::Button(btn) => {
                let is_active = matches!(
                    (btn, state.active_tool),
                    (ToolbarButton::Select, Some(ActiveTool::Select))
                        | (ToolbarButton::Shape, Some(ActiveTool::Shape))
                        | (ToolbarButton::Arrow, Some(ActiveTool::Arrow))
                        | (
                            ToolbarButton::ShapeAnnotate,
                            Some(ActiveTool::ShapeAnnotate)
                        )
                        | (ToolbarButton::Marker, Some(ActiveTool::Marker))
                        | (ToolbarButton::Counter, Some(ActiveTool::Counter))
                        | (ToolbarButton::Text, Some(ActiveTool::Text))
                        | (ToolbarButton::Sticker, Some(ActiveTool::Sticker))
                        | (ToolbarButton::Emoji, Some(ActiveTool::Emoji))
                        | (ToolbarButton::Mosaic, Some(ActiveTool::Mosaic))
                        | (ToolbarButton::Highlight, Some(ActiveTool::Highlight))
                        | (ToolbarButton::Loupe, Some(ActiveTool::Loupe))
                        | (ToolbarButton::Backdrop, Some(ActiveTool::Backdrop))
                        | (ToolbarButton::Aspect, Some(ActiveTool::Aspect))
                ) || (btn == ToolbarButton::Backdrop
                    && state.backdrop_style != BackdropStyle::None)
                    || (btn == ToolbarButton::Aspect
                        && state.aspect_preset != AspectRatioPreset::Freeform);
                let enabled = match btn {
                    ToolbarButton::Undo => state.can_undo,
                    ToolbarButton::Redo => state.can_redo,
                    _ => true,
                };
                if is_active {
                    fill_rounded_rect(pm, rect, theme.button_radius_pt * scale, theme.accent);
                } else if btn == ToolbarButton::Copy {
                    let c = if is_hovered {
                        [52, 219, 98, 255]
                    } else {
                        theme.confirm
                    };
                    fill_rounded_rect(pm, rect, theme.button_radius_pt * scale, c);
                } else if is_hovered && enabled {
                    fill_rounded_rect(pm, rect, theme.button_radius_pt * scale, theme.hover_fill);
                }
                let fg = if !enabled {
                    theme.icon_disabled
                } else if btn == ToolbarButton::Cancel && is_hovered {
                    theme.danger
                } else {
                    theme.icon_fg
                };
                draw_button_icon(pm, rect, btn, fg, scale, state.external_names);
            }
            ToolbarHit::ArrowStyleKind(st) => {
                if let Some(bg) = pill_state_color(state.arrow_style == st, is_hovered, theme) {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_arrow_style_icon(pm, rect, st, theme.icon_fg, scale);
            }
            ToolbarHit::ArrowColor(idx) | ToolbarHit::ToolColor(idx) => {
                let active_idx = match item.hit {
                    ToolbarHit::ArrowColor(_) => state.arrow_color_idx,
                    _ => match state.active_tool {
                        Some(ActiveTool::ShapeAnnotate) => state.shape_color_idx,
                        Some(ActiveTool::Marker) => state.marker_color_idx,
                        Some(ActiveTool::Counter) => state.counter_color_idx,
                        Some(ActiveTool::Text) => state.text_color_idx,
                        Some(ActiveTool::Sticker) => state.sticker_color_idx,
                        _ => state.arrow_color_idx,
                    },
                };
                if let Some(&c) = ARROW_PALETTE.get(idx) {
                    draw_color_swatch(pm, rect, c, idx == active_idx, is_hovered, scale);
                }
            }
            ToolbarHit::ArrowWidth(idx)
            | ToolbarHit::ShapeBoxWidth(idx)
            | ToolbarHit::MarkerWidth(idx) => {
                let active_w = match item.hit {
                    ToolbarHit::ArrowWidth(_) => state.arrow_width_idx,
                    ToolbarHit::ShapeBoxWidth(_) => state.shape_width_idx,
                    _ => state.marker_width_idx,
                };
                if let Some(bg) = pill_state_color(active_w == Some(idx), is_hovered, theme) {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                let cx = rect.x as f32 + rect.w as f32 * 0.5;
                let cy = rect.y as f32 + rect.h as f32 * 0.5;
                let dot_r = ((idx + 1) as f32 * 1.8 * scale).round().max(2.0);
                draw_circle(pm, cx, cy, dot_r, theme.icon_fg);
            }
            ToolbarHit::ArrowFreeWidth
            | ToolbarHit::ShapeBoxFreeWidth
            | ToolbarHit::MarkerFreeWidth => {
                let (is_free, stroke_pt, max_pt) = match item.hit {
                    ToolbarHit::ArrowFreeWidth => {
                        (state.arrow_width_idx.is_none(), state.arrow_stroke_pt, 18.0)
                    }
                    ToolbarHit::ShapeBoxFreeWidth => {
                        (state.shape_width_idx.is_none(), state.shape_stroke_pt, 18.0)
                    }
                    _ => (
                        state.marker_width_idx.is_none(),
                        state.marker_width_pt,
                        48.0,
                    ),
                };
                let bg =
                    pill_state_color(is_free, is_hovered, theme).unwrap_or([255, 255, 255, 16]);
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let dot_cx = rect.x as f32 + 12.0 * scale;
                let dot_cy = rect.y as f32 + rect.h as f32 * 0.5;
                let dot_r = ((stroke_pt / max_pt).clamp(0.14, 1.0) * 6.8 * scale).max(1.8);
                draw_circle(pm, dot_cx, dot_cy, dot_r, theme.icon_fg);
                let num = format_compact_pt(stroke_pt);
                let num_rect = PhysicalRect {
                    x: rect.x + (20.0 * scale).round() as i32,
                    y: rect.y,
                    w: rect.w.saturating_sub((22.0 * scale).round() as u32),
                    h: rect.h,
                };
                draw_centered_text(pm, num_rect, &num, 10.0 * scale, theme.icon_fg, true);
            }
            ToolbarHit::MarkerTextSnap => {
                let bg = pill_state_color(state.marker_text_snap, is_hovered, theme)
                    .unwrap_or([255, 255, 255, 16]);
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let marker_col = ARROW_PALETTE
                    .get(state.marker_color_idx)
                    .copied()
                    .unwrap_or(ARROW_PALETTE[0]);
                draw_marker_text_snap_icon(
                    pm,
                    rect,
                    marker_col,
                    state.marker_text_snap,
                    theme.icon_fg,
                    scale,
                );
            }
            ToolbarHit::ShapeBoxKind(kind) => {
                if let Some(bg) = pill_state_color(state.shape_kind_box == kind, is_hovered, theme)
                {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_shape_box_kind_icon(pm, rect, kind, theme.icon_fg, scale);
            }
            ToolbarHit::ShapeBoxFilled(filled) => {
                if let Some(bg) = pill_state_color(state.shape_filled == filled, is_hovered, theme)
                {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_shape_fill_toggle_icon(pm, rect, filled, theme.icon_fg, scale);
            }
            ToolbarHit::CounterDec | ToolbarHit::CounterInc => {
                let bg = if is_hovered {
                    theme.hover_fill
                } else {
                    [255, 255, 255, 16]
                };
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let sym = if item.hit == ToolbarHit::CounterDec {
                    "−"
                } else {
                    "+"
                };
                draw_centered_text(pm, rect, sym, 12.0 * scale, theme.icon_fg, true);
            }
            ToolbarHit::CounterValuePill => {
                let bg = pill_state_color(true, is_hovered, theme).unwrap_or([255, 255, 255, 24]);
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let txt = format!("#{}", state.counter_next_number);
                draw_centered_text(pm, rect, &txt, 10.5 * scale, theme.icon_fg, true);
            }
            ToolbarHit::CounterSize(idx) => {
                if let Some(bg) =
                    pill_state_color(state.counter_size_idx == Some(idx), is_hovered, theme)
                {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                let cx = rect.x as f32 + rect.w as f32 * 0.5;
                let cy = rect.y as f32 + rect.h as f32 * 0.5;
                let r = ((idx + 1) as f32 * 2.0 * scale).clamp(2.4, 7.2);
                draw_circle(pm, cx, cy, r, theme.icon_fg);
            }
            ToolbarHit::BackdropStyle(st) => {
                draw_backdrop_swatch(pm, rect, st, state.backdrop_style == st, is_hovered, scale);
            }
            ToolbarHit::BackdropPadStep(delta) => {
                let bg = if is_hovered {
                    theme.hover_fill
                } else {
                    [255, 255, 255, 16]
                };
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let sym = if delta < 0 { "−" } else { "+" };
                draw_centered_text(pm, rect, sym, 12.0 * scale, theme.icon_fg, true);
            }
            ToolbarHit::BackdropRadiusToggle => {
                let active = state.backdrop_corner_radius_pt >= 1.0;
                if let Some(bg) = pill_state_color(active, is_hovered, theme) {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_highlight_corner_icon(pm, rect, active, theme.icon_fg, scale);
            }
            ToolbarHit::AspectWidthField
            | ToolbarHit::AspectHeightField
            | ToolbarHit::AspectSwap
            | ToolbarHit::AspectDropdownToggle
            | ToolbarHit::AspectPresetItem(_) => {
                draw_aspect_hit_item(pm, rect, item.hit, state, is_hovered, scale, theme);
            }
            ToolbarHit::TextFontSize(idx) => {
                if let Some(bg) =
                    pill_state_color(state.text_size_idx == Some(idx), is_hovered, theme)
                {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_text_size_a_icon(pm, rect, idx, theme.icon_fg, scale);
            }
            ToolbarHit::TextFreeSize => {
                let bg = pill_state_color(state.text_size_idx.is_none(), is_hovered, theme)
                    .unwrap_or([255, 255, 255, 16]);
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let num = format!("{}pt", state.text_font_pt.round() as i32);
                draw_centered_text(pm, rect, &num, 10.0 * scale, theme.icon_fg, true);
            }
            ToolbarHit::StickerCallout(kind) => {
                let active = state.sticker_kind == kind;
                if let Some(bg) = pill_state_color(active, is_hovered, theme) {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_callout_badge_icon(pm, rect, kind, theme.icon_fg, scale);
            }
            ToolbarHit::StickerPointerToggle => {
                if let Some(bg) = pill_state_color(state.sticker_pointer_mode, is_hovered, theme) {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_sticker_pointer_toggle_icon(pm, rect, theme.icon_fg, scale);
            }
            ToolbarHit::EmojiPickerToggle => {
                let bg = pill_state_color(state.emoji_picker_open, is_hovered, theme)
                    .unwrap_or([255, 255, 255, 20]);
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let em_cx = rect.x as f32 + (rect.w as f32) * 0.36;
                let em_cy = rect.y as f32 + (rect.h as f32) * 0.5;
                render_emoji_sticker(
                    pm,
                    CanvasLocalPt { x: em_cx, y: em_cy },
                    (rect.h as f32) * 0.82,
                    state.emoji_selected,
                );
                // 向下小三角指示器 (表明点击可展开/收起全部 Unicode Emoji 选择器)
                let ch_x = rect.x as f32 + (rect.w as f32) * 0.76;
                let ch_y = rect.y as f32 + (rect.h as f32) * 0.52;
                let d = 2.6 * scale;
                let mut pb = PathBuilder::new();
                pb.move_to(ch_x - d, ch_y - d * 0.5);
                pb.line_to(ch_x, ch_y + d * 0.6);
                pb.line_to(ch_x + d, ch_y - d * 0.5);
                if let Some(p) = pb.finish() {
                    stroke_solid_path(
                        pm,
                        &p,
                        theme.icon_fg,
                        &Stroke {
                            width: (1.5 * scale).max(1.2),
                            line_cap: LineCap::Round,
                            line_join: LineJoin::Round,
                            ..Stroke::default()
                        },
                    );
                }
            }
            ToolbarHit::EmojiSize(idx) => {
                if let Some(bg) =
                    pill_state_color(state.emoji_size_idx == Some(idx), is_hovered, theme)
                {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                let cx = rect.x as f32 + rect.w as f32 * 0.5;
                let cy = rect.y as f32 + rect.h as f32 * 0.5;
                let r = ((idx + 1) as f32 * 1.9 * scale).clamp(2.4, 7.2);
                draw_circle_stroke(pm, cx, cy, r, theme.icon_fg, (1.5 * scale).max(1.3));
            }
            ToolbarHit::EmojiFreeSize => {
                let bg = pill_state_color(state.emoji_size_idx.is_none(), is_hovered, theme)
                    .unwrap_or([255, 255, 255, 16]);
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let num = format!("{}pt", state.emoji_size_pt.round() as i32);
                draw_centered_text(pm, rect, &num, 10.0 * scale, theme.icon_fg, true);
            }
            ToolbarHit::MosaicMode(m) => {
                if let Some(bg) = pill_state_color(m == state.mosaic_mode, is_hovered, theme) {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_mosaic_mode_icon(pm, rect, m, theme.icon_fg, scale);
            }
            ToolbarHit::MosaicBlock(idx) => {
                if let Some(bg) =
                    pill_state_color(state.mosaic_block_idx == Some(idx), is_hovered, theme)
                {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_mosaic_size_icon(pm, rect, idx, theme.icon_fg, scale);
            }
            ToolbarHit::MosaicFreeSize => {
                let bg = pill_state_color(state.mosaic_block_idx.is_none(), is_hovered, theme)
                    .unwrap_or([255, 255, 255, 16]);
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let cx = rect.x as f32 + 12.0 * scale;
                let cy = rect.y as f32 + rect.h as f32 * 0.5;
                let val_txt = if state.mosaic_mode == MosaicMode::Brush {
                    let dot_r =
                        ((state.mosaic_brush_radius_pt / 52.0).clamp(0.14, 1.0) * 6.8 * scale)
                            .max(1.8);
                    draw_circle(pm, cx, cy, dot_r, theme.icon_fg);
                    format!("{}", state.mosaic_brush_radius_pt.round() as i32)
                } else {
                    let side =
                        ((state.mosaic_block_pt as f32 / 36.0).clamp(0.18, 1.0) * 12.0 * scale)
                            .max(3.5);
                    let su = side.round().max(3.0) as u32;
                    let half = (su as i32) / 2;
                    fill_rounded_rect(
                        pm,
                        PhysicalRect {
                            x: (cx.round() as i32) - half,
                            y: (cy.round() as i32) - half,
                            w: su,
                            h: su,
                        },
                        1.2 * scale,
                        theme.icon_fg,
                    );
                    format!("{}", state.mosaic_block_pt)
                };
                let num_rect = PhysicalRect {
                    x: rect.x + (21.0 * scale).round() as i32,
                    y: rect.y,
                    w: rect.w.saturating_sub((23.0 * scale).round() as u32),
                    h: rect.h,
                };
                draw_centered_text(pm, num_rect, &val_txt, 10.0 * scale, theme.icon_fg, true);
            }
            ToolbarHit::LoupeDragToggle(mode) => {
                if let Some(bg) = pill_state_color(state.loupe_drag_mode == mode, is_hovered, theme)
                {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_loupe_mode_icon(pm, rect, mode, theme.icon_fg, scale);
            }
            ToolbarHit::LoupeZoom(idx) => {
                if let Some(bg) =
                    pill_state_color(state.loupe_zoom_idx == Some(idx), is_hovered, theme)
                {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                if let Some(&z) = LOUPE_ZOOMS.get(idx) {
                    let txt = format!("{z:.1}×");
                    draw_centered_text(pm, rect, &txt, 10.5 * scale, theme.icon_fg, true);
                }
            }
            ToolbarHit::LoupeBorder(idx) => {
                if let Some(bg) =
                    pill_state_color(state.loupe_border_idx == Some(idx), is_hovered, theme)
                {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                let cx = rect.x as f32 + rect.w as f32 * 0.5;
                let cy = rect.y as f32 + rect.h as f32 * 0.5;
                let stroke_w = ((idx + 1) as f32 * 1.1 * scale).clamp(1.2, 4.2);
                draw_circle_stroke(pm, cx, cy, 5.2 * scale, theme.icon_fg, stroke_w);
            }
            ToolbarHit::LoupeFreeBorder => {
                let bg = pill_state_color(state.loupe_border_idx.is_none(), is_hovered, theme)
                    .unwrap_or([255, 255, 255, 16]);
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let num = format!("{}px", format_compact_pt(state.loupe_border_pt));
                draw_centered_text(pm, rect, &num, 10.0 * scale, theme.icon_fg, true);
            }
            ToolbarHit::LoupeFreeRadius => {
                let bg = pill_state_color(state.loupe_zoom_idx.is_none(), is_hovered, theme)
                    .unwrap_or([255, 255, 255, 16]);
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let cx = rect.x as f32 + 13.0 * scale;
                let cy = rect.y as f32 + rect.h as f32 * 0.5;
                let r = ((state.loupe_radius_pt / 140.0).clamp(0.22, 1.0) * 6.5 * scale).max(2.2);
                draw_circle_stroke(pm, cx, cy, r, theme.icon_fg, 1.4 * scale);
                let num = format!("{}", state.loupe_radius_pt.round() as i32);
                let num_rect = PhysicalRect {
                    x: rect.x + (22.0 * scale).round() as i32,
                    y: rect.y,
                    w: rect.w.saturating_sub((24.0 * scale).round() as u32),
                    h: rect.h,
                };
                draw_centered_text(pm, num_rect, &num, 10.0 * scale, theme.icon_fg, true);
            }
            ToolbarHit::ShapeKind(idx) => {
                if let Some(bg) =
                    pill_state_color(state.selection_shape.kind_index() == idx, is_hovered, theme)
                {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_crop_shape_icon(pm, rect, idx, theme.icon_fg, scale);
            }
            ToolbarHit::ShapeTextBox => {
                let is_text_mode = matches!(state.selection_shape, SelectionShape::Text(_));
                let bg = if state.shape_text_editing {
                    [255, 255, 255, 36]
                } else if is_hovered || is_text_mode {
                    [255, 255, 255, 24]
                } else {
                    [255, 255, 255, 14]
                };
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                if state.shape_text_editing || is_text_mode {
                    stroke_rounded_rect(
                        pm,
                        rect.x as f32,
                        rect.y as f32,
                        rect.w as f32,
                        rect.h as f32,
                        6.0 * scale,
                        if state.shape_text_editing {
                            theme.accent
                        } else {
                            theme.panel_inner_rim
                        },
                        1.2 * scale,
                    );
                }
                let (txt, color): (Cow<'_, str>, [u8; 4]) = match state.selection_shape {
                    SelectionShape::Text(t) => {
                        let shown = if state.shape_text_editing {
                            format!("{t}|")
                        } else if t.trim().is_empty() {
                            v3.shape_text_placeholder.to_string()
                        } else {
                            t.clone()
                        };
                        (Cow::Owned(shown), theme.icon_fg)
                    }
                    _ => (Cow::Borrowed("Aa"), [200, 200, 208, 180]),
                };
                draw_centered_text(pm, rect, &txt, 10.5 * scale, color, false);
            }
            ToolbarHit::HighlightRounded(rounded) => {
                if let Some(bg) =
                    pill_state_color(state.highlight_rounded == rounded, is_hovered, theme)
                {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_highlight_corner_icon(pm, rect, rounded, theme.icon_fg, scale);
            }
            ToolbarHit::HighlightRadiusSlider => {
                if is_hovered {
                    fill_rounded_rect(pm, rect, 6.0 * scale, [255, 255, 255, 16]);
                }
                draw_highlight_radius_slider(
                    pm,
                    rect,
                    state.highlight_corner_radius_pt,
                    is_hovered,
                    scale,
                    theme,
                );
            }
            ToolbarHit::HighlightOutline => {
                if let Some(bg) = pill_state_color(state.highlight_outline, is_hovered, theme) {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_highlight_outline_icon(pm, rect, theme.icon_fg, scale);
            }
            ToolbarHit::HighlightDimPreset(idx) => {
                let target_alpha = HIGHLIGHT_DIM_PRESETS.get(idx).copied().unwrap_or(136);
                let active = state.highlight_dim_alpha.abs_diff(target_alpha) <= 10;
                if let Some(bg) = pill_state_color(active, is_hovered, theme) {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_dim_level_icon(pm, rect, idx, theme.icon_fg, scale);
            }
            ToolbarHit::EmojiSearchBox
            | ToolbarHit::EmojiSearchClear
            | ToolbarHit::EmojiGroup(_)
            | ToolbarHit::EmojiPickerItem(_)
            | ToolbarHit::Variant(_)
            | ToolbarHit::HoverSettings
            | ToolbarHit::PanelBackground => {}
        }
    }
}

fn draw_element_variant_bar(
    pm: &mut PixmapMut<'_>,
    state: &OverlayRenderState<'_>,
    vb: &ElementVariantBarLayout,
    scale: f32,
    theme: &PlatformTheme,
    origin: PhysicalPx,
) {
    let shift = |r: PhysicalRect| PhysicalRect {
        x: r.x - origin.x,
        y: r.y - origin.y,
        w: r.w,
        h: r.h,
    };
    let bar_r = shift(vb.bar_rect);
    draw_panel_chrome(pm, bar_r, theme.sub_radius_pt * scale, theme, true);

    for &(dx, y1, y2) in &vb.dividers_x {
        let lx = (dx - origin.x) as f32;
        draw_rect_solid(
            pm,
            lx,
            (y1 - origin.y) as f32,
            (1.0 * scale).max(1.0),
            (y2 - y1).max(1) as f32,
            [255, 255, 255, 42],
        );
    }

    for (hb, active) in &vb.items {
        let is_hovered = state.hovered_toolbar == Some(hb.hit);
        let rect = shift(hb.rect);
        let ToolbarHit::Variant(v) = hb.hit else {
            continue;
        };
        if let Some(bg) = pill_state_color(*active, is_hovered, theme) {
            fill_rounded_rect(pm, rect, 5.5 * scale, bg);
        } else if matches!(
            v,
            ElementVariantHit::CounterStep(-1 | 1)
                | ElementVariantHit::HighlightRadiusStep(-1 | 1)
                | ElementVariantHit::EmojiSwap
        ) {
            fill_rounded_rect(pm, rect, 5.5 * scale, [255, 255, 255, 16]);
        }
        match v {
            ElementVariantHit::ArrowStyle(st) => {
                draw_arrow_style_icon(pm, rect, st, theme.icon_fg, scale);
            }
            ElementVariantHit::ShapeKind(k) => {
                draw_shape_box_kind_icon(pm, rect, k, theme.icon_fg, scale);
            }
            ElementVariantHit::ShapeFilled(filled) => {
                draw_shape_fill_toggle_icon(pm, rect, filled, theme.icon_fg, scale);
            }
            ElementVariantHit::StickerKind(k) => {
                draw_callout_badge_icon(pm, rect, k, theme.icon_fg, scale);
            }
            ElementVariantHit::StickerPointer => {
                draw_sticker_pointer_toggle_icon(pm, rect, theme.icon_fg, scale);
            }
            ElementVariantHit::HighlightRounded(rounded) => {
                draw_highlight_corner_icon(pm, rect, rounded, theme.icon_fg, scale);
            }
            ElementVariantHit::HighlightRadiusStep(delta) => {
                if delta == 0 {
                    let txt = vb.radius_label.as_deref().unwrap_or("R8");
                    draw_centered_text(pm, rect, txt, 9.8 * scale, theme.icon_fg, true);
                } else {
                    let sym = if delta < 0 { "−" } else { "+" };
                    draw_centered_text(pm, rect, sym, 12.0 * scale, theme.icon_fg, true);
                }
            }
            ElementVariantHit::HighlightOutline => {
                draw_highlight_outline_icon(pm, rect, theme.icon_fg, scale);
            }
            ElementVariantHit::HighlightDim(idx) => {
                draw_dim_level_icon(pm, rect, idx, theme.icon_fg, scale);
            }
            ElementVariantHit::LoupeDrag(mode) => {
                draw_loupe_mode_icon(pm, rect, mode, theme.icon_fg, scale);
            }
            ElementVariantHit::LoupeZoom(idx) => {
                if let Some(&z) = LOUPE_ZOOMS.get(idx) {
                    let txt = format!("{z:.1}×");
                    draw_centered_text(pm, rect, &txt, 10.0 * scale, theme.icon_fg, true);
                }
            }
            ElementVariantHit::MosaicBlock(idx) => {
                draw_mosaic_size_icon(pm, rect, idx, theme.icon_fg, scale);
            }
            ElementVariantHit::CounterStep(delta) => {
                if delta == 0 {
                    let txt = vb.counter_label.as_deref().unwrap_or("#1");
                    draw_centered_text(pm, rect, txt, 10.0 * scale, theme.icon_fg, true);
                } else {
                    let sym = if delta < 0 { "−" } else { "+" };
                    draw_centered_text(pm, rect, sym, 12.0 * scale, theme.icon_fg, true);
                }
            }
            ElementVariantHit::EmojiSwap => {
                let em = vb.emoji_glyph.as_deref().unwrap_or(state.emoji_selected);
                let em_cx = rect.x as f32 + (rect.w as f32) * 0.36;
                let em_cy = rect.y as f32 + (rect.h as f32) * 0.5;
                render_emoji_sticker(
                    pm,
                    CanvasLocalPt { x: em_cx, y: em_cy },
                    (rect.h as f32) * 0.80,
                    em,
                );
                let ch_x = rect.x as f32 + (rect.w as f32) * 0.76;
                let ch_y = rect.y as f32 + (rect.h as f32) * 0.52;
                let d = 2.5 * scale;
                let mut pb = PathBuilder::new();
                pb.move_to(ch_x - d, ch_y - d * 0.5);
                pb.line_to(ch_x, ch_y + d * 0.6);
                pb.line_to(ch_x + d, ch_y - d * 0.5);
                if let Some(p) = pb.finish() {
                    stroke_solid_path(
                        pm,
                        &p,
                        theme.icon_fg,
                        &Stroke {
                            width: (1.5 * scale).max(1.2),
                            line_cap: LineCap::Round,
                            line_join: LineJoin::Round,
                            ..Stroke::default()
                        },
                    );
                }
            }
        }
    }
}

#[allow(clippy::too_many_lines)]
fn draw_emoji_picker_popover(
    pm: &mut PixmapMut<'_>,
    state: &OverlayRenderState<'_>,
    ep: &EmojiPickerLayout,
    scale: f32,
    theme: &PlatformTheme,
    origin: PhysicalPx,
) {
    let shift = |r: PhysicalRect| PhysicalRect {
        x: r.x - origin.x,
        y: r.y - origin.y,
        w: r.w,
        h: r.h,
    };
    let Some(pop_r) = ep.popover_rect.map(shift) else {
        return;
    };
    draw_panel_chrome(pm, pop_r, theme.toolbar_radius_pt * scale, theme, true);

    if let Some(sr) = ep.search_rect.map(shift) {
        let sr_bg = if state.emoji_search_focused {
            [255, 255, 255, 26]
        } else {
            [255, 255, 255, 16]
        };
        fill_rounded_rect(pm, sr, 7.0 * scale, sr_bg);
        if state.emoji_search_focused {
            stroke_rounded_rect(
                pm,
                sr.x as f32,
                sr.y as f32,
                sr.w as f32,
                sr.h as f32,
                7.0 * scale,
                theme.accent,
                1.2 * scale,
            );
        }
        // 搜索放大镜图标
        let mx = sr.x as f32 + 12.0 * scale;
        let my = sr.y as f32 + (sr.h as f32) * 0.46;
        let mr = 4.2 * scale;
        draw_circle_stroke(pm, mx, my, mr, [200, 202, 210, 220], 1.4 * scale);
        let mut pb = PathBuilder::new();
        pb.move_to(mx + mr * 0.72, my + mr * 0.72);
        pb.line_to(mx + mr * 1.45, my + mr * 1.45);
        if let Some(p) = pb.finish() {
            stroke_solid_path(
                pm,
                &p,
                [200, 202, 210, 220],
                &Stroke {
                    width: 1.4 * scale,
                    line_cap: LineCap::Round,
                    ..Stroke::default()
                },
            );
        }

        let v4 = V4UiStrings::for_locale(state.locale);
        let combined = format!("{}{}", state.emoji_search_query, state.emoji_search_preedit);
        let text_x = sr.x as f32 + 24.0 * scale;
        let font_px = 11.5 * scale;
        let ty = sr.y as f32 + ((sr.h as f32 - font_px * 1.15) * 0.5).max(1.0);
        if combined.is_empty() {
            let ph = v4.emoji_search_hint;
            TextEngine::global().draw(pm, ph, text_x, ty, font_px, [175, 178, 188, 180], false);
            if state.emoji_search_focused {
                draw_rect_solid(
                    pm,
                    text_x,
                    sr.y as f32 + 5.0 * scale,
                    1.5 * scale,
                    sr.h as f32 - 10.0 * scale,
                    theme.accent,
                );
            }
        } else {
            TextEngine::global().draw(pm, &combined, text_x, ty, font_px, theme.icon_fg, false);
            if state.emoji_search_focused {
                let (tw, _) = TextEngine::global().measure(&combined, font_px, false);
                draw_rect_solid(
                    pm,
                    text_x + tw + 1.5 * scale,
                    sr.y as f32 + 5.0 * scale,
                    1.5 * scale,
                    sr.h as f32 - 10.0 * scale,
                    theme.accent,
                );
            }
        }
    }

    if let Some(cr) = ep.search_clear_rect.map(shift) {
        let cx = cr.x as f32 + cr.w as f32 * 0.5;
        let cy = cr.y as f32 + cr.h as f32 * 0.5;
        draw_circle(pm, cx, cy, 6.5 * scale, [255, 255, 255, 40]);
        let r = 2.6 * scale;
        let mut pb = PathBuilder::new();
        pb.move_to(cx - r, cy - r);
        pb.line_to(cx + r, cy + r);
        pb.move_to(cx + r, cy - r);
        pb.line_to(cx - r, cy + r);
        if let Some(p) = pb.finish() {
            stroke_solid_path(
                pm,
                &p,
                theme.icon_fg,
                &Stroke {
                    width: 1.3 * scale,
                    line_cap: LineCap::Round,
                    ..Stroke::default()
                },
            );
        }
    }

    for item in &ep.boxes {
        let is_hovered = state.hovered_toolbar == Some(item.hit);
        let rect = shift(item.rect);
        match item.hit {
            ToolbarHit::EmojiGroup(g) => {
                let active = state.emoji_search_query.trim().is_empty() && g == ep.active_group;
                if let Some(bg) = pill_state_color(active, is_hovered, theme) {
                    fill_rounded_rect(pm, rect, 5.5 * scale, bg);
                }
                draw_emoji_category_icon(pm, rect, g, theme.icon_fg, scale);
            }
            ToolbarHit::EmojiPickerItem(rel_idx) => {
                if let Some(&em) = ep.visible_emojis.get(rel_idx) {
                    let selected = em == state.emoji_selected;
                    if let Some(bg) = pill_state_color(selected, is_hovered, theme) {
                        fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                    }
                    let cx = rect.x as f32 + rect.w as f32 * 0.5;
                    let cy = rect.y as f32 + rect.h as f32 * 0.5;
                    render_emoji_sticker(
                        pm,
                        CanvasLocalPt { x: cx, y: cy },
                        (rect.h as f32) * 0.80,
                        em,
                    );
                }
            }
            _ => {}
        }
    }

    if let Some(track) = ep.scrollbar_track.map(shift) {
        fill_rounded_rect(pm, track, (track.w as f32) * 0.5, [255, 255, 255, 20]);
    }
    if let Some(thumb) = ep.scrollbar_thumb.map(shift) {
        fill_rounded_rect(pm, thumb, (thumb.w as f32) * 0.5, [255, 255, 255, 118]);
    }
}

fn draw_rect_solid(pm: &mut PixmapMut<'_>, x: f32, y: f32, w: f32, h: f32, color: [u8; 4]) {
    if let Some(r) = tiny_skia::Rect::from_xywh(x, y, w.max(1.0), h.max(1.0)) {
        pm.fill_rect(r, &solid_paint(color, false), Transform::identity(), None);
    }
}

fn sub_icon_stroke(scale: f32) -> Stroke {
    Stroke {
        width: (1.55 * scale).max(1.3),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    }
}

fn draw_arrow_style_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    style: ArrowStyle,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let d = 5.4 * scale;
    let stroke = sub_icon_stroke(scale);
    let mut pb = PathBuilder::new();
    let (sx, sy, ex, ey) = (cx - d, cy + d, cx + d, cy - d);
    pb.move_to(sx, sy);
    pb.line_to(ex, ey);
    match style {
        ArrowStyle::Single => {
            pb.move_to(ex - d * 0.78, ey);
            pb.line_to(ex, ey);
            pb.line_to(ex, ey + d * 0.78);
        }
        ArrowStyle::Double => {
            pb.move_to(ex - d * 0.72, ey);
            pb.line_to(ex, ey);
            pb.line_to(ex, ey + d * 0.72);
            pb.move_to(sx + d * 0.72, sy);
            pb.line_to(sx, sy);
            pb.line_to(sx, sy - d * 0.72);
        }
        ArrowStyle::Line => {}
    }
    if let Some(p) = pb.finish() {
        stroke_solid_path(pm, &p, fg, &stroke);
    }
}

fn draw_shape_box_kind_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    kind: AnnotateShapeKind,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let w = (1.55 * scale).max(1.3);
    match kind {
        AnnotateShapeKind::Rect => {
            stroke_rounded_rect(
                pm,
                cx - 6.2 * scale,
                cy - 4.8 * scale,
                12.4 * scale,
                9.6 * scale,
                1.8 * scale,
                fg,
                w,
            );
        }
        AnnotateShapeKind::Ellipse => {
            draw_circle_stroke(pm, cx, cy, 5.4 * scale, fg, w);
        }
    }
}

fn draw_shape_fill_toggle_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    filled: bool,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let rx = cx - 5.2 * scale;
    let ry = cy - 4.4 * scale;
    let rw = 10.4 * scale;
    let rh = 8.8 * scale;
    if filled {
        if let Some(p) = rounded_rect_path(rx, ry, rw, rh, 2.2 * scale) {
            fill_solid_path(pm, &p, fg);
        }
    } else {
        stroke_rounded_rect(pm, rx, ry, rw, rh, 2.2 * scale, fg, (1.5 * scale).max(1.2));
    }
}

fn draw_selection_handle_glyph(pm: &mut PixmapMut<'_>, lh: PhysicalRect, kind: HandleKind, s: f32) {
    let cx = lh.x as f32 + lh.w as f32 * 0.5;
    let cy = lh.y as f32 + lh.h as f32 * 0.5;
    let arm = (10.5 * s).clamp(7.0, 22.0);
    let bar = (7.2 * s).clamp(4.5, 14.0);
    let thick = (3.4 * s).clamp(2.4, 6.2);
    let build = |dy_off: f32| -> Option<tiny_skia::Path> {
        let mut pb = PathBuilder::new();
        let y = cy + dy_off;
        match kind {
            HandleKind::TopLeft => {
                pb.move_to(cx + arm, y);
                pb.line_to(cx, y);
                pb.line_to(cx, y + arm);
            }
            HandleKind::TopRight => {
                pb.move_to(cx - arm, y);
                pb.line_to(cx, y);
                pb.line_to(cx, y + arm);
            }
            HandleKind::BottomRight => {
                pb.move_to(cx - arm, y);
                pb.line_to(cx, y);
                pb.line_to(cx, y - arm);
            }
            HandleKind::BottomLeft => {
                pb.move_to(cx + arm, y);
                pb.line_to(cx, y);
                pb.line_to(cx, y - arm);
            }
            HandleKind::Top | HandleKind::Bottom => {
                pb.move_to(cx - bar, y);
                pb.line_to(cx + bar, y);
            }
            HandleKind::Left | HandleKind::Right => {
                pb.move_to(cx, y - bar);
                pb.line_to(cx, y + bar);
            }
        }
        pb.finish()
    };
    if let Some(sh) = build(0.75 * s) {
        stroke_solid_path(
            pm,
            &sh,
            [0, 0, 0, 128],
            &Stroke {
                width: thick + 1.8 * s,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            },
        );
    }
    if let Some(fg) = build(0.0) {
        stroke_solid_path(
            pm,
            &fg,
            [255, 255, 255, 252],
            &Stroke {
                width: thick,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            },
        );
    }
}

fn draw_backdrop_swatch(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    style: BackdropStyle,
    active: bool,
    hovered: bool,
    scale: f32,
) {
    let rad = 5.0 * scale;
    let (c0, c1) = style.preview_colors();
    let mid = [
        ((u16::from(c0[0]) + u16::from(c1[0])) / 2) as u8,
        ((u16::from(c0[1]) + u16::from(c1[1])) / 2) as u8,
        ((u16::from(c0[2]) + u16::from(c1[2])) / 2) as u8,
        255,
    ];
    fill_rounded_rect(pm, rect, rad, mid);
    if style == BackdropStyle::None {
        let mut pb = PathBuilder::new();
        pb.move_to(
            rect.x as f32 + 3.0 * scale,
            (rect.y + rect.h as i32) as f32 - 3.0 * scale,
        );
        pb.line_to(
            (rect.x + rect.w as i32) as f32 - 3.0 * scale,
            rect.y as f32 + 3.0 * scale,
        );
        if let Some(p) = pb.finish() {
            stroke_solid_path(
                pm,
                &p,
                [215, 58, 52, 240],
                &Stroke {
                    width: 1.8 * scale,
                    line_cap: LineCap::Round,
                    ..Stroke::default()
                },
            );
        }
    } else if style == BackdropStyle::SelfBlur {
        let cx = rect.x as f32 + rect.w as f32 * 0.5;
        let cy = rect.y as f32 + rect.h as f32 * 0.5;
        draw_circle_stroke(pm, cx, cy, 4.8 * scale, [255, 255, 255, 210], 1.2 * scale);
        draw_circle(pm, cx, cy, 2.1 * scale, [255, 255, 255, 170]);
    }
    if active {
        stroke_rounded_rect(
            pm,
            rect.x as f32 - 1.0,
            rect.y as f32 - 1.0,
            rect.w as f32 + 2.0,
            rect.h as f32 + 2.0,
            rad + 1.0,
            [255, 255, 255, 245],
            1.8 * scale,
        );
    } else if hovered {
        stroke_rounded_rect(
            pm,
            rect.x as f32,
            rect.y as f32,
            rect.w as f32,
            rect.h as f32,
            rad,
            [255, 255, 255, 160],
            1.2 * scale,
        );
    }
}

fn draw_aspect_chrome(
    pm: &mut PixmapMut<'_>,
    state: &OverlayRenderState<'_>,
    scale: f32,
    theme: &PlatformTheme,
    origin: PhysicalPx,
) {
    let shift = |r: PhysicalRect| PhysicalRect {
        x: r.x - origin.x,
        y: r.y - origin.y,
        w: r.w,
        h: r.h,
    };
    if let Some(ab_r) = state.toolbar.aspect_bar_rect.map(shift) {
        draw_panel_chrome(pm, ab_r, theme.sub_radius_pt * scale, theme, true);
        for &div in &state.toolbar.aspect_dividers_x {
            draw_toolbar_divider(pm, origin, div, scale, theme);
        }
        if let Some(w_box) = state
            .toolbar
            .boxes
            .iter()
            .find(|b| b.hit == ToolbarHit::AspectWidthField)
        {
            let xr = PhysicalRect {
                x: w_box.rect.x - origin.x + i32::try_from(w_box.rect.w).unwrap_or(0),
                y: w_box.rect.y - origin.y,
                w: (14.0 * scale).round().max(8.0) as u32,
                h: w_box.rect.h,
            };
            draw_centered_text(pm, xr, "×", 11.0 * scale, [195, 198, 208, 220], true);
        }
    }
    if let Some(am_r) = state.toolbar.aspect_menu_rect.map(shift) {
        draw_panel_chrome(pm, am_r, theme.sub_radius_pt * scale, theme, true);
        for &sep_y in &state.toolbar.aspect_sep_lines_y {
            let ly = sep_y - origin.y;
            let mut pb = PathBuilder::new();
            pb.move_to(am_r.x as f32 + 10.0 * scale, ly as f32);
            pb.line_to(
                (am_r.x + i32::try_from(am_r.w).unwrap_or(0)) as f32 - 10.0 * scale,
                ly as f32,
            );
            if let Some(p) = pb.finish() {
                stroke_solid_path(
                    pm,
                    &p,
                    theme.divider,
                    &Stroke {
                        width: (1.0 * scale).max(1.0),
                        ..Stroke::default()
                    },
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_aspect_hit_item(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    hit: ToolbarHit,
    state: &OverlayRenderState<'_>,
    is_hovered: bool,
    scale: f32,
    theme: &PlatformTheme,
) {
    match hit {
        ToolbarHit::AspectWidthField | ToolbarHit::AspectHeightField => {
            let is_w = hit == ToolbarHit::AspectWidthField;
            let active = if is_w {
                state.aspect_editing_w
            } else {
                state.aspect_editing_h
            };
            let bg = if active {
                [255, 255, 255, 36]
            } else if is_hovered {
                [255, 255, 255, 24]
            } else {
                [0, 0, 0, 56]
            };
            fill_rounded_rect(pm, rect, 6.0 * scale, bg);
            if active {
                stroke_rounded_rect(
                    pm,
                    rect.x as f32,
                    rect.y as f32,
                    rect.w as f32,
                    rect.h as f32,
                    6.0 * scale,
                    theme.accent,
                    1.3 * scale,
                );
            }
            let sel_w = state.selection.map_or(0, |s| s.w);
            let sel_h = state.selection.map_or(0, |s| s.h);
            let shown = if active {
                let raw = if is_w {
                    state.aspect_width_input
                } else {
                    state.aspect_height_input
                };
                format!("{raw}|")
            } else {
                format!("{}", if is_w { sel_w } else { sel_h })
            };
            draw_centered_text(pm, rect, &shown, 11.5 * scale, theme.icon_fg, true);
        }
        ToolbarHit::AspectSwap => {
            let bg = if is_hovered {
                theme.hover_fill
            } else {
                [255, 255, 255, 16]
            };
            fill_rounded_rect(pm, rect, 6.0 * scale, bg);
            stroke_rounded_rect(
                pm,
                rect.x as f32 + 3.0 * scale,
                rect.y as f32 + 3.0 * scale,
                rect.w as f32 - 6.0 * scale,
                rect.h as f32 - 6.0 * scale,
                4.0 * scale,
                [220, 224, 232, 165],
                1.1 * scale,
            );
            let cx = rect.x as f32 + rect.w as f32 * 0.5;
            let cy = rect.y as f32 + rect.h as f32 * 0.5;
            let d = 3.5 * scale;
            let mut pb = PathBuilder::new();
            pb.move_to(cx - d, cy - d);
            pb.line_to(cx + d, cy + d);
            pb.move_to(cx - d, cy - d * 0.1);
            pb.line_to(cx - d, cy - d);
            pb.line_to(cx - d * 0.1, cy - d);
            pb.move_to(cx + d, cy + d * 0.1);
            pb.line_to(cx + d, cy + d);
            pb.line_to(cx + d * 0.1, cy + d);
            if let Some(p) = pb.finish() {
                stroke_solid_path(
                    pm,
                    &p,
                    theme.icon_fg,
                    &Stroke {
                        width: (1.4 * scale).max(1.2),
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        ..Stroke::default()
                    },
                );
            }
        }
        ToolbarHit::AspectDropdownToggle => {
            let locked = state.aspect_preset != AspectRatioPreset::Freeform;
            if let Some(bg) = pill_state_color(locked || state.aspect_menu_open, is_hovered, theme)
            {
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
            }
            // 裁切标尺图标 + 下拉箭头
            let cx = rect.x as f32 + rect.w as f32 * 0.38;
            let cy = rect.y as f32 + rect.h as f32 * 0.5;
            let d = 5.4 * scale;
            let mut pb = PathBuilder::new();
            pb.move_to(cx - d * 0.65, cy - d * 0.95);
            pb.line_to(cx - d * 0.65, cy + d * 0.65);
            pb.line_to(cx + d * 0.95, cy + d * 0.65);
            pb.move_to(cx - d * 0.95, cy - d * 0.55);
            pb.line_to(cx + d * 0.55, cy - d * 0.55);
            pb.line_to(cx + d * 0.55, cy + d * 0.95);
            let ch_x = rect.x as f32 + rect.w as f32 * 0.78;
            let cd = 2.6 * scale;
            pb.move_to(ch_x - cd, cy - cd * 0.45);
            pb.line_to(ch_x, cy + cd * 0.55);
            pb.line_to(ch_x + cd, cy - cd * 0.45);
            if let Some(p) = pb.finish() {
                stroke_solid_path(
                    pm,
                    &p,
                    theme.icon_fg,
                    &Stroke {
                        width: (1.5 * scale).max(1.2),
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        ..Stroke::default()
                    },
                );
            }
        }
        ToolbarHit::AspectPresetItem(preset) => {
            let active = state.aspect_preset == preset;
            if is_hovered {
                fill_rounded_rect(pm, rect, 5.0 * scale, theme.hover_fill);
            }
            if active {
                let cx = rect.x as f32 + 12.0 * scale;
                let cy = rect.y as f32 + rect.h as f32 * 0.5;
                let mut pb = PathBuilder::new();
                pb.move_to(cx - 3.6 * scale, cy + 0.2 * scale);
                pb.line_to(cx - 1.0 * scale, cy + 3.0 * scale);
                pb.line_to(cx + 4.2 * scale, cy - 3.0 * scale);
                if let Some(p) = pb.finish() {
                    stroke_solid_path(
                        pm,
                        &p,
                        theme.icon_fg,
                        &Stroke {
                            width: (1.6 * scale).max(1.3),
                            line_cap: LineCap::Round,
                            line_join: LineJoin::Round,
                            ..Stroke::default()
                        },
                    );
                }
            }
            let lbl = preset.localized_label(state.locale);
            let tx = rect.x as f32 + 24.0 * scale;
            let ty = rect.y as f32 + (rect.h as f32 - 11.0 * scale * 1.15) * 0.5;
            TextEngine::global().draw(pm, lbl, tx, ty, 11.0 * scale, theme.icon_fg, false);
        }
        _ => {}
    }
}

fn draw_text_size_a_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    idx: usize,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let h = match idx {
        0 => 3.6 * scale,
        1 => 5.0 * scale,
        _ => 6.6 * scale,
    };
    let w = h * 0.78;
    let mut pb = PathBuilder::new();
    pb.move_to(cx - w, cy + h);
    pb.line_to(cx, cy - h);
    pb.line_to(cx + w, cy + h);
    pb.move_to(cx - w * 0.55, cy + h * 0.25);
    pb.line_to(cx + w * 0.55, cy + h * 0.25);
    if let Some(p) = pb.finish() {
        stroke_solid_path(pm, &p, fg, &sub_icon_stroke(scale));
    }
}

fn draw_callout_badge_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    kind: StickerKind,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let r = 6.2 * scale;
    let stroke = Stroke {
        width: (1.5 * scale).max(1.25),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    let mut pb = PathBuilder::new();
    match kind {
        StickerKind::Exclamation => {
            draw_circle_stroke(pm, cx, cy, r, fg, (1.35 * scale).max(1.2));
            pb.move_to(cx, cy - r * 0.52);
            pb.line_to(cx, cy + r * 0.14);
            draw_circle(pm, cx, cy + r * 0.48, (1.05 * scale).max(1.0), fg);
        }
        StickerKind::Question => {
            draw_circle_stroke(pm, cx, cy, r, fg, (1.35 * scale).max(1.2));
            pb.move_to(cx - r * 0.28, cy - r * 0.26);
            pb.cubic_to(
                cx - r * 0.28,
                cy - r * 0.62,
                cx + r * 0.34,
                cy - r * 0.60,
                cx + r * 0.30,
                cy - r * 0.20,
            );
            pb.cubic_to(
                cx + r * 0.28,
                cy - r * 0.02,
                cx,
                cy + r * 0.04,
                cx,
                cy + r * 0.22,
            );
            draw_circle(pm, cx, cy + r * 0.50, (1.05 * scale).max(1.0), fg);
        }
        StickerKind::Check => {
            draw_circle_stroke(pm, cx, cy, r, fg, (1.35 * scale).max(1.2));
            pb.move_to(cx - r * 0.42, cy + r * 0.02);
            pb.line_to(cx - r * 0.10, cy + r * 0.36);
            pb.line_to(cx + r * 0.48, cy - r * 0.34);
        }
        StickerKind::Cross => {
            draw_circle_stroke(pm, cx, cy, r, fg, (1.35 * scale).max(1.2));
            pb.move_to(cx - r * 0.36, cy - r * 0.36);
            pb.line_to(cx + r * 0.36, cy + r * 0.36);
            pb.move_to(cx + r * 0.36, cy - r * 0.36);
            pb.line_to(cx - r * 0.36, cy + r * 0.36);
        }
        StickerKind::Star => {
            for i in 0..10 {
                let rad = if i % 2 == 0 { r * 0.98 } else { r * 0.44 };
                let ang =
                    -std::f32::consts::FRAC_PI_2 + (i as f32) * (std::f32::consts::TAU / 10.0);
                let px = cx + rad * ang.cos();
                let py = cy + rad * ang.sin();
                if i == 0 {
                    pb.move_to(px, py);
                } else {
                    pb.line_to(px, py);
                }
            }
            pb.close();
            if let Some(p) = pb.finish() {
                fill_solid_path(pm, &p, fg);
            }
            return;
        }
    }
    if let Some(p) = pb.finish() {
        stroke_solid_path(pm, &p, fg, &stroke);
    }
}

fn draw_mosaic_mode_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    mode: MosaicMode,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    match mode {
        MosaicMode::Rect => {
            // 虚线选区方框图标 (代表矩形框选马赛克)
            let d = 5.4 * scale;
            if let Some(r) = tiny_skia::Rect::from_xywh(cx - d, cy - d, d * 2.0, d * 2.0) {
                let p = PathBuilder::from_rect(r);
                let stroke = Stroke {
                    width: (1.5 * scale).max(1.2),
                    dash: StrokeDash::new(vec![2.8 * scale, 2.2 * scale], 0.0),
                    ..Stroke::default()
                };
                stroke_solid_path(pm, &p, fg, &stroke);
            }
        }
        MosaicMode::Brush => {
            // 斜向画笔图标 (代表自由涂抹马赛克)
            let d = 5.6 * scale;
            let mut pb = PathBuilder::new();
            pb.move_to(cx + d * 0.8, cy - d * 0.85);
            pb.line_to(cx - d * 0.25, cy + d * 0.22);
            if let Some(p) = pb.finish() {
                stroke_solid_path(
                    pm,
                    &p,
                    fg,
                    &Stroke {
                        width: (2.2 * scale).max(1.8),
                        line_cap: LineCap::Round,
                        ..Stroke::default()
                    },
                );
            }
            let mut tip = PathBuilder::new();
            tip.move_to(cx - d * 0.28, cy + d * 0.25);
            tip.line_to(cx - d * 0.85, cy + d * 0.82);
            tip.line_to(cx - d * 0.10, cy + d * 0.65);
            tip.close();
            if let Some(p) = tip.finish() {
                fill_solid_path(pm, &p, fg);
            }
        }
    }
}

fn draw_mosaic_size_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    idx: usize,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let cell = match idx {
        0 => 2.2 * scale,
        1 => 3.3 * scale,
        _ => 4.6 * scale,
    };
    let gap = 1.2 * scale;
    let total = cell * 2.0 + gap;
    let x0 = cx - total * 0.5;
    let y0 = cy - total * 0.5;
    for r in 0..2 {
        for c in 0..2 {
            let alpha = if (r + c) % 2 == 0 {
                fg
            } else {
                [fg[0], fg[1], fg[2], 140]
            };
            draw_rect_solid(
                pm,
                x0 + (c as f32) * (cell + gap),
                y0 + (r as f32) * (cell + gap),
                cell,
                cell,
                alpha,
            );
        }
    }
}

fn draw_loupe_mode_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    mode: LoupeDragMode,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let stroke = sub_icon_stroke(scale);
    match mode {
        LoupeDragMode::Lens => {
            // 移镜框: 外圈虚线/实线圆 + 十字移动指向
            draw_circle_stroke(pm, cx, cy, 5.4 * scale, fg, (1.4 * scale).max(1.2));
            let mut pb = PathBuilder::new();
            pb.move_to(cx - 2.6 * scale, cy);
            pb.line_to(cx + 2.6 * scale, cy);
            pb.move_to(cx, cy - 2.6 * scale);
            pb.line_to(cx, cy + 2.6 * scale);
            if let Some(p) = pb.finish() {
                stroke_solid_path(pm, &p, fg, &stroke);
            }
        }
        LoupeDragMode::Content => {
            // 移内容: 镜框静止外环 + 内部斜向双向取景箭头
            draw_circle_stroke(
                pm,
                cx,
                cy,
                5.8 * scale,
                [fg[0], fg[1], fg[2], 145],
                (1.25 * scale).max(1.1),
            );
            let d = 3.0 * scale;
            let mut pb = PathBuilder::new();
            pb.move_to(cx - d, cy);
            pb.line_to(cx + d, cy);
            pb.move_to(cx + d - 1.5 * scale, cy - 1.4 * scale);
            pb.line_to(cx + d, cy);
            pb.line_to(cx + d - 1.5 * scale, cy + 1.4 * scale);
            pb.move_to(cx - d + 1.5 * scale, cy - 1.4 * scale);
            pb.line_to(cx - d, cy);
            pb.line_to(cx - d + 1.5 * scale, cy + 1.4 * scale);
            if let Some(p) = pb.finish() {
                stroke_solid_path(pm, &p, fg, &stroke);
            }
        }
    }
}

fn draw_crop_shape_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    idx: usize,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let w = (1.45 * scale).max(1.2);
    let shape = match idx {
        0 => {
            if let Some(r) = tiny_skia::Rect::from_xywh(
                cx - 5.6 * scale,
                cy - 4.4 * scale,
                11.2 * scale,
                8.8 * scale,
            ) {
                stroke_solid_path(
                    pm,
                    &PathBuilder::from_rect(r),
                    fg,
                    &Stroke {
                        width: w,
                        ..Stroke::default()
                    },
                );
            }
            return;
        }
        1 => {
            stroke_rounded_rect(
                pm,
                cx - 5.6 * scale,
                cy - 4.4 * scale,
                11.2 * scale,
                8.8 * scale,
                3.0 * scale,
                fg,
                w,
            );
            return;
        }
        2 => SelectionShape::Ellipse,
        3 => SelectionShape::Cloud,
        4 => SelectionShape::Stamp,
        _ => {
            draw_text_size_a_icon(pm, rect, 1, fg, scale);
            return;
        }
    };
    if let Some(path) = build_shape_path(&shape, 12.0 * scale, 9.6 * scale, scale) {
        let stroke = Stroke {
            width: w,
            ..Stroke::default()
        };
        let xform = Transform::from_translate(cx - 6.0 * scale, cy - 4.8 * scale);
        pm.stroke_path(&path, &solid_paint(fg, true), &stroke, xform, None);
    }
}

fn draw_highlight_corner_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    rounded: bool,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let rad = if rounded { 4.2 * scale } else { 0.4 * scale };
    stroke_rounded_rect(
        pm,
        cx - 6.0 * scale,
        cy - 4.8 * scale,
        12.0 * scale,
        9.6 * scale,
        rad,
        fg,
        (1.55 * scale).max(1.3),
    );
}

fn draw_highlight_radius_slider(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    radius_pt: f32,
    hovered: bool,
    scale: f32,
    theme: &PlatformTheme,
) {
    let pad = 7.0 * scale;
    let tx = rect.x as f32 + pad;
    let tw = (rect.w as f32 - pad * 2.0).max(16.0);
    let track_h = (3.4 * scale).max(2.0);
    let ty = rect.y as f32 + (rect.h as f32 - track_h) * 0.5;
    let span = (MAX_HIGHLIGHT_CORNER_RADIUS_PT - MIN_HIGHLIGHT_CORNER_RADIUS_PT).max(1.0);
    let frac = ((radius_pt - MIN_HIGHLIGHT_CORNER_RADIUS_PT) / span).clamp(0.0, 1.0);
    if let Some(bg_path) = rounded_rect_path(tx, ty, tw, track_h, track_h * 0.5) {
        fill_solid_path(pm, &bg_path, [255, 255, 255, 62]);
    }
    let active_w = (tw * frac).max(track_h);
    if frac > 0.015
        && let Some(act_path) = rounded_rect_path(tx, ty, active_w, track_h, track_h * 0.5)
    {
        fill_solid_path(pm, &act_path, theme.accent);
    }
    let knob_x = tx + tw * frac;
    let knob_y = rect.y as f32 + rect.h as f32 * 0.5;
    let knob_r = if hovered { 5.2 * scale } else { 4.6 * scale };
    draw_circle(
        pm,
        knob_x,
        knob_y + 0.75 * scale,
        knob_r + 1.0 * scale,
        [0, 0, 0, 110],
    );
    draw_circle(pm, knob_x, knob_y, knob_r, [255, 255, 255, 255]);
    if hovered {
        draw_circle_stroke(pm, knob_x, knob_y, knob_r, theme.accent, 1.15 * scale);
    }
}

fn draw_sticker_pointer_toggle_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.45;
    let cy = rect.y as f32 + rect.h as f32 * 0.54;
    let r = 4.9 * scale;
    draw_circle_stroke(pm, cx, cy, r, fg, (1.45 * scale).max(1.2));
    // 右上三角形指针预览图标
    let tip_x = cx + r * 1.45;
    let tip_y = cy - r * 1.35;
    let mut pb = PathBuilder::new();
    pb.move_to(cx + r * 0.35, cy - r * 0.90);
    pb.line_to(tip_x, tip_y);
    pb.line_to(cx + r * 0.90, cy - r * 0.35);
    pb.close();
    if let Some(tri) = pb.finish() {
        fill_solid_path(pm, &tri, fg);
    }
}

fn draw_highlight_outline_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    stroke_rounded_rect(
        pm,
        cx - 6.2 * scale,
        cy - 5.0 * scale,
        12.4 * scale,
        10.0 * scale,
        3.2 * scale,
        [fg[0], fg[1], fg[2], 125],
        (1.1 * scale).max(1.0),
    );
    fill_rounded_rect(
        pm,
        PhysicalRect {
            x: (cx - 4.0 * scale).round() as i32,
            y: (cy - 3.0 * scale).round() as i32,
            w: (8.0 * scale).round().max(3.0) as u32,
            h: (6.0 * scale).round().max(3.0) as u32,
        },
        2.0 * scale,
        fg,
    );
}

fn draw_dim_level_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    idx: usize,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let r = 5.4 * scale;
    draw_circle_stroke(pm, cx, cy, r, fg, (1.35 * scale).max(1.2));
    // 用圆形高亮遮罩密度直观代表周边压暗轻/中/深三档
    let inner_r = match idx {
        0 => 1.8 * scale,
        1 => 3.1 * scale,
        _ => 4.3 * scale,
    };
    draw_circle(pm, cx, cy, inner_r, fg);
}

fn draw_emoji_category_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    group_idx: usize,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let r = 5.4 * scale;
    let stroke = Stroke {
        width: (1.35 * scale).max(1.15),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    let mut pb = PathBuilder::new();
    match group_idx {
        0 => {
            // Smileys
            draw_circle_stroke(pm, cx, cy, r, fg, stroke.width);
            draw_circle(
                pm,
                cx - r * 0.34,
                cy - r * 0.18,
                (0.95 * scale).max(0.9),
                fg,
            );
            draw_circle(
                pm,
                cx + r * 0.34,
                cy - r * 0.18,
                (0.95 * scale).max(0.9),
                fg,
            );
            pb.move_to(cx - r * 0.44, cy + r * 0.18);
            pb.quad_to(cx, cy + r * 0.68, cx + r * 0.44, cy + r * 0.18);
        }
        1 => {
            // People
            draw_circle_stroke(pm, cx, cy - r * 0.36, r * 0.34, fg, stroke.width);
            pb.move_to(cx - r * 0.72, cy + r * 0.85);
            pb.cubic_to(
                cx - r * 0.72,
                cy + r * 0.2,
                cx + r * 0.72,
                cy + r * 0.2,
                cx + r * 0.72,
                cy + r * 0.85,
            );
        }
        2 => {
            // Animals (paw)
            draw_circle(pm, cx, cy + r * 0.28, r * 0.38, fg);
            draw_circle(pm, cx - r * 0.56, cy - r * 0.16, r * 0.19, fg);
            draw_circle(pm, cx - r * 0.20, cy - r * 0.46, r * 0.19, fg);
            draw_circle(pm, cx + r * 0.20, cy - r * 0.46, r * 0.19, fg);
            draw_circle(pm, cx + r * 0.56, cy - r * 0.16, r * 0.19, fg);
            return;
        }
        3 => {
            // Food (cup)
            pb.move_to(cx - r * 0.62, cy - r * 0.25);
            pb.line_to(cx - r * 0.48, cy + r * 0.68);
            pb.line_to(cx + r * 0.38, cy + r * 0.68);
            pb.line_to(cx + r * 0.52, cy - r * 0.25);
            pb.close();
            pb.move_to(cx + r * 0.48, cy - r * 0.05);
            pb.cubic_to(
                cx + r * 0.92,
                cy - r * 0.05,
                cx + r * 0.92,
                cy + r * 0.45,
                cx + r * 0.42,
                cy + r * 0.45,
            );
        }
        4 => {
            // Travel (globe)
            draw_circle_stroke(pm, cx, cy, r, fg, stroke.width);
            pb.move_to(cx - r, cy);
            pb.line_to(cx + r, cy);
            pb.move_to(cx, cy - r);
            pb.line_to(cx, cy + r);
        }
        5 => {
            // Activities (star/trophy)
            draw_circle_stroke(pm, cx, cy, r, fg, stroke.width);
            pb.move_to(cx - r * 0.72, cy - r * 0.66);
            pb.quad_to(cx, cy, cx - r * 0.72, cy + r * 0.66);
            pb.move_to(cx + r * 0.72, cy - r * 0.66);
            pb.quad_to(cx, cy, cx + r * 0.72, cy + r * 0.66);
        }
        6 => {
            // Objects (lightbulb)
            draw_circle_stroke(pm, cx, cy - r * 0.16, r * 0.56, fg, stroke.width);
            pb.move_to(cx - r * 0.26, cy + r * 0.58);
            pb.line_to(cx + r * 0.26, cy + r * 0.58);
            pb.move_to(cx - r * 0.20, cy + r * 0.85);
            pb.line_to(cx + r * 0.20, cy + r * 0.85);
        }
        7 => {
            // Symbols (#)
            pb.move_to(cx - r * 0.28, cy - r * 0.72);
            pb.line_to(cx - r * 0.42, cy + r * 0.72);
            pb.move_to(cx + r * 0.36, cy - r * 0.72);
            pb.line_to(cx + r * 0.22, cy + r * 0.72);
            pb.move_to(cx - r * 0.72, cy - r * 0.24);
            pb.line_to(cx + r * 0.72, cy - r * 0.24);
            pb.move_to(cx - r * 0.72, cy + r * 0.28);
            pb.line_to(cx + r * 0.72, cy + r * 0.28);
        }
        _ => {
            // Flags
            pb.move_to(cx - r * 0.55, cy + r * 0.85);
            pb.line_to(cx - r * 0.55, cy - r * 0.78);
            pb.line_to(cx + r * 0.68, cy - r * 0.55);
            pb.line_to(cx + r * 0.42, cy - r * 0.10);
            pb.line_to(cx - r * 0.55, cy + r * 0.05);
        }
    }
    if let Some(p) = pb.finish() {
        stroke_solid_path(pm, &p, fg, &stroke);
    }
}

fn draw_color_swatch(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    color: [u8; 4],
    is_selected: bool,
    is_hovered: bool,
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let r = (rect.w as f32) * 0.35;
    let luma =
        0.299 * f32::from(color[0]) + 0.587 * f32::from(color[1]) + 0.114 * f32::from(color[2]);

    draw_circle(pm, cx, cy, r, color);
    // 深/炭黑等低亮度色块始终自带半透白细边, 防止与深色半透明面板融为一体
    let inner_rim = if luma < 72.0 {
        [255, 255, 255, 190]
    } else {
        [255, 255, 255, 72]
    };
    draw_circle_stroke(pm, cx, cy, r, inner_rim, 1.25 * scale);

    if is_selected {
        draw_circle_stroke(
            pm,
            cx,
            cy,
            r + 2.6 * scale,
            [255, 255, 255, 245],
            1.6 * scale,
        );
    } else if is_hovered {
        draw_circle_stroke(
            pm,
            cx,
            cy,
            r + 2.4 * scale,
            [255, 255, 255, 125],
            1.2 * scale,
        );
    }
}

fn draw_toolbar_divider(
    pm: &mut PixmapMut<'_>,
    origin: PhysicalPx,
    (dx, y1, y2): (i32, i32, i32),
    scale: f32,
    theme: &PlatformTheme,
) {
    fill_rect(
        pm,
        PhysicalRect {
            x: dx - origin.x,
            y: y1 - origin.y,
            w: (scale.round() as u32).max(1),
            h: u32::try_from((y2 - y1).max(1)).unwrap_or(1),
        },
        theme.divider,
    );
}

fn pill_state_color(active: bool, is_hovered: bool, theme: &PlatformTheme) -> Option<[u8; 4]> {
    if active {
        Some(theme.accent)
    } else if is_hovered {
        Some(theme.hover_fill)
    } else {
        None
    }
}

fn draw_popover_notch(
    pm: &mut PixmapMut<'_>,
    sub_rect: PhysicalRect,
    anchor_cx: i32,
    sub_below: bool,
    scale: f32,
    theme: &PlatformTheme,
) {
    let half_base = 5.5 * scale;
    let tip_h = 5.0 * scale;
    let cx = (anchor_cx as f32).clamp(
        sub_rect.x as f32 + half_base + 10.0 * scale,
        (sub_rect.x + i32::try_from(sub_rect.w).unwrap_or(0)) as f32 - half_base - 10.0 * scale,
    );
    let mut pb = PathBuilder::new();
    if sub_below {
        let base_y = sub_rect.y as f32 + 0.5;
        pb.move_to(cx - half_base, base_y);
        pb.line_to(cx, base_y - tip_h);
        pb.line_to(cx + half_base, base_y);
    } else {
        let base_y = (sub_rect.y + i32::try_from(sub_rect.h).unwrap_or(0)) as f32 - 0.5;
        pb.move_to(cx - half_base, base_y);
        pb.line_to(cx, base_y + tip_h);
        pb.line_to(cx + half_base, base_y);
    }
    pb.close();
    if let Some(path) = pb.finish() {
        let notch_color = [
            theme.sub_panel_tint[0],
            theme.sub_panel_tint[1],
            theme.sub_panel_tint[2],
            235,
        ];
        fill_solid_path(pm, &path, notch_color);
    }
}

fn draw_button_icon(
    pm: &mut PixmapMut<'_>,
    r: PhysicalRect,
    btn: ToolbarButton,
    fg: [u8; 4],
    scale: f32,
    external_names: &[String],
) {
    let cx = r.x as f32 + r.w as f32 * 0.5;
    let cy = r.y as f32 + r.h as f32 * 0.5;
    if btn == ToolbarButton::Mosaic {
        let cell = (3.6 * scale).round().max(3.0) as u32;
        let gap = (1.6 * scale).round().max(1.0) as i32;
        let ci = i32::try_from(cell).unwrap_or(3);
        let total = ci * 3 + gap * 2;
        let x0 = (cx - total as f32 * 0.5).round() as i32;
        let y0 = (cy - total as f32 * 0.5).round() as i32;
        for row in 0..3_i32 {
            for col in 0..3_i32 {
                let c = if (row + col) % 2 == 0 {
                    fg
                } else {
                    [fg[0], fg[1], fg[2], 96]
                };
                fill_rounded_rect(
                    pm,
                    PhysicalRect {
                        x: x0 + col * (ci + gap),
                        y: y0 + row * (ci + gap),
                        w: cell,
                        h: cell,
                    },
                    (0.9 * scale).max(0.5),
                    c,
                );
            }
        }
        return;
    }

    if let ToolbarButton::External(idx) = btn {
        let badge_r = PhysicalRect {
            x: r.x + (6.0 * scale).round() as i32,
            y: r.y + (5.0 * scale).round() as i32,
            w: r.w.saturating_sub((12.0 * scale).round() as u32),
            h: r.h.saturating_sub((10.0 * scale).round() as u32),
        };
        stroke_rounded_rect(
            pm,
            badge_r.x as f32,
            badge_r.y as f32,
            badge_r.w as f32,
            badge_r.h as f32,
            4.5 * scale,
            [fg[0], fg[1], fg[2], 145],
            1.3 * scale,
        );
        let glyph = external_names
            .get(idx)
            .and_then(|s| s.chars().next())
            .unwrap_or('P')
            .to_ascii_uppercase()
            .to_string();
        draw_centered_text(pm, badge_r, &glyph, 11.0 * scale, fg, true);
        return;
    }

    let d = 6.5 * scale;
    let stroke = Stroke {
        width: (1.75 * scale).max(1.5),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    let mut pb = PathBuilder::new();
    match btn {
        ToolbarButton::Select => {
            // 经典斜向选择指针图标
            pb.move_to(cx - d * 0.55, cy - d * 0.85);
            pb.line_to(cx - d * 0.55, cy + d * 0.72);
            pb.line_to(cx - d * 0.08, cy + d * 0.28);
            pb.line_to(cx + d * 0.25, cy + d * 0.88);
            pb.line_to(cx + d * 0.48, cy + d * 0.76);
            pb.line_to(cx + d * 0.14, cy + d * 0.18);
            pb.line_to(cx + d * 0.68, cy + d * 0.18);
            pb.close();
        }
        ToolbarButton::Shape => {
            // 几何叠层图标 (方 + 圆重叠轮廓, 代表多形状透明裁剪)
            if let Some(r_path) = rounded_rect_path(
                cx - d * 0.85,
                cy - d * 0.85,
                d * 1.05,
                d * 1.05,
                2.2 * scale,
            ) {
                stroke_solid_path(pm, &r_path, fg, &stroke);
            }
            draw_circle_stroke(
                pm,
                cx + d * 0.28,
                cy + d * 0.28,
                d * 0.56,
                fg,
                (1.75 * scale).max(1.5),
            );
            return;
        }
        ToolbarButton::Highlight => {
            // 聚光太阳图标 (中心亮点 + 8 向射线)
            draw_circle(pm, cx, cy, d * 0.36, fg);
            for i in 0..8 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_4;
                let (sa, ca) = ang.sin_cos();
                pb.move_to(cx + ca * d * 0.58, cy + sa * d * 0.58);
                pb.line_to(cx + ca * d * 0.88, cy + sa * d * 0.88);
            }
        }
        ToolbarButton::Arrow => {
            let sx = cx - d * 0.85;
            let sy = cy + d * 0.85;
            let ex = cx + d * 0.85;
            let ey = cy - d * 0.85;
            pb.move_to(sx, sy);
            pb.line_to(ex, ey);
            pb.move_to(ex - d * 0.72, ey);
            pb.line_to(ex, ey);
            pb.line_to(ex, ey + d * 0.72);
        }
        ToolbarButton::ShapeAnnotate => {
            if let Some(r_path) = rounded_rect_path(
                cx - d * 0.78,
                cy - d * 0.62,
                d * 1.56,
                d * 1.24,
                2.0 * scale,
            ) {
                stroke_solid_path(pm, &r_path, fg, &stroke);
            }
            return;
        }
        ToolbarButton::Marker => {
            // 荧光马克笔斜切笔头 + 底部高亮彩带轮廓
            pb.move_to(cx - d * 0.52, cy + d * 0.28);
            pb.line_to(cx + d * 0.22, cy - d * 0.72);
            pb.line_to(cx + d * 0.68, cy - d * 0.36);
            pb.line_to(cx - d * 0.06, cy + d * 0.62);
            pb.close();
            pb.move_to(cx - d * 0.80, cy + d * 0.78);
            pb.line_to(cx + d * 0.76, cy + d * 0.78);
        }
        ToolbarButton::Counter => {
            draw_circle_stroke(pm, cx, cy, d * 0.82, fg, (1.65 * scale).max(1.4));
            let ch_rect = PhysicalRect {
                x: r.x,
                y: r.y + (0.5 * scale).round() as i32,
                w: r.w,
                h: r.h,
            };
            draw_centered_text(pm, ch_rect, "1", 9.8 * scale, fg, true);
            return;
        }
        ToolbarButton::Backdrop => {
            if let Some(outer) = rounded_rect_path(
                cx - d * 0.86,
                cy - d * 0.78,
                d * 1.72,
                d * 1.56,
                2.6 * scale,
            ) {
                stroke_solid_path(pm, &outer, [fg[0], fg[1], fg[2], 145], &stroke);
            }
            if let Some(inner) = rounded_rect_path(
                cx - d * 0.46,
                cy - d * 0.40,
                d * 0.92,
                d * 0.80,
                1.6 * scale,
            ) {
                fill_solid_path(pm, &inner, fg);
            }
            return;
        }
        ToolbarButton::Aspect => {
            // 裁切/宽高比互锁折角图标
            pb.move_to(cx - d * 0.58, cy - d * 0.90);
            pb.line_to(cx - d * 0.58, cy + d * 0.58);
            pb.line_to(cx + d * 0.90, cy + d * 0.58);
            pb.move_to(cx - d * 0.90, cy - d * 0.52);
            pb.line_to(cx + d * 0.52, cy - d * 0.52);
            pb.line_to(cx + d * 0.52, cy + d * 0.90);
        }
        ToolbarButton::PixelSnap => {
            // 四角向内吸附箭头瞄准中心小图标
            if let Some(core) = rounded_rect_path(
                cx - d * 0.28,
                cy - d * 0.28,
                d * 0.56,
                d * 0.56,
                1.4 * scale,
            ) {
                fill_solid_path(pm, &core, fg);
            }
            pb.move_to(cx, cy - d * 0.94);
            pb.line_to(cx, cy - d * 0.52);
            pb.move_to(cx, cy + d * 0.94);
            pb.line_to(cx, cy + d * 0.52);
            pb.move_to(cx - d * 0.94, cy);
            pb.line_to(cx - d * 0.52, cy);
            pb.move_to(cx + d * 0.94, cy);
            pb.line_to(cx + d * 0.52, cy);
        }
        ToolbarButton::Text => {
            pb.move_to(cx - d * 0.66, cy - d * 0.72);
            pb.line_to(cx + d * 0.66, cy - d * 0.72);
            pb.move_to(cx, cy - d * 0.72);
            pb.line_to(cx, cy + d * 0.78);
            pb.move_to(cx - d * 0.28, cy + d * 0.78);
            pb.line_to(cx + d * 0.28, cy + d * 0.78);
        }
        ToolbarButton::Sticker => {
            draw_circle_stroke(pm, cx, cy, d * 0.78, fg, (1.65 * scale).max(1.4));
            draw_circle(pm, cx, cy + d * 0.36, (1.1 * scale).max(1.1), fg);
            pb.move_to(cx, cy - d * 0.42);
            pb.line_to(cx, cy + d * 0.08);
        }
        ToolbarButton::Emoji => {
            draw_circle_stroke(pm, cx, cy, d * 0.80, fg, (1.65 * scale).max(1.4));
            draw_circle(
                pm,
                cx - d * 0.28,
                cy - d * 0.16,
                (1.15 * scale).max(1.1),
                fg,
            );
            draw_circle(
                pm,
                cx + d * 0.28,
                cy - d * 0.16,
                (1.15 * scale).max(1.1),
                fg,
            );
            pb.move_to(cx - d * 0.36, cy + d * 0.16);
            pb.quad_to(cx, cy + d * 0.60, cx + d * 0.36, cy + d * 0.16);
        }
        ToolbarButton::Loupe => {
            let lc = cx - d * 0.16;
            let lcy = cy - d * 0.16;
            let lr = d * 0.62;
            draw_circle_stroke(pm, lc, lcy, lr, fg, (1.75 * scale).max(1.5));
            let diag = lr * 0.707;
            pb.move_to(lc + diag, lcy + diag);
            pb.line_to(cx + d * 0.86, cy + d * 0.86);
            pb.move_to(lc - lr * 0.42, lcy);
            pb.line_to(lc + lr * 0.42, lcy);
            pb.move_to(lc, lcy - lr * 0.42);
            pb.line_to(lc, lcy + lr * 0.42);
        }
        ToolbarButton::Ocr => {
            // 四角取景框 + 居中识别字形 T (类似 Apple text.viewfinder)
            let b = d * 0.82;
            let arm = d * 0.34;
            pb.move_to(cx - b, cy - b + arm);
            pb.line_to(cx - b, cy - b);
            pb.line_to(cx - b + arm, cy - b);
            pb.move_to(cx + b - arm, cy - b);
            pb.line_to(cx + b, cy - b);
            pb.line_to(cx + b, cy - b + arm);
            pb.move_to(cx - b, cy + b - arm);
            pb.line_to(cx - b, cy + b);
            pb.line_to(cx - b + arm, cy + b);
            pb.move_to(cx + b - arm, cy + b);
            pb.line_to(cx + b, cy + b);
            pb.line_to(cx + b, cy + b - arm);
            pb.move_to(cx - d * 0.34, cy - d * 0.28);
            pb.line_to(cx + d * 0.34, cy - d * 0.28);
            pb.move_to(cx, cy - d * 0.28);
            pb.line_to(cx, cy + d * 0.36);
        }
        ToolbarButton::Scroll => {
            // 纵向双向长图滚动指示: 上下箭头 + 居中长页条纹
            pb.move_to(cx - d * 0.34, cy - d * 0.52);
            pb.line_to(cx, cy - d * 0.88);
            pb.line_to(cx + d * 0.34, cy - d * 0.52);
            pb.move_to(cx, cy - d * 0.86);
            pb.line_to(cx, cy + d * 0.86);
            pb.move_to(cx - d * 0.34, cy + d * 0.52);
            pb.line_to(cx, cy + d * 0.88);
            pb.line_to(cx + d * 0.34, cy + d * 0.52);
            pb.move_to(cx - d * 0.55, cy - d * 0.14);
            pb.line_to(cx + d * 0.55, cy - d * 0.14);
            pb.move_to(cx - d * 0.42, cy + d * 0.16);
            pb.line_to(cx + d * 0.42, cy + d * 0.16);
        }
        ToolbarButton::Pin => {
            pb.move_to(cx - d * 0.2, cy - d * 0.85);
            pb.line_to(cx + d * 0.82, cy + d * 0.17);
            pb.move_to(cx - d * 0.05, cy - d * 0.68);
            pb.line_to(cx - d * 0.42, cy - d * 0.05);
            pb.line_to(cx - d * 0.78, cy + d * 0.05);
            pb.line_to(cx - d * 0.05, cy + d * 0.78);
            pb.line_to(cx + d * 0.05, cy + d * 0.42);
            pb.line_to(cx + d * 0.68, cy + d * 0.05);
            pb.move_to(cx - d * 0.42, cy + d * 0.42);
            pb.line_to(cx - d * 0.88, cy + d * 0.88);
        }
        ToolbarButton::Undo => {
            pb.move_to(cx - d * 0.85, cy - d * 0.15);
            pb.line_to(cx + d * 0.3, cy - d * 0.15);
            pb.quad_to(cx + d * 0.9, cy - d * 0.15, cx + d * 0.9, cy + d * 0.42);
            pb.quad_to(cx + d * 0.9, cy + d * 0.88, cx + d * 0.15, cy + d * 0.88);
            pb.move_to(cx - d * 0.35, cy - d * 0.6);
            pb.line_to(cx - d * 0.88, cy - d * 0.15);
            pb.line_to(cx - d * 0.35, cy + d * 0.3);
        }
        ToolbarButton::Redo => {
            pb.move_to(cx + d * 0.85, cy - d * 0.15);
            pb.line_to(cx - d * 0.3, cy - d * 0.15);
            pb.quad_to(cx - d * 0.9, cy - d * 0.15, cx - d * 0.9, cy + d * 0.42);
            pb.quad_to(cx - d * 0.9, cy + d * 0.88, cx - d * 0.15, cy + d * 0.88);
            pb.move_to(cx + d * 0.35, cy - d * 0.6);
            pb.line_to(cx + d * 0.88, cy - d * 0.15);
            pb.line_to(cx + d * 0.35, cy + d * 0.3);
        }
        ToolbarButton::Save => {
            pb.move_to(cx, cy - d * 0.85);
            pb.line_to(cx, cy + d * 0.3);
            pb.move_to(cx - d * 0.45, cy - d * 0.12);
            pb.line_to(cx, cy + d * 0.35);
            pb.line_to(cx + d * 0.45, cy - d * 0.12);
            pb.move_to(cx - d * 0.88, cy + d * 0.35);
            pb.line_to(cx - d * 0.88, cy + d * 0.8);
            pb.line_to(cx + d * 0.88, cy + d * 0.8);
            pb.line_to(cx + d * 0.88, cy + d * 0.35);
        }
        ToolbarButton::SaveOptimized => {
            // 向内挤压双箭头 + 中心压扁平面: 直观表意无损压缩优化后保存
            pb.move_to(cx - d * 0.78, cy);
            pb.line_to(cx + d * 0.78, cy);
            pb.move_to(cx, cy - d * 0.88);
            pb.line_to(cx, cy - d * 0.24);
            pb.move_to(cx - d * 0.34, cy - d * 0.56);
            pb.line_to(cx, cy - d * 0.22);
            pb.line_to(cx + d * 0.34, cy - d * 0.56);
            pb.move_to(cx, cy + d * 0.88);
            pb.line_to(cx, cy + d * 0.24);
            pb.move_to(cx - d * 0.34, cy + d * 0.56);
            pb.line_to(cx, cy + d * 0.22);
            pb.line_to(cx + d * 0.34, cy + d * 0.56);
        }
        ToolbarButton::Cancel => {
            pb.move_to(cx - d * 0.62, cy - d * 0.62);
            pb.line_to(cx + d * 0.62, cy + d * 0.62);
            pb.move_to(cx + d * 0.62, cy - d * 0.62);
            pb.line_to(cx - d * 0.62, cy + d * 0.62);
        }
        ToolbarButton::Copy => {
            pb.move_to(cx - d * 0.72, cy + d * 0.05);
            pb.line_to(cx - d * 0.15, cy + d * 0.62);
            pb.line_to(cx + d * 0.82, cy - d * 0.55);
        }
        ToolbarButton::Mosaic | ToolbarButton::External(_) => unreachable!(),
    }
    if let Some(p) = pb.finish() {
        stroke_solid_path(pm, &p, fg, &stroke);
    }
}

fn draw_marker_text_snap_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    marker_color: [u8; 4],
    active: bool,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let bar_w = 15.0 * scale;
    let bar_h = 7.5 * scale;
    let bar_x = cx - bar_w * 0.5;
    let bar_y = cy - bar_h * 0.5 + 0.6 * scale;
    let bar_alpha = if active { 145 } else { 68 };
    if let Some(path) = rounded_rect_path(bar_x, bar_y, bar_w, bar_h, (2.2 * scale).max(1.5)) {
        fill_solid_path(
            pm,
            &path,
            [marker_color[0], marker_color[1], marker_color[2], bar_alpha],
        );
    }

    let mut pb = PathBuilder::new();
    let dx = 3.6 * scale;
    let top_y = cy - 4.4 * scale;
    let bot_y = cy + 4.0 * scale;
    let bar_mid_y = cy + 1.0 * scale;
    pb.move_to(cx - dx, bot_y);
    pb.line_to(cx, top_y);
    pb.line_to(cx + dx, bot_y);
    pb.move_to(cx - dx * 0.58, bar_mid_y);
    pb.line_to(cx + dx * 0.58, bar_mid_y);
    if let Some(path) = pb.finish() {
        let stroke = Stroke {
            width: (1.5 * scale).max(1.2),
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        stroke_solid_path(pm, &path, fg, &stroke);
    }
}

fn draw_circle(pm: &mut PixmapMut<'_>, cx: f32, cy: f32, r: f32, color: [u8; 4]) {
    if let Some(path) = PathBuilder::from_circle(cx, cy, r) {
        fill_solid_path(pm, &path, color);
    }
}

fn draw_circle_stroke(
    pm: &mut PixmapMut<'_>,
    cx: f32,
    cy: f32,
    r: f32,
    color: [u8; 4],
    width: f32,
) {
    if let Some(path) = PathBuilder::from_circle(cx, cy, r) {
        let stroke = Stroke {
            width,
            ..Stroke::default()
        };
        stroke_solid_path(pm, &path, color, &stroke);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coords::{LogicalPt, MonitorMeta};

    fn test_snapshot(w: u32, h: u32) -> MonitorSnapshot {
        let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
        for y in 0..h {
            for x in 0..w {
                rgba.push(((x * 7) % 255) as u8);
                rgba.push(((y * 11) % 255) as u8);
                rgba.push(120);
                rgba.push(255);
            }
        }
        MonitorSnapshot {
            meta: MonitorMeta {
                display_id: 1,
                name: "Test".to_string(),
                is_primary: true,
                is_builtin: false,
                safe_area_top_pt: 0.0,
                physical_corner_radius_pt: 0.0,
                origin_logical: LogicalPt { x: 0.0, y: 0.0 },
                width_logical: f64::from(w),
                height_logical: f64::from(h),
                scale_factor: 1.0,
                width_px: w,
                height_px: h,
            },
            rgba,
        }
    }

    #[test]
    fn toolbar_flips_above_when_near_bottom_edge() {
        let sel = PhysicalRect {
            x: 100,
            y: 900,
            w: 400,
            h: 170,
        };
        let layout = ToolbarLayout::compute(
            sel,
            1920,
            1080,
            1.0,
            Some(ActiveTool::Arrow),
            EnabledToolbarTools::default(),
            Locale::En,
        );
        let main_r = layout.main_rect.expect("main rect");
        assert!(main_r.y < sel.y, "toolbar must flip above near bottom edge");

        let first_btn = &layout.boxes[0];
        let hit = layout.hit_test(PhysicalPx {
            x: first_btn.rect.x + 2,
            y: first_btn.rect.y + 2,
        });
        assert_eq!(hit, Some(ToolbarHit::Button(ToolbarButton::Arrow)));
    }

    #[test]
    fn minimal_toolbar_hides_annotation_and_history_buttons() {
        let sel = PhysicalRect {
            x: 100,
            y: 100,
            w: 400,
            h: 240,
        };
        let layout = ToolbarLayout::compute(
            sel,
            1920,
            1080,
            1.0,
            Some(ActiveTool::Arrow),
            EnabledToolbarTools::minimal(),
            Locale::ZhCn,
        );
        assert!(layout.sub_rect.is_none());
        let btns: Vec<ToolbarButton> = layout
            .boxes
            .iter()
            .filter_map(|b| match b.hit {
                ToolbarHit::Button(btn) => Some(btn),
                _ => None,
            })
            .collect();
        assert_eq!(
            btns,
            vec![
                ToolbarButton::Save,
                ToolbarButton::Cancel,
                ToolbarButton::Copy
            ]
        );

        let with_opt = EnabledToolbarTools {
            optimize: true,
            ..EnabledToolbarTools::minimal()
        };
        let opt_layout = ToolbarLayout::compute(sel, 1920, 1080, 1.0, None, with_opt, Locale::En);
        let opt_btns: Vec<ToolbarButton> = opt_layout
            .boxes
            .iter()
            .filter_map(|b| match b.hit {
                ToolbarHit::Button(btn) => Some(btn),
                _ => None,
            })
            .collect();
        assert_eq!(
            opt_btns,
            vec![
                ToolbarButton::Save,
                ToolbarButton::SaveOptimized,
                ToolbarButton::Cancel,
                ToolbarButton::Copy
            ]
        );
    }

    #[test]
    fn export_applies_mosaic_and_arrow_to_crop() {
        let snap = test_snapshot(100, 100);
        let sel = PhysicalRect {
            x: 10,
            y: 10,
            w: 60,
            h: 60,
        };
        let items = vec![
            AnnotationItem {
                id: 1,
                tool_id: "builtin.mosaic",
                primitive: DrawPrimitive::PixelateRect {
                    x: 0.0,
                    y: 0.0,
                    w: 20.0,
                    h: 20.0,
                    block_px: 10,
                },
            },
            AnnotationItem {
                id: 2,
                tool_id: "builtin.arrow",
                primitive: DrawPrimitive::Arrow {
                    start: CanvasLocalPt { x: 25.0, y: 30.0 },
                    end: CanvasLocalPt { x: 55.0, y: 30.0 },
                    color: [255, 0, 0, 255],
                    stroke_px: 4.0,
                    style: ArrowStyle::Single,
                },
            },
        ];
        let (w, h, out) =
            export_selection_rgba(&snap, sel, &items, &SelectionShape::Rect, None, 1.0);
        assert_eq!((w, h), (60, 60));

        let p00 = &out[0..3];
        let p55 = &out[((5 * 60 + 5) * 4)..((5 * 60 + 5) * 4 + 3)];
        assert_eq!(p00, p55);

        let has_red_arrow_pixel = (27..=33).any(|y| {
            (32..=50).any(|x| {
                let idx = (y * 60 + x) * 4;
                out[idx] > 210 && out[idx + 1] < 40 && out[idx + 2] < 40
            })
        });
        assert!(has_red_arrow_pixel, "expected hand-drawn red arrow fill");
    }

    #[test]
    fn export_applies_shape_text_callout_and_emoji_annotations() {
        let mut snap = test_snapshot(200, 160);
        for px in snap.rgba.as_chunks_mut::<4>().0.iter_mut() {
            px[0] = 20;
            px[1] = 22;
            px[2] = 26;
            px[3] = 255;
        }
        let sel = PhysicalRect {
            x: 0,
            y: 0,
            w: 200,
            h: 160,
        };
        let items = vec![
            AnnotationItem {
                id: 1,
                tool_id: "builtin.shape",
                primitive: DrawPrimitive::ShapeAnnotate {
                    kind: AnnotateShapeKind::Ellipse,
                    filled: false,
                    x: 10.0,
                    y: 10.0,
                    w: 70.0,
                    h: 50.0,
                    color: ARROW_PALETTE[0],
                    stroke_px: 4.0,
                },
            },
            AnnotationItem {
                id: 2,
                tool_id: "builtin.text",
                primitive: DrawPrimitive::TextSticker {
                    pos: CanvasLocalPt { x: 18.0, y: 80.0 },
                    text: "SNAP!".to_string(),
                    color: ARROW_PALETTE[5],
                    font_px: 24.0,
                },
            },
            AnnotationItem {
                id: 3,
                tool_id: "builtin.sticker",
                primitive: DrawPrimitive::CalloutSticker {
                    center: CanvasLocalPt { x: 140.0, y: 40.0 },
                    size_px: 44.0,
                    kind: StickerKind::Exclamation,
                    color: ARROW_PALETTE[2],
                    pointer_angle: None,
                },
            },
            AnnotationItem {
                id: 4,
                tool_id: "builtin.sticker",
                primitive: DrawPrimitive::EmojiSticker {
                    center: CanvasLocalPt { x: 145.0, y: 115.0 },
                    size_px: 44.0,
                    emoji: "🔥".to_string(),
                },
            },
        ];
        let (_, _, out) =
            export_selection_rgba(&snap, sel, &items, &SelectionShape::Rect, None, 1.0);
        // 炭黑字体 + 贴纸白边即使在纯深底 `(20,22,26)` 上也必须绘制高对比像素
        let bright_text_contour = (75..120).any(|y| {
            (12..110).any(|x| {
                let idx = (y * 200 + x) * 4;
                out[idx] > 200 && out[idx + 1] > 200 && out[idx + 2] > 200
            })
        });
        assert!(
            bright_text_contour,
            "black sticker text must keep white contour"
        );

        let yellow_badge = (25..55).any(|y| {
            (125..155).any(|x| {
                let idx = (y * 200 + x) * 4;
                out[idx] > 200 && out[idx + 1] > 160 && out[idx + 2] < 80
            })
        });
        assert!(yellow_badge, "callout sticker badge should render");
    }

    #[test]
    fn loupe_pan_samples_offset_region_in_export() {
        let mut snap = test_snapshot(140, 100);
        for y in 0..100 {
            for x in 0..140 {
                let off = (y * 140 + x) * 4;
                // 左半纯红, 右半纯蓝
                if x < 60 {
                    snap.rgba[off] = 240;
                    snap.rgba[off + 1] = 20;
                    snap.rgba[off + 2] = 20;
                } else {
                    snap.rgba[off] = 20;
                    snap.rgba[off + 1] = 40;
                    snap.rgba[off + 2] = 240;
                }
                snap.rgba[off + 3] = 255;
            }
        }
        let sel = PhysicalRect {
            x: 0,
            y: 0,
            w: 140,
            h: 100,
        };
        let items = vec![AnnotationItem {
            id: 1,
            tool_id: "builtin.loupe",
            primitive: DrawPrimitive::MagnifierLoupe {
                // 镜框固定放在右侧蓝区 (100,50), 但内容采样点平移到左侧红区 (30,50)
                center: CanvasLocalPt { x: 100.0, y: 50.0 },
                sample_center: CanvasLocalPt { x: 30.0, y: 50.0 },
                radius_px: 20.0,
                zoom: 2.0,
                border_px: 3.0,
            },
        }];
        let (_, _, out) =
            export_selection_rgba(&snap, sel, &items, &SelectionShape::Rect, None, 1.0);
        let lens_center = (50 * 140 + 100) * 4;
        assert!(
            out[lens_center] > 200 && out[lens_center + 2] < 40,
            "loupe at right should render panned red content from sample_center, got {:?}",
            &out[lens_center..lens_center + 3]
        );
    }

    #[test]
    fn export_applies_spotlight_loupe_three_tier_dimming() {
        let mut snap = test_snapshot(120, 120);
        for px in snap.rgba.as_chunks_mut::<4>().0.iter_mut() {
            px[0] = 200;
            px[1] = 200;
            px[2] = 200;
            px[3] = 255;
        }
        let sel = PhysicalRect {
            x: 10,
            y: 10,
            w: 100,
            h: 100,
        };
        let items = vec![AnnotationItem {
            id: 1,
            tool_id: "builtin.loupe",
            primitive: DrawPrimitive::MagnifierLoupe {
                center: CanvasLocalPt { x: 50.0, y: 50.0 },
                sample_center: CanvasLocalPt { x: 50.0, y: 50.0 },
                radius_px: 20.0,
                zoom: 2.0,
                border_px: 3.0,
            },
        }];
        let (_, _, out) =
            export_selection_rgba(&snap, sel, &items, &SelectionShape::Rect, None, 1.0);

        let corner_r = out[0];
        assert!(
            (138..=148).contains(&corner_r),
            "expected ~143, got {corner_r}"
        );

        let center_idx = (50 * 100 + 50) * 4;
        assert!(
            (195..=205).contains(&out[center_idx]),
            "expected ~200 inside loupe, got {}",
            out[center_idx]
        );
    }

    #[test]
    fn export_applies_spotlight_highlight_without_zoom() {
        let mut snap = test_snapshot(120, 120);
        for px in snap.rgba.as_chunks_mut::<4>().0.iter_mut() {
            px[0] = 200;
            px[1] = 200;
            px[2] = 200;
            px[3] = 255;
        }
        let sel = PhysicalRect {
            x: 10,
            y: 10,
            w: 100,
            h: 100,
        };
        let items = vec![AnnotationItem {
            id: 1,
            tool_id: "builtin.highlight",
            primitive: DrawPrimitive::SpotlightHighlight {
                x: 30.0,
                y: 30.0,
                w: 40.0,
                h: 40.0,
                corner_radius_px: 0.0,
                dim_alpha: 136,
                show_outline: false,
            },
        }];
        let (_, _, out) =
            export_selection_rgba(&snap, sel, &items, &SelectionShape::Rect, None, 1.0);
        assert!(out[0] < 110, "outside should dim, got {}", out[0]);
        let inside_idx = (50 * 100 + 50) * 4;
        assert_eq!(out[inside_idx], 200);
        // 默认无描边: 边界像素平滑过渡, 不得出现 > 200 的白边高亮轮廓
        let edge_idx = (50 * 100 + 30) * 4;
        assert!(
            out[edge_idx] <= 200,
            "outline off should never brighten boundary, got {}",
            out[edge_idx]
        );

        let outlined = vec![AnnotationItem {
            id: 2,
            tool_id: "builtin.highlight",
            primitive: DrawPrimitive::SpotlightHighlight {
                x: 30.0,
                y: 30.0,
                w: 40.0,
                h: 40.0,
                corner_radius_px: 0.0,
                dim_alpha: 136,
                show_outline: true,
            },
        }];
        let (_, _, out_rim) =
            export_selection_rgba(&snap, sel, &outlined, &SelectionShape::Rect, None, 1.0);
        assert!(
            out_rim[edge_idx] > 200,
            "outline on should draw bright 1px border, got {}",
            out_rim[edge_idx]
        );
    }

    #[test]
    fn export_nonrect_cloud_and_stamp_produce_transparent_png() {
        let snap = test_snapshot(160, 120);
        let sel = PhysicalRect {
            x: 10,
            y: 10,
            w: 120,
            h: 90,
        };
        for shape in [
            SelectionShape::Cloud,
            SelectionShape::Stamp,
            SelectionShape::RoundedRect,
            SelectionShape::Ellipse,
            SelectionShape::Text("AI".to_string()),
        ] {
            let (w, h, out) = export_selection_rgba(&snap, sel, &[], &shape, None, 1.0);
            assert_eq!((w, h), (120, 90));
            let center_alpha = out[((45 * 120 + 60) * 4) + 3];
            assert!(
                out[3] < 200,
                "expected transparent corner pixel for shape {shape:?}, got alpha {}",
                out[3]
            );
            assert!(
                center_alpha > 0 || matches!(shape, SelectionShape::Text(_)),
                "expected opaque center for {shape:?}"
            );
        }
    }

    #[test]
    fn export_applies_captured_cursor_when_present() {
        let mut snap = test_snapshot(120, 120);
        for px in snap.rgba.as_chunks_mut::<4>().0.iter_mut() {
            px[0] = 128;
            px[1] = 128;
            px[2] = 128;
            px[3] = 255;
        }
        let sel = PhysicalRect {
            x: 10,
            y: 10,
            w: 100,
            h: 100,
        };
        let (_, _, out) = export_selection_rgba(
            &snap,
            sel,
            &[],
            &SelectionShape::Rect,
            Some(CanvasLocalPt { x: 40.0, y: 40.0 }),
            1.0,
        );
        // 光标尖端附近应写入深色指针像素 (远离处保持 128)
        let tip = (44 * 100 + 42) * 4;
        assert!(out[tip] < 60, "expected dark cursor fill, got {}", out[tip]);
        assert_eq!(out[0], 128);
    }

    #[test]
    fn render_visual_audit_samples_when_requested() {
        if std::env::var_os("SNAP_VISUAL_AUDIT").is_none() {
            return;
        }
        let (w, h, scale) = (1400_u32, 900_u32, 2.0_f64);
        let mut rgba = vec![0_u8; (w as usize) * (h as usize) * 4];
        for y in 0..h {
            for x in 0..w {
                let idx = ((y as usize) * (w as usize) + (x as usize)) * 4;
                let (r, g, b) = if x < 420 {
                    if y < 64 {
                        (236, 238, 242)
                    } else {
                        (246, 247, 250)
                    }
                } else {
                    let band = (y / 38) % 6 == 0 && (x % 420) > 36 && (x % 420) < 340;
                    if band {
                        (56, 189, 248)
                    } else if (y / 38) % 2 == 0 && (x % 18) < 10 && x > 480 && x < 1260 {
                        (212, 216, 224)
                    } else {
                        (22, 24, 29)
                    }
                };
                rgba[idx] = r;
                rgba[idx + 1] = g;
                rgba[idx + 2] = b;
                rgba[idx + 3] = 255;
            }
        }
        let snap = MonitorSnapshot {
            meta: MonitorMeta {
                display_id: 1,
                name: "Built-in".to_string(),
                is_primary: true,
                is_builtin: true,
                safe_area_top_pt: 37.0,
                physical_corner_radius_pt: 22.0,
                origin_logical: LogicalPt { x: 0.0, y: 0.0 },
                width_logical: f64::from(w) / scale,
                height_logical: f64::from(h) / scale,
                scale_factor: scale,
                width_px: w,
                height_px: h,
            },
            rgba,
        };
        let cache = MonitorCanvasCache::from_snapshot(&snap);
        let mut buf = vec![0_u32; (w as usize) * (h as usize)];
        let mut scratch = OverlayScratch::default();

        let write_buf = |name: &str, buf: &[u32]| {
            let mut out = vec![0_u8; buf.len() * 4];
            for (dst, &px) in out.as_chunks_mut::<4>().0.iter_mut().zip(buf.iter()) {
                dst[0] = ((px >> 16) & 0xff) as u8;
                dst[1] = ((px >> 8) & 0xff) as u8;
                dst[2] = (px & 0xff) as u8;
                dst[3] = 255;
            }
            let img = image::RgbaImage::from_raw(w, h, out).unwrap();
            img.save(format!("/tmp/snap-audit-{name}.png")).unwrap();
        };

        let enabled = EnabledToolbarTools::default();

        let hover_state = OverlayRenderState {
            locale: Locale::ZhCn,
            is_hovering: true,
            show_crosshair: true,
            show_magnifier: true,
            magnifier_focus: None,
            magnifier_zoom_idx: 1,
            show_tooltip: false,
            show_hover_settings_hint: true,
            show_shortcut_hud: true,
            snap_detect_mode: SnapDetectMode::Window,
            ax_trusted: true,
            captured_cursor_px: Some(PhysicalPx { x: 300, y: 180 }),
            history_indicator: None,
            snapped_window: Some(PhysicalRect {
                x: 60,
                y: 80,
                w: 340,
                h: 680,
            }),
            snapped_app_name: Some("访达"),
            selection: None,
            selection_shape: &SelectionShape::Rect,
            shape_text_editing: false,
            cursor_px: Some(PhysicalPx { x: 240, y: 310 }),
            scale,
            display_corner_radius_pt: 22.0,
            safe_area_top_pt: 37.0,
            items: &[],
            selected_ids: &[],
            marquee_local: None,
            preview: &[],
            active_tool: None,
            can_undo: false,
            can_redo: false,
            arrow_style: ArrowStyle::Single,
            arrow_color_idx: 0,
            arrow_width_idx: Some(1),
            arrow_stroke_pt: 4.5,
            shape_kind_box: AnnotateShapeKind::Rect,
            shape_color_idx: 0,
            shape_width_idx: Some(1),
            shape_stroke_pt: 4.5,
            text_color_idx: 0,
            text_size_idx: Some(1),
            text_font_pt: 24.0,
            active_text_edit: None,
            active_text_preedit: None,
            editing_text_item_id: None,
            sticker_kind: StickerKind::Exclamation,
            sticker_color_idx: 0,
            sticker_pointer_mode: true,
            emoji_selected: "🔥",
            emoji_size_idx: Some(1),
            emoji_size_pt: 44.0,
            emoji_search_query: "",
            emoji_search_preedit: "",
            emoji_search_focused: false,
            emoji_picker_open: false,
            mosaic_mode: MosaicMode::Rect,
            mosaic_block_idx: Some(1),
            mosaic_block_pt: 10,
            mosaic_brush_radius_pt: 18.0,
            highlight_rounded: true,
            highlight_corner_radius_pt: 8.0,
            highlight_outline: false,
            highlight_dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
            loupe_drag_mode: LoupeDragMode::Lens,
            loupe_zoom_idx: Some(1),
            loupe_zoom: 2.2,
            loupe_radius_pt: 54.0,
            loupe_border_idx: Some(1),
            loupe_border_pt: 3.2,
            shape_filled: false,
            marker_color_idx: 0,
            marker_width_idx: Some(1),
            marker_width_pt: MARKER_WIDTHS[1],
            marker_text_snap: true,
            marker_hover_line: None,
            counter_next_number: 1,
            counter_color_idx: 1,
            counter_size_idx: Some(1),
            backdrop_style: BackdropStyle::None,
            backdrop_padding_pt: 36.0,
            backdrop_corner_radius_pt: 14.0,
            aspect_preset: AspectRatioPreset::Freeform,
            aspect_menu_open: false,
            aspect_editing_w: false,
            aspect_editing_h: false,
            aspect_width_input: "",
            aspect_height_input: "",
            external_names: &[],
            hovered_toolbar: Some(ToolbarHit::HoverSettings),
            toolbar: &ToolbarLayout::default(),
        };
        render_overlay_frame(&mut buf, &cache, &hover_state, &mut scratch);
        write_buf("hover", &buf);

        let sel = PhysicalRect {
            x: 320,
            y: 120,
            w: 860,
            h: 520,
        };
        let tb_arrow = ToolbarLayout::compute(
            sel,
            w,
            h,
            scale,
            Some(ActiveTool::Arrow),
            enabled,
            Locale::ZhCn,
        );
        let items_arrow = vec![
            AnnotationItem {
                id: 1,
                tool_id: "builtin.arrow",
                primitive: DrawPrimitive::Arrow {
                    start: CanvasLocalPt { x: 140.0, y: 380.0 },
                    end: CanvasLocalPt { x: 560.0, y: 160.0 },
                    color: ARROW_PALETTE[0],
                    stroke_px: 12.0,
                    style: ArrowStyle::Single,
                },
            },
            AnnotationItem {
                id: 2,
                tool_id: "builtin.arrow",
                primitive: DrawPrimitive::Arrow {
                    start: CanvasLocalPt { x: 590.0, y: 400.0 },
                    end: CanvasLocalPt { x: 430.0, y: 290.0 },
                    color: ARROW_PALETTE[4],
                    stroke_px: 8.5,
                    style: ArrowStyle::Single,
                },
            },
        ];
        let arrow_state = OverlayRenderState {
            locale: Locale::ZhCn,
            is_hovering: false,
            show_crosshair: false,
            show_magnifier: false,
            magnifier_focus: None,
            magnifier_zoom_idx: 1,
            show_tooltip: true,
            show_hover_settings_hint: false,
            show_shortcut_hud: false,
            snap_detect_mode: SnapDetectMode::Window,
            ax_trusted: false,
            captured_cursor_px: None,
            history_indicator: None,
            snapped_window: None,
            snapped_app_name: None,
            selection: Some(sel),
            selection_shape: &SelectionShape::Rect,
            shape_text_editing: false,
            cursor_px: Some(PhysicalPx { x: 700, y: 360 }),
            scale,
            display_corner_radius_pt: 0.0,
            safe_area_top_pt: 0.0,
            items: &items_arrow,
            selected_ids: &[1],
            marquee_local: None,
            preview: &[],
            active_tool: Some(ActiveTool::Arrow),
            can_undo: true,
            can_redo: false,
            arrow_style: ArrowStyle::Single,
            arrow_color_idx: 0,
            arrow_width_idx: None,
            arrow_stroke_pt: 6.0,
            shape_kind_box: AnnotateShapeKind::Rect,
            shape_color_idx: 0,
            shape_width_idx: Some(1),
            shape_stroke_pt: 4.5,
            text_color_idx: 0,
            text_size_idx: Some(1),
            text_font_pt: 24.0,
            active_text_edit: None,
            active_text_preedit: None,
            editing_text_item_id: None,
            sticker_kind: StickerKind::Exclamation,
            sticker_color_idx: 0,
            sticker_pointer_mode: true,
            emoji_selected: "🔥",
            emoji_size_idx: Some(1),
            emoji_size_pt: 44.0,
            emoji_search_query: "",
            emoji_search_preedit: "",
            emoji_search_focused: false,
            emoji_picker_open: false,
            mosaic_mode: MosaicMode::Rect,
            mosaic_block_idx: Some(1),
            mosaic_block_pt: 10,
            mosaic_brush_radius_pt: 18.0,
            highlight_rounded: true,
            highlight_corner_radius_pt: 8.0,
            highlight_outline: false,
            highlight_dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
            loupe_drag_mode: LoupeDragMode::Lens,
            loupe_zoom_idx: Some(1),
            loupe_zoom: 2.2,
            loupe_radius_pt: 54.0,
            loupe_border_idx: Some(1),
            loupe_border_pt: 3.2,
            shape_filled: false,
            marker_color_idx: 0,
            marker_width_idx: Some(1),
            marker_width_pt: MARKER_WIDTHS[1],
            marker_text_snap: true,
            marker_hover_line: None,
            counter_next_number: 1,
            counter_color_idx: 1,
            counter_size_idx: Some(1),
            backdrop_style: BackdropStyle::None,
            backdrop_padding_pt: 36.0,
            backdrop_corner_radius_pt: 14.0,
            aspect_preset: AspectRatioPreset::Freeform,
            aspect_menu_open: false,
            aspect_editing_w: false,
            aspect_editing_h: false,
            aspect_width_input: "",
            aspect_height_input: "",
            external_names: &[],
            hovered_toolbar: Some(ToolbarHit::Button(ToolbarButton::Undo)),
            toolbar: &tb_arrow,
        };
        render_overlay_frame(&mut buf, &cache, &arrow_state, &mut scratch);
        write_buf("arrow", &buf);

        let tb_mosaic = ToolbarLayout::compute(
            sel,
            w,
            h,
            scale,
            Some(ActiveTool::Mosaic),
            enabled,
            Locale::ZhCn,
        );
        let preview_mosaic = vec![DrawPrimitive::PixelateRect {
            x: 180.0,
            y: 120.0,
            w: 420.0,
            h: 160.0,
            block_px: 20,
        }];
        let mosaic_state = OverlayRenderState {
            locale: Locale::ZhCn,
            is_hovering: false,
            show_crosshair: false,
            show_magnifier: false,
            magnifier_focus: None,
            magnifier_zoom_idx: 1,
            show_tooltip: true,
            show_hover_settings_hint: false,
            show_shortcut_hud: false,
            snap_detect_mode: SnapDetectMode::Window,
            ax_trusted: false,
            captured_cursor_px: None,
            history_indicator: None,
            snapped_window: None,
            snapped_app_name: None,
            selection: Some(sel),
            selection_shape: &SelectionShape::Rect,
            shape_text_editing: false,
            cursor_px: Some(PhysicalPx { x: 640, y: 390 }),
            scale,
            display_corner_radius_pt: 0.0,
            safe_area_top_pt: 0.0,
            items: &[],
            selected_ids: &[],
            marquee_local: None,
            preview: &preview_mosaic,
            active_tool: Some(ActiveTool::Mosaic),
            can_undo: false,
            can_redo: false,
            arrow_style: ArrowStyle::Single,
            arrow_color_idx: 0,
            arrow_width_idx: Some(1),
            arrow_stroke_pt: 4.5,
            shape_kind_box: AnnotateShapeKind::Rect,
            shape_color_idx: 0,
            shape_width_idx: Some(1),
            shape_stroke_pt: 4.5,
            text_color_idx: 0,
            text_size_idx: Some(1),
            text_font_pt: 24.0,
            active_text_edit: None,
            active_text_preedit: None,
            editing_text_item_id: None,
            sticker_kind: StickerKind::Exclamation,
            sticker_color_idx: 0,
            sticker_pointer_mode: true,
            emoji_selected: "🔥",
            emoji_size_idx: Some(1),
            emoji_size_pt: 44.0,
            emoji_search_query: "",
            emoji_search_preedit: "",
            emoji_search_focused: false,
            emoji_picker_open: false,
            mosaic_mode: MosaicMode::Brush,
            mosaic_block_idx: None,
            mosaic_block_pt: 10,
            mosaic_brush_radius_pt: 26.0,
            highlight_rounded: true,
            highlight_corner_radius_pt: 8.0,
            highlight_outline: false,
            highlight_dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
            loupe_drag_mode: LoupeDragMode::Lens,
            loupe_zoom_idx: Some(1),
            loupe_zoom: 2.2,
            loupe_radius_pt: 54.0,
            loupe_border_idx: Some(1),
            loupe_border_pt: 3.2,
            shape_filled: false,
            marker_color_idx: 0,
            marker_width_idx: Some(1),
            marker_width_pt: MARKER_WIDTHS[1],
            marker_text_snap: true,
            marker_hover_line: None,
            counter_next_number: 1,
            counter_color_idx: 1,
            counter_size_idx: Some(1),
            backdrop_style: BackdropStyle::None,
            backdrop_padding_pt: 36.0,
            backdrop_corner_radius_pt: 14.0,
            aspect_preset: AspectRatioPreset::Freeform,
            aspect_menu_open: false,
            aspect_editing_w: false,
            aspect_editing_h: false,
            aspect_width_input: "",
            aspect_height_input: "",
            external_names: &[],
            hovered_toolbar: Some(ToolbarHit::MosaicFreeSize),
            toolbar: &tb_mosaic,
        };
        render_overlay_frame(&mut buf, &cache, &mosaic_state, &mut scratch);
        write_buf("mosaic", &buf);

        let tb_highlight = ToolbarLayout::compute(
            sel,
            w,
            h,
            scale,
            Some(ActiveTool::Highlight),
            enabled,
            Locale::ZhCn,
        );
        let items_hl = vec![AnnotationItem {
            id: 1,
            tool_id: "builtin.highlight",
            primitive: DrawPrimitive::SpotlightHighlight {
                x: 160.0,
                y: 120.0,
                w: 380.0,
                h: 220.0,
                corner_radius_px: 16.0,
                dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
                show_outline: false,
            },
        }];
        let preview_hl = vec![DrawPrimitive::SpotlightHighlight {
            x: 560.0,
            y: 200.0,
            w: 220.0,
            h: 160.0,
            corner_radius_px: 16.0,
            dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
            show_outline: false,
        }];
        let hl_state = OverlayRenderState {
            locale: Locale::ZhCn,
            is_hovering: false,
            show_crosshair: false,
            show_magnifier: false,
            magnifier_focus: None,
            magnifier_zoom_idx: 1,
            show_tooltip: true,
            show_hover_settings_hint: false,
            show_shortcut_hud: false,
            snap_detect_mode: SnapDetectMode::Window,
            ax_trusted: false,
            captured_cursor_px: None,
            history_indicator: None,
            snapped_window: None,
            snapped_app_name: None,
            selection: Some(sel),
            selection_shape: &SelectionShape::Rect,
            shape_text_editing: false,
            cursor_px: Some(PhysicalPx { x: 680, y: 280 }),
            scale,
            display_corner_radius_pt: 0.0,
            safe_area_top_pt: 0.0,
            items: &items_hl,
            selected_ids: &[],
            marquee_local: None,
            preview: &preview_hl,
            active_tool: Some(ActiveTool::Highlight),
            can_undo: true,
            can_redo: false,
            arrow_style: ArrowStyle::Single,
            arrow_color_idx: 0,
            arrow_width_idx: Some(1),
            arrow_stroke_pt: 4.5,
            shape_kind_box: AnnotateShapeKind::Rect,
            shape_color_idx: 0,
            shape_width_idx: Some(1),
            shape_stroke_pt: 4.5,
            text_color_idx: 0,
            text_size_idx: Some(1),
            text_font_pt: 24.0,
            active_text_edit: None,
            active_text_preedit: None,
            editing_text_item_id: None,
            sticker_kind: StickerKind::Exclamation,
            sticker_color_idx: 0,
            sticker_pointer_mode: true,
            emoji_selected: "🔥",
            emoji_size_idx: Some(1),
            emoji_size_pt: 44.0,
            emoji_search_query: "",
            emoji_search_preedit: "",
            emoji_search_focused: false,
            emoji_picker_open: false,
            mosaic_mode: MosaicMode::Rect,
            mosaic_block_idx: Some(1),
            mosaic_block_pt: 10,
            mosaic_brush_radius_pt: 18.0,
            highlight_rounded: true,
            highlight_corner_radius_pt: 8.0,
            highlight_outline: false,
            highlight_dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
            loupe_drag_mode: LoupeDragMode::Lens,
            loupe_zoom_idx: Some(1),
            loupe_zoom: 2.2,
            loupe_radius_pt: 54.0,
            loupe_border_idx: Some(1),
            loupe_border_pt: 3.2,
            shape_filled: false,
            marker_color_idx: 0,
            marker_width_idx: Some(1),
            marker_width_pt: MARKER_WIDTHS[1],
            marker_text_snap: true,
            marker_hover_line: None,
            counter_next_number: 1,
            counter_color_idx: 1,
            counter_size_idx: Some(1),
            backdrop_style: BackdropStyle::None,
            backdrop_padding_pt: 36.0,
            backdrop_corner_radius_pt: 14.0,
            aspect_preset: AspectRatioPreset::Freeform,
            aspect_menu_open: false,
            aspect_editing_w: false,
            aspect_editing_h: false,
            aspect_width_input: "",
            aspect_height_input: "",
            external_names: &[],
            hovered_toolbar: Some(ToolbarHit::HighlightDimPreset(1)),
            toolbar: &tb_highlight,
        };
        render_overlay_frame(&mut buf, &cache, &hl_state, &mut scratch);
        write_buf("highlight", &buf);

        let tb_loupe = ToolbarLayout::compute(
            sel,
            w,
            h,
            scale,
            Some(ActiveTool::Loupe),
            enabled,
            Locale::ZhCn,
        );
        let items_loupe = vec![AnnotationItem {
            id: 1,
            tool_id: "builtin.loupe",
            primitive: DrawPrimitive::MagnifierLoupe {
                center: CanvasLocalPt { x: 520.0, y: 260.0 },
                sample_center: CanvasLocalPt { x: 520.0, y: 260.0 },
                radius_px: 130.0,
                zoom: 2.2,
                border_px: 3.2,
            },
        }];
        let loupe_state = OverlayRenderState {
            locale: Locale::ZhCn,
            is_hovering: false,
            show_crosshair: false,
            show_magnifier: false,
            magnifier_focus: None,
            magnifier_zoom_idx: 1,
            show_tooltip: false,
            show_hover_settings_hint: false,
            show_shortcut_hud: false,
            snap_detect_mode: SnapDetectMode::Window,
            ax_trusted: false,
            captured_cursor_px: None,
            history_indicator: None,
            snapped_window: None,
            snapped_app_name: None,
            selection: Some(sel),
            selection_shape: &SelectionShape::Rect,
            shape_text_editing: false,
            cursor_px: Some(PhysicalPx { x: 840, y: 380 }),
            scale,
            display_corner_radius_pt: 0.0,
            safe_area_top_pt: 0.0,
            items: &items_loupe,
            selected_ids: &[],
            marquee_local: None,
            preview: &[],
            active_tool: Some(ActiveTool::Loupe),
            can_undo: true,
            can_redo: false,
            arrow_style: ArrowStyle::Single,
            arrow_color_idx: 0,
            arrow_width_idx: Some(1),
            arrow_stroke_pt: 4.5,
            shape_kind_box: AnnotateShapeKind::Rect,
            shape_color_idx: 0,
            shape_width_idx: Some(1),
            shape_stroke_pt: 4.5,
            text_color_idx: 0,
            text_size_idx: Some(1),
            text_font_pt: 24.0,
            active_text_edit: None,
            active_text_preedit: None,
            editing_text_item_id: None,
            sticker_kind: StickerKind::Exclamation,
            sticker_color_idx: 0,
            sticker_pointer_mode: true,
            emoji_selected: "🔥",
            emoji_size_idx: Some(1),
            emoji_size_pt: 44.0,
            emoji_search_query: "",
            emoji_search_preedit: "",
            emoji_search_focused: false,
            emoji_picker_open: false,
            mosaic_mode: MosaicMode::Rect,
            mosaic_block_idx: Some(1),
            mosaic_block_pt: 10,
            mosaic_brush_radius_pt: 18.0,
            highlight_rounded: true,
            highlight_corner_radius_pt: 8.0,
            highlight_outline: false,
            highlight_dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
            loupe_drag_mode: LoupeDragMode::Lens,
            loupe_zoom_idx: Some(1),
            loupe_zoom: 2.2,
            loupe_radius_pt: 65.0,
            loupe_border_idx: Some(1),
            loupe_border_pt: 3.2,
            shape_filled: false,
            marker_color_idx: 0,
            marker_width_idx: Some(1),
            marker_width_pt: MARKER_WIDTHS[1],
            marker_text_snap: true,
            marker_hover_line: None,
            counter_next_number: 1,
            counter_color_idx: 1,
            counter_size_idx: Some(1),
            backdrop_style: BackdropStyle::None,
            backdrop_padding_pt: 36.0,
            backdrop_corner_radius_pt: 14.0,
            aspect_preset: AspectRatioPreset::Freeform,
            aspect_menu_open: false,
            aspect_editing_w: false,
            aspect_editing_h: false,
            aspect_width_input: "",
            aspect_height_input: "",
            external_names: &[],
            hovered_toolbar: None,
            toolbar: &tb_loupe,
        };
        render_overlay_frame(&mut buf, &cache, &loupe_state, &mut scratch);
        write_buf("loupe", &buf);

        let tb_shape = ToolbarLayout::compute(
            sel,
            w,
            h,
            scale,
            Some(ActiveTool::Shape),
            enabled,
            Locale::ZhCn,
        );
        let cloud_state = OverlayRenderState {
            locale: Locale::ZhCn,
            is_hovering: false,
            show_crosshair: false,
            show_magnifier: false,
            magnifier_focus: None,
            magnifier_zoom_idx: 1,
            show_tooltip: true,
            show_hover_settings_hint: false,
            show_shortcut_hud: false,
            snap_detect_mode: SnapDetectMode::Window,
            ax_trusted: false,
            captured_cursor_px: None,
            history_indicator: None,
            snapped_window: None,
            snapped_app_name: None,
            selection: Some(sel),
            selection_shape: &SelectionShape::Cloud,
            shape_text_editing: false,
            cursor_px: Some(PhysicalPx { x: 760, y: 360 }),
            scale,
            display_corner_radius_pt: 0.0,
            safe_area_top_pt: 0.0,
            items: &[],
            selected_ids: &[],
            marquee_local: None,
            preview: &[],
            active_tool: Some(ActiveTool::Shape),
            can_undo: false,
            can_redo: false,
            arrow_style: ArrowStyle::Single,
            arrow_color_idx: 0,
            arrow_width_idx: Some(1),
            arrow_stroke_pt: 4.5,
            shape_kind_box: AnnotateShapeKind::Rect,
            shape_color_idx: 0,
            shape_width_idx: Some(1),
            shape_stroke_pt: 4.5,
            text_color_idx: 0,
            text_size_idx: Some(1),
            text_font_pt: 24.0,
            active_text_edit: None,
            active_text_preedit: None,
            editing_text_item_id: None,
            sticker_kind: StickerKind::Exclamation,
            sticker_color_idx: 0,
            sticker_pointer_mode: true,
            emoji_selected: "🔥",
            emoji_size_idx: Some(1),
            emoji_size_pt: 44.0,
            emoji_search_query: "",
            emoji_search_preedit: "",
            emoji_search_focused: false,
            emoji_picker_open: false,
            mosaic_mode: MosaicMode::Rect,
            mosaic_block_idx: Some(1),
            mosaic_block_pt: 10,
            mosaic_brush_radius_pt: 18.0,
            highlight_rounded: true,
            highlight_corner_radius_pt: 8.0,
            highlight_outline: false,
            highlight_dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
            loupe_drag_mode: LoupeDragMode::Lens,
            loupe_zoom_idx: Some(1),
            loupe_zoom: 2.2,
            loupe_radius_pt: 54.0,
            loupe_border_idx: Some(1),
            loupe_border_pt: 3.2,
            shape_filled: false,
            marker_color_idx: 0,
            marker_width_idx: Some(1),
            marker_width_pt: MARKER_WIDTHS[1],
            marker_text_snap: true,
            marker_hover_line: None,
            counter_next_number: 1,
            counter_color_idx: 1,
            counter_size_idx: Some(1),
            backdrop_style: BackdropStyle::None,
            backdrop_padding_pt: 36.0,
            backdrop_corner_radius_pt: 14.0,
            aspect_preset: AspectRatioPreset::Freeform,
            aspect_menu_open: false,
            aspect_editing_w: false,
            aspect_editing_h: false,
            aspect_width_input: "",
            aspect_height_input: "",
            external_names: &[],
            hovered_toolbar: Some(ToolbarHit::ShapeKind(3)),
            toolbar: &tb_shape,
        };
        render_overlay_frame(&mut buf, &cache, &cloud_state, &mut scratch);
        write_buf("cloud_stamp", &buf);

        let max_win_state = OverlayRenderState {
            locale: Locale::ZhCn,
            is_hovering: true,
            show_crosshair: false,
            show_magnifier: false,
            magnifier_focus: None,
            magnifier_zoom_idx: 1,
            show_tooltip: false,
            show_hover_settings_hint: false,
            show_shortcut_hud: false,
            snap_detect_mode: SnapDetectMode::Window,
            ax_trusted: true,
            captured_cursor_px: None,
            history_indicator: None,
            snapped_window: Some(PhysicalRect {
                x: 0,
                y: 74,
                w: 1400,
                h: 826,
            }),
            snapped_app_name: Some("Ghostty"),
            selection: None,
            selection_shape: &SelectionShape::Rect,
            shape_text_editing: false,
            cursor_px: Some(PhysicalPx { x: 700, y: 460 }),
            scale,
            display_corner_radius_pt: 22.0,
            safe_area_top_pt: 37.0,
            items: &[],
            selected_ids: &[],
            marquee_local: None,
            preview: &[],
            active_tool: None,
            can_undo: false,
            can_redo: false,
            arrow_style: ArrowStyle::Single,
            arrow_color_idx: 0,
            arrow_width_idx: Some(1),
            arrow_stroke_pt: 4.5,
            shape_kind_box: AnnotateShapeKind::Rect,
            shape_color_idx: 0,
            shape_width_idx: Some(1),
            shape_stroke_pt: 4.5,
            text_color_idx: 0,
            text_size_idx: Some(1),
            text_font_pt: 24.0,
            active_text_edit: None,
            active_text_preedit: None,
            editing_text_item_id: None,
            sticker_kind: StickerKind::Exclamation,
            sticker_color_idx: 0,
            sticker_pointer_mode: true,
            emoji_selected: "🔥",
            emoji_size_idx: Some(1),
            emoji_size_pt: 44.0,
            emoji_search_query: "",
            emoji_search_preedit: "",
            emoji_search_focused: false,
            emoji_picker_open: false,
            mosaic_mode: MosaicMode::Rect,
            mosaic_block_idx: Some(1),
            mosaic_block_pt: 10,
            mosaic_brush_radius_pt: 18.0,
            highlight_rounded: true,
            highlight_corner_radius_pt: 8.0,
            highlight_outline: false,
            highlight_dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
            loupe_drag_mode: LoupeDragMode::Lens,
            loupe_zoom_idx: Some(1),
            loupe_zoom: 2.2,
            loupe_radius_pt: 54.0,
            loupe_border_idx: Some(1),
            loupe_border_pt: 3.2,
            shape_filled: false,
            marker_color_idx: 0,
            marker_width_idx: Some(1),
            marker_width_pt: MARKER_WIDTHS[1],
            marker_text_snap: true,
            marker_hover_line: None,
            counter_next_number: 1,
            counter_color_idx: 1,
            counter_size_idx: Some(1),
            backdrop_style: BackdropStyle::None,
            backdrop_padding_pt: 36.0,
            backdrop_corner_radius_pt: 14.0,
            aspect_preset: AspectRatioPreset::Freeform,
            aspect_menu_open: false,
            aspect_editing_w: false,
            aspect_editing_h: false,
            aspect_width_input: "",
            aspect_height_input: "",
            external_names: &[],
            hovered_toolbar: None,
            toolbar: &ToolbarLayout::default(),
        };
        render_overlay_frame(&mut buf, &cache, &max_win_state, &mut scratch);
        write_buf("maximized", &buf);
    }

    #[test]
    fn snap_highlight_adapts_corners_by_display_shape() {
        let mbp_max = PhysicalRect {
            x: 0,
            y: 74,
            w: 3024,
            h: 1890,
        };
        let mbp_geom = compute_snap_highlight_geometry(3024, 1964, mbp_max, 2.0, 19.0, 22.0, false)
            .expect("mbp geom");
        // 透出区四边严格 1:1 齐平零内缩 (无暗条、点击选区零跳变); 描边在触屏左/右/底三边内缩 3pt (6px) 并采用同心圆角 max(22-3, 19)*2 = 38px
        assert_eq!(mbp_geom.x1, 0);
        assert_eq!(mbp_geom.y1, 74);
        assert_eq!(mbp_geom.x2, 3024);
        assert_eq!(mbp_geom.y2, 1964);
        assert_eq!(mbp_geom.corner_radii, [38, 38, 44, 44]);
        assert_eq!(
            (
                mbp_geom.stroke_x1,
                mbp_geom.stroke_y1,
                mbp_geom.stroke_x2,
                mbp_geom.stroke_y2
            ),
            (6, 74, 3018, 1958)
        );
        assert_eq!(mbp_geom.stroke_corner_radii, [38, 38, 38, 38]);

        // 16" MBP "更多空间" (4128x2694 @2x, display_corner_radius_pt=32pt): 同心描边圆角 (32-3)*2 = 58px, 58+6 = 64px 完整留在玻璃圆角内
        let mbp16_max = PhysicalRect {
            x: 0,
            y: 95,
            w: 4128,
            h: 2599,
        };
        let mbp16_geom =
            compute_snap_highlight_geometry(4128, 2694, mbp16_max, 2.0, 19.0, 32.0, false)
                .expect("mbp16 geom");
        assert_eq!(
            (mbp16_geom.x1, mbp16_geom.y1, mbp16_geom.x2, mbp16_geom.y2),
            (0, 95, 4128, 2694)
        );
        assert_eq!(
            (
                mbp16_geom.stroke_x1,
                mbp16_geom.stroke_y1,
                mbp16_geom.stroke_x2,
                mbp16_geom.stroke_y2
            ),
            (6, 95, 4122, 2688)
        );
        assert_eq!(mbp16_geom.stroke_corner_radii, [38, 38, 58, 58]);

        let ext_max = PhysicalRect {
            x: 0,
            y: 25,
            w: 1920,
            h: 1055,
        };
        let ext_geom = compute_snap_highlight_geometry(1920, 1080, ext_max, 1.0, 10.0, 0.0, false)
            .expect("ext geom");
        // 外接直角方屏透出区四边 0px 内缩; 描边触屏左/右/底边内缩 3px 以完整显示白边+外阴影, 底角为 0px 直角
        assert_eq!(ext_geom.x1, 0);
        assert_eq!(ext_geom.y1, 25);
        assert_eq!(ext_geom.x2, 1920);
        assert_eq!(ext_geom.y2, 1080);
        assert_eq!(ext_geom.corner_radii, [10, 10, 0, 0]);
        assert_eq!(
            (
                ext_geom.stroke_x1,
                ext_geom.stroke_y1,
                ext_geom.stroke_x2,
                ext_geom.stroke_y2
            ),
            (3, 25, 1917, 1077)
        );
        assert_eq!(ext_geom.stroke_corner_radii, [10, 10, 0, 0]);

        // UI 元素吸附 (Tab) 使用紧凑 4pt 圆角且透出与描边均零内缩
        let el_rect = PhysicalRect {
            x: 100,
            y: 200,
            w: 240,
            h: 64,
        };
        let el_geom = compute_snap_highlight_geometry(3024, 1964, el_rect, 2.0, 4.0, 22.0, true)
            .expect("element geom");
        assert_eq!(
            (el_geom.x1, el_geom.y1, el_geom.x2, el_geom.y2),
            (100, 200, 340, 264)
        );
        assert_eq!(el_geom.corner_radii, [8, 8, 8, 8]);
        assert_eq!(el_geom.stroke_corner_radii, [8, 8, 8, 8]);
    }

    #[test]
    fn hover_settings_pill_clears_rounded_display_bezel_and_border() {
        let rounded = compute_hover_settings_rect(Locale::ZhCn, 4128, 2694, 2.0, 32.0, true)
            .expect("rounded pill");
        let right_gap_rounded = 4128 - (rounded.x + rounded.w as i32);
        let bottom_gap_rounded = 2694 - (rounded.y + rounded.h as i32);
        // 32pt 圆角屏: margin_x = (32+8)*2 = 80px, margin_y = round((32*0.55+6)*2) = 47px, 彻底避开圆角玻璃与高亮白边
        assert_eq!(right_gap_rounded, 80);
        assert_eq!(bottom_gap_rounded, 47);

        let flat = compute_hover_settings_rect(Locale::ZhCn, 1920, 1080, 1.0, 0.0, true)
            .expect("flat pill");
        assert_eq!(1920 - (flat.x + flat.w as i32), 16);
        assert_eq!(1080 - (flat.y + flat.h as i32), 14);
    }

    #[test]
    fn emoji_picker_layout_exposes_search_categories_and_scroll_grid() {
        let sel = PhysicalRect {
            x: 320,
            y: 120,
            w: 800,
            h: 480,
        };
        let layout = ToolbarLayout::compute_with_extras(
            sel,
            1920,
            1080,
            2.0,
            Some(ActiveTool::Emoji),
            EnabledToolbarTools::default(),
            Locale::ZhCn,
            EmojiPickerLayoutParams {
                open: true,
                group_idx: 0,
                scroll_row: 1,
                query: "火",
                anchor_rect: None,
            },
            AspectBarParams::default(),
        );
        let ep = layout.emoji_picker.as_ref().expect("emoji picker layout");
        let pop = ep.popover_rect.expect("popover rect");
        assert!(pop.w > 200 && pop.h > 200);
        assert!(!ep.visible_emojis.is_empty());
        assert!(ep.visible_emojis.contains(&"🔥"));
        assert!(ep.boxes.iter().any(|b| b.hit == ToolbarHit::EmojiSearchBox));
        assert!(ep.boxes.iter().any(|b| b.hit == ToolbarHit::EmojiGroup(0)));
        let item_box = ep
            .boxes
            .iter()
            .find(|b| matches!(b.hit, ToolbarHit::EmojiPickerItem(0)))
            .expect("first emoji grid item");
        let pt = PhysicalPx {
            x: item_box.rect.x + 4,
            y: item_box.rect.y + 4,
        };
        assert_eq!(layout.hit_test(pt), Some(ToolbarHit::EmojiPickerItem(0)));
        assert_eq!(
            layout.hit_test_box(pt).map(|b| b.hit),
            Some(ToolbarHit::EmojiPickerItem(0))
        );
        let group_box = ep
            .boxes
            .iter()
            .find(|b| matches!(b.hit, ToolbarHit::EmojiGroup(2)))
            .expect("third emoji group");
        assert_eq!(
            layout
                .hit_test_box(PhysicalPx {
                    x: group_box.rect.x + 2,
                    y: group_box.rect.y + 2,
                })
                .map(|b| b.hit),
            Some(ToolbarHit::EmojiGroup(2))
        );
        // 弹窗边缘空白区命中 PanelBackground, 不穿透到底层画布
        assert_eq!(
            layout
                .hit_test_box(PhysicalPx {
                    x: pop.x + 2,
                    y: pop.y + 2,
                })
                .map(|b| b.hit),
            Some(ToolbarHit::PanelBackground)
        );

        // 打开 Emoji 选择器时, 悬停表情格或主工具栏按钮的 Tooltip 均不得覆盖弹窗本体
        let base_state = OverlayRenderState {
            locale: Locale::ZhCn,
            is_hovering: false,
            show_crosshair: false,
            show_magnifier: false,
            magnifier_focus: None,
            magnifier_zoom_idx: 0,
            show_tooltip: true,
            show_hover_settings_hint: false,
            show_shortcut_hud: false,
            snap_detect_mode: SnapDetectMode::Window,
            ax_trusted: true,
            captured_cursor_px: None,
            history_indicator: None,
            snapped_window: None,
            snapped_app_name: None,
            selection: Some(sel),
            selection_shape: &SelectionShape::Rect,
            shape_text_editing: false,
            cursor_px: None,
            scale: 2.0,
            display_corner_radius_pt: 0.0,
            safe_area_top_pt: 0.0,
            items: &[],
            selected_ids: &[],
            marquee_local: None,
            preview: &[],
            active_tool: Some(ActiveTool::Emoji),
            can_undo: false,
            can_redo: false,
            arrow_style: ArrowStyle::Single,
            arrow_color_idx: 0,
            arrow_width_idx: Some(1),
            arrow_stroke_pt: ARROW_WIDTHS[1],
            shape_kind_box: AnnotateShapeKind::Rect,
            shape_color_idx: 0,
            shape_width_idx: Some(1),
            shape_stroke_pt: ARROW_WIDTHS[1],
            text_color_idx: 0,
            text_size_idx: Some(1),
            text_font_pt: 24.0,
            active_text_edit: None,
            active_text_preedit: None,
            editing_text_item_id: None,
            sticker_kind: StickerKind::Exclamation,
            sticker_color_idx: 0,
            sticker_pointer_mode: true,
            emoji_selected: "🔥",
            emoji_size_idx: Some(1),
            emoji_size_pt: EMOJI_SIZES[1],
            emoji_search_query: "火",
            emoji_search_preedit: "",
            emoji_search_focused: false,
            emoji_picker_open: true,
            mosaic_mode: MosaicMode::Rect,
            mosaic_block_idx: Some(1),
            mosaic_block_pt: MOSAIC_BLOCK_SIZES[1],
            mosaic_brush_radius_pt: 12.0,
            highlight_rounded: true,
            highlight_corner_radius_pt: 12.0,
            highlight_outline: false,
            highlight_dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
            loupe_drag_mode: LoupeDragMode::Lens,
            loupe_zoom_idx: Some(1),
            loupe_zoom: LOUPE_ZOOMS[1],
            loupe_radius_pt: 90.0,
            loupe_border_idx: Some(1),
            loupe_border_pt: LOUPE_BORDER_WIDTHS[1],
            shape_filled: false,
            marker_color_idx: 0,
            marker_width_idx: Some(1),
            marker_width_pt: MARKER_WIDTHS[1],
            marker_text_snap: true,
            marker_hover_line: None,
            counter_next_number: 1,
            counter_color_idx: 0,
            counter_size_idx: Some(1),
            backdrop_style: BackdropStyle::None,
            backdrop_padding_pt: 24.0,
            backdrop_corner_radius_pt: 12.0,
            aspect_preset: AspectRatioPreset::Freeform,
            aspect_width_input: "",
            aspect_height_input: "",
            aspect_editing_w: false,
            aspect_editing_h: false,
            aspect_menu_open: false,
            toolbar: &layout,
            hovered_toolbar: Some(ToolbarHit::EmojiPickerItem(0)),
            external_names: &[],
        };
        let overlaps = |a: PhysicalRect, b: PhysicalRect| {
            a.x < b.x + i32::try_from(b.w).unwrap_or(0)
                && a.x + i32::try_from(a.w).unwrap_or(0) > b.x
                && a.y < b.y + i32::try_from(b.h).unwrap_or(0)
                && a.y + i32::try_from(a.h).unwrap_or(0) > b.y
        };
        let (tt_item, _) =
            compute_tooltip_layout(&base_state, 1920, 1080, 2.0).expect("emoji tooltip");
        assert!(
            !overlaps(tt_item, pop),
            "emoji item tooltip {tt_item:?} must not occlude popover {pop:?}"
        );

        let mut btn_state = base_state;
        btn_state.hovered_toolbar = Some(ToolbarHit::Button(ToolbarButton::Loupe));
        let (tt_btn, _) =
            compute_tooltip_layout(&btn_state, 1920, 1080, 2.0).expect("toolbar tooltip");
        assert!(
            !overlaps(tt_btn, pop),
            "toolbar tooltip {tt_btn:?} must not occlude popover {pop:?}"
        );
    }

    #[test]
    fn element_variant_bar_covers_all_variant_bearing_primitives_and_avoids_toolbar() {
        let sel = PhysicalRect {
            x: 120,
            y: 120,
            w: 900,
            h: 600,
        };
        let main_tb = PhysicalRect {
            x: 200,
            y: 740,
            w: 600,
            h: 48,
        };
        let cases: Vec<(DrawPrimitive, usize)> = vec![
            (
                DrawPrimitive::Arrow {
                    start: CanvasLocalPt { x: 100.0, y: 120.0 },
                    end: CanvasLocalPt { x: 240.0, y: 220.0 },
                    color: ARROW_PALETTE[0],
                    stroke_px: 8.0,
                    style: ArrowStyle::Single,
                },
                3,
            ),
            (
                DrawPrimitive::ShapeAnnotate {
                    kind: AnnotateShapeKind::Rect,
                    x: 80.0,
                    y: 80.0,
                    w: 160.0,
                    h: 100.0,
                    color: ARROW_PALETTE[0],
                    stroke_px: 6.0,
                    filled: false,
                },
                4,
            ),
            (
                DrawPrimitive::CalloutSticker {
                    center: CanvasLocalPt { x: 200.0, y: 200.0 },
                    size_px: 64.0,
                    kind: StickerKind::Exclamation,
                    color: ARROW_PALETTE[0],
                    pointer_angle: Some(-0.7),
                },
                5,
            ),
            (
                DrawPrimitive::SpotlightHighlight {
                    x: 100.0,
                    y: 100.0,
                    w: 240.0,
                    h: 140.0,
                    corner_radius_px: 12.0,
                    dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
                    show_outline: false,
                },
                9,
            ),
            (
                DrawPrimitive::MagnifierLoupe {
                    center: CanvasLocalPt { x: 240.0, y: 240.0 },
                    sample_center: CanvasLocalPt { x: 240.0, y: 240.0 },
                    radius_px: 90.0,
                    zoom: 2.0,
                    border_px: 4.0,
                },
                2 + LOUPE_ZOOMS.len(),
            ),
            (
                DrawPrimitive::PixelateRect {
                    x: 80.0,
                    y: 80.0,
                    w: 140.0,
                    h: 80.0,
                    block_px: 28,
                },
                MOSAIC_BLOCK_SIZES.len(),
            ),
            (
                DrawPrimitive::StepCounter {
                    center: CanvasLocalPt { x: 180.0, y: 180.0 },
                    radius_px: 28.0,
                    number: 4,
                    color: ARROW_PALETTE[1],
                },
                3,
            ),
            (
                DrawPrimitive::EmojiSticker {
                    center: CanvasLocalPt { x: 220.0, y: 200.0 },
                    size_px: 64.0,
                    emoji: "🔥".to_string(),
                },
                1,
            ),
        ];

        for (prim, expected_items) in cases {
            let vb = compute_element_variant_bar(
                &prim,
                sel,
                1920,
                1080,
                2.0,
                LoupeDragMode::Lens,
                &[main_tb],
            )
            .expect("variant bar should exist");
            assert_eq!(vb.items.len(), expected_items);
            assert!(vb.bar_rect.w > 40 && vb.bar_rect.h > 24);
            // 至少有一个命中测试可精准落回 Variant 按钮
            let first = &vb.items[0].0;
            let mut tl = ToolbarLayout {
                variant_bar: Some(vb.clone()),
                ..ToolbarLayout::default()
            };
            assert_eq!(
                tl.hit_test(PhysicalPx {
                    x: first.rect.x + 2,
                    y: first.rect.y + 2,
                }),
                Some(first.hit)
            );
            tl.variant_bar = None;
        }

        // 无结构衍生态的纯文字标注不展示多余衍生浮条
        let text_prim = DrawPrimitive::TextSticker {
            pos: CanvasLocalPt { x: 100.0, y: 100.0 },
            text: "Hi".to_string(),
            color: ARROW_PALETTE[0],
            font_px: 28.0,
        };
        assert!(
            compute_element_variant_bar(
                &text_prim,
                sel,
                1920,
                1080,
                2.0,
                LoupeDragMode::Lens,
                &[main_tb],
            )
            .is_none()
        );
    }

    #[test]
    fn editing_text_item_id_hides_stale_history_text_when_backspaced() {
        let (w, h) = (320_u32, 200_u32);
        let bg = pack_rgb(30, 34, 42);
        let cache = MonitorCanvasCache::from_argb_u32(w, h, vec![bg; (w * h) as usize]);
        let sel = PhysicalRect {
            x: 20,
            y: 20,
            w: 280,
            h: 160,
        };
        let shape_rect = SelectionShape::Rect;
        let empty_tb = ToolbarLayout::default();
        let old_item = AnnotationItem {
            id: 42,
            tool_id: "builtin.text",
            primitive: DrawPrimitive::TextSticker {
                pos: CanvasLocalPt { x: 24.0, y: 24.0 },
                text: "HELLO".to_string(),
                color: [255, 59, 48, 255],
                font_px: 32.0,
            },
        };
        let mut base_state = OverlayRenderState {
            locale: Locale::ZhCn,
            is_hovering: false,
            show_crosshair: false,
            show_magnifier: false,
            magnifier_focus: None,
            magnifier_zoom_idx: 1,
            show_tooltip: false,
            show_hover_settings_hint: false,
            show_shortcut_hud: false,
            snap_detect_mode: SnapDetectMode::Window,
            ax_trusted: false,
            captured_cursor_px: None,
            history_indicator: None,
            snapped_window: None,
            snapped_app_name: None,
            selection: Some(sel),
            selection_shape: &shape_rect,
            shape_text_editing: false,
            cursor_px: None,
            scale: 1.0,
            display_corner_radius_pt: 0.0,
            safe_area_top_pt: 0.0,
            items: std::slice::from_ref(&old_item),
            selected_ids: &[42],
            marquee_local: None,
            preview: &[],
            active_tool: Some(ActiveTool::Text),
            can_undo: true,
            can_redo: false,
            arrow_style: ArrowStyle::Single,
            arrow_color_idx: 0,
            arrow_width_idx: Some(1),
            arrow_stroke_pt: ARROW_WIDTHS[1],
            shape_kind_box: AnnotateShapeKind::Rect,
            shape_color_idx: 0,
            shape_width_idx: Some(1),
            shape_stroke_pt: ARROW_WIDTHS[1],
            text_color_idx: 0,
            text_size_idx: Some(1),
            text_font_pt: 32.0,
            active_text_edit: Some((
                CanvasLocalPt { x: 24.0, y: 24.0 },
                "H",
                [255, 59, 48, 255],
                32.0,
                1,
            )),
            active_text_preedit: None,
            editing_text_item_id: Some(42),
            sticker_kind: StickerKind::Exclamation,
            sticker_color_idx: 0,
            sticker_pointer_mode: true,
            emoji_selected: "🔥",
            emoji_size_idx: Some(1),
            emoji_size_pt: EMOJI_SIZES[1],
            emoji_search_query: "",
            emoji_search_preedit: "",
            emoji_search_focused: false,
            emoji_picker_open: false,
            mosaic_mode: MosaicMode::Rect,
            mosaic_block_idx: Some(1),
            mosaic_block_pt: MOSAIC_BLOCK_SIZES[1],
            mosaic_brush_radius_pt: 12.0,
            highlight_rounded: true,
            highlight_corner_radius_pt: 8.0,
            highlight_outline: false,
            highlight_dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
            loupe_drag_mode: LoupeDragMode::Lens,
            loupe_zoom_idx: Some(1),
            loupe_zoom: LOUPE_ZOOMS[1],
            loupe_radius_pt: 60.0,
            loupe_border_idx: Some(1),
            loupe_border_pt: LOUPE_BORDER_WIDTHS[1],
            shape_filled: false,
            marker_color_idx: 0,
            marker_width_idx: Some(1),
            marker_width_pt: MARKER_WIDTHS[1],
            marker_text_snap: true,
            marker_hover_line: None,
            counter_next_number: 1,
            counter_color_idx: 0,
            counter_size_idx: Some(1),
            backdrop_style: BackdropStyle::None,
            backdrop_padding_pt: 36.0,
            backdrop_corner_radius_pt: 14.0,
            aspect_preset: AspectRatioPreset::Freeform,
            aspect_width_input: "",
            aspect_height_input: "",
            aspect_editing_w: false,
            aspect_editing_h: false,
            aspect_menu_open: false,
            toolbar: &empty_tb,
            hovered_toolbar: None,
            external_names: &[],
        };
        let mut buf_editing_empty = vec![0_u32; (w * h) as usize];
        let mut scratch = OverlayScratch::default();
        render_overlay_frame(&mut buf_editing_empty, &cache, &base_state, &mut scratch);

        base_state.editing_text_item_id = None;
        let mut buf_with_stale_item = vec![0_u32; (w * h) as usize];
        render_overlay_frame(&mut buf_with_stale_item, &cache, &base_state, &mut scratch);

        // 检查 "HELLO" 所在右半区 (x: 80..180, y: 44..76): 隐藏旧文字时不得残留红色墨迹像素
        let count_red_pixels = |buf: &[u32]| -> usize {
            let mut n = 0usize;
            for y in 44..76 {
                for x in 80..180 {
                    let px = buf[(y * w + x) as usize];
                    let r = (px >> 16) & 0xff;
                    let g = (px >> 8) & 0xff;
                    if r > 180 && g < 110 {
                        n += 1;
                    }
                }
            }
            n
        };
        assert!(
            count_red_pixels(&buf_with_stale_item) > 20,
            "expected stale HELLO red pixels when editing_text_item_id is None"
        );
        assert_eq!(
            count_red_pixels(&buf_editing_empty),
            0,
            "editing_text_item_id must suppress stale history text so backspacing is immediately visible"
        );
    }

    #[test]
    fn sub_toolbars_use_compact_uniform_icon_pills() {
        let sel = PhysicalRect {
            x: 200,
            y: 100,
            w: 800,
            h: 480,
        };
        let layout = ToolbarLayout::compute(
            sel,
            1920,
            1080,
            1.0,
            Some(ActiveTool::Arrow),
            EnabledToolbarTools::default(),
            Locale::ZhCn,
        );
        let arrow_pills: Vec<u32> = layout
            .boxes
            .iter()
            .filter_map(|b| match b.hit {
                ToolbarHit::ArrowStyleKind(_) => Some(b.rect.w),
                _ => None,
            })
            .collect();
        assert_eq!(arrow_pills, vec![26, 26, 26]);

        let hl_layout = ToolbarLayout::compute(
            sel,
            1920,
            1080,
            1.0,
            Some(ActiveTool::Highlight),
            EnabledToolbarTools::default(),
            Locale::ZhCn,
        );
        assert!(
            hl_layout
                .boxes
                .iter()
                .any(|b| b.hit == ToolbarHit::HighlightRadiusSlider && b.rect.w >= 70)
        );
    }

    #[test]
    fn incremental_overlay_render_matches_full_frame_bit_exact_across_hover_drag_and_toolbar() {
        let (w, h) = (640_u32, 400_u32);
        let mut orig = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                orig.push(pack_rgb(
                    ((x * 3) & 0xff) as u8,
                    ((y * 5) & 0xff) as u8,
                    (((x ^ y) * 7) & 0xff) as u8,
                ));
            }
        }
        let cache = MonitorCanvasCache::from_argb_u32(w, h, orig);
        let mut inc_buf = vec![0_u32; (w * h) as usize];
        let mut inc_scratch = OverlayScratch::default();
        let empty_tb = ToolbarLayout::default();
        let shape_rect = SelectionShape::Rect;

        fn make_state<'a>(
            is_hovering: bool,
            snapped: Option<PhysicalRect>,
            sel: Option<PhysicalRect>,
            cursor: PhysicalPx,
            shape_rect: &'a SelectionShape,
            tb: &'a ToolbarLayout,
        ) -> OverlayRenderState<'a> {
            OverlayRenderState {
                locale: Locale::En,
                is_hovering,
                show_crosshair: is_hovering,
                show_magnifier: is_hovering,
                magnifier_focus: None,
                magnifier_zoom_idx: 1,
                show_tooltip: false,
                show_hover_settings_hint: false,
                show_shortcut_hud: false,
                snap_detect_mode: SnapDetectMode::Window,
                ax_trusted: false,
                captured_cursor_px: None,
                history_indicator: None,
                snapped_window: snapped,
                snapped_app_name: snapped.map(|_| "Finder"),
                selection: sel,
                selection_shape: shape_rect,
                shape_text_editing: false,
                cursor_px: Some(cursor),
                scale: 1.0,
                display_corner_radius_pt: 22.0,
                safe_area_top_pt: 0.0,
                items: &[],
                selected_ids: &[],
                marquee_local: None,
                preview: &[],
                active_tool: None,
                can_undo: false,
                can_redo: false,
                arrow_style: ArrowStyle::Single,
                arrow_color_idx: 0,
                arrow_width_idx: Some(1),
                arrow_stroke_pt: ARROW_WIDTHS[1],
                shape_kind_box: AnnotateShapeKind::Rect,
                shape_color_idx: 0,
                shape_width_idx: Some(1),
                shape_stroke_pt: ARROW_WIDTHS[1],
                text_color_idx: 0,
                text_size_idx: Some(1),
                text_font_pt: TEXT_FONT_SIZES[1],
                active_text_edit: None,
                active_text_preedit: None,
                editing_text_item_id: None,
                sticker_kind: StickerKind::Exclamation,
                sticker_color_idx: 0,
                sticker_pointer_mode: true,
                emoji_selected: "🔥",
                emoji_size_idx: Some(1),
                emoji_size_pt: EMOJI_SIZES[1],
                emoji_search_query: "",
                emoji_search_preedit: "",
                emoji_search_focused: false,
                emoji_picker_open: false,
                mosaic_mode: MosaicMode::Rect,
                mosaic_block_idx: Some(1),
                mosaic_block_pt: MOSAIC_BLOCK_SIZES[1],
                mosaic_brush_radius_pt: 12.0,
                highlight_rounded: true,
                highlight_corner_radius_pt: 8.0,
                highlight_outline: false,
                highlight_dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
                loupe_drag_mode: LoupeDragMode::Lens,
                loupe_zoom_idx: Some(1),
                loupe_zoom: LOUPE_ZOOMS[1],
                loupe_radius_pt: 60.0,
                loupe_border_idx: Some(1),
                loupe_border_pt: LOUPE_BORDER_WIDTHS[1],
                shape_filled: false,
                marker_color_idx: 0,
                marker_width_idx: Some(1),
                marker_width_pt: MARKER_WIDTHS[1],
                marker_text_snap: true,
                marker_hover_line: None,
                counter_next_number: 1,
                counter_color_idx: 0,
                counter_size_idx: Some(1),
                backdrop_style: BackdropStyle::None,
                backdrop_padding_pt: 36.0,
                backdrop_corner_radius_pt: 14.0,
                aspect_preset: AspectRatioPreset::Freeform,
                aspect_menu_open: false,
                aspect_editing_w: false,
                aspect_editing_h: false,
                aspect_width_input: "",
                aspect_height_input: "",
                external_names: &[],
                hovered_toolbar: None,
                toolbar: tb,
            }
        }

        let sel1 = PhysicalRect {
            x: 80,
            y: 60,
            w: 220,
            h: 150,
        };
        let sel2 = PhysicalRect {
            x: 110,
            y: 75,
            w: 260,
            h: 170,
        };
        let tb1 = ToolbarLayout::compute(
            sel1,
            w,
            h,
            1.0,
            None,
            EnabledToolbarTools::default(),
            Locale::En,
        );
        let tb2 = ToolbarLayout::compute(
            sel2,
            w,
            h,
            1.0,
            None,
            EnabledToolbarTools::default(),
            Locale::En,
        );

        let frames = [
            (
                true,
                Some(PhysicalRect {
                    x: 40,
                    y: 40,
                    w: 300,
                    h: 220,
                }),
                None,
                PhysicalPx { x: 120, y: 110 },
                &empty_tb,
            ),
            // Move cursor inside SAME snapped window (fast incremental hover path)
            (
                true,
                Some(PhysicalRect {
                    x: 40,
                    y: 40,
                    w: 300,
                    h: 220,
                }),
                None,
                PhysicalPx { x: 200, y: 180 },
                &empty_tb,
            ),
            // Snap to a DIFFERENT window
            (
                true,
                Some(PhysicalRect {
                    x: 200,
                    y: 100,
                    w: 280,
                    h: 200,
                }),
                None,
                PhysicalPx { x: 310, y: 190 },
                &empty_tb,
            ),
            // Selection with toolbar
            (false, None, Some(sel1), PhysicalPx { x: 150, y: 130 }, &tb1),
            // Drag/resize selection
            (false, None, Some(sel2), PhysicalPx { x: 370, y: 245 }, &tb2),
            // Back to hovering
            (true, None, None, PhysicalPx { x: 500, y: 50 }, &empty_tb),
        ];

        for (step, &(is_hov, snap, sel, cur, tb)) in frames.iter().enumerate() {
            let st = make_state(is_hov, snap, sel, cur, &shape_rect, tb);
            render_overlay_frame(&mut inc_buf, &cache, &st, &mut inc_scratch);

            let mut fresh_buf = vec![0_u32; (w * h) as usize];
            let mut fresh_scratch = OverlayScratch::default();
            render_overlay_frame(&mut fresh_buf, &cache, &st, &mut fresh_scratch);
            if let Some((idx, (&inc_px, &fresh_px))) = inc_buf
                .iter()
                .zip(fresh_buf.iter())
                .enumerate()
                .find(|(_, (a, b))| a != b)
            {
                let px_x = idx % (w as usize);
                let px_y = idx / (w as usize);
                let diff_count = inc_buf
                    .iter()
                    .zip(fresh_buf.iter())
                    .filter(|(a, b)| a != b)
                    .count();
                panic!(
                    "incremental frame {step} drifted from full-frame render: {diff_count} differing pixels, first at ({px_x}, {px_y}): inc={inc_px:#010x} vs fresh={fresh_px:#010x}"
                );
            }
        }
    }

    #[test]
    fn frosted_backdrop_cache_hits_bit_exact_and_invalidates_on_bg_change() {
        let (w, h) = (160_u32, 120_u32);
        let mut base = vec![0_u32; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                base[(y * w + x) as usize] = pack_rgb((x * 2) as u8, (y * 2) as u8, 120);
            }
        }
        let rect = PhysicalRect {
            x: 20,
            y: 20,
            w: 100,
            h: 48,
        };
        let mut scratch = OverlayScratch {
            active_cache_ptr: 0x1234,
            ..Default::default()
        };

        let mut buf1 = base.clone();
        apply_frosted_backdrop(
            &mut buf1,
            w,
            h,
            rect,
            10.0,
            6,
            [30, 30, 34, 206],
            &mut scratch,
        );
        assert_eq!(scratch.frosted_cache.hits, 0);

        // Identical underlying background -> bit-exact cache hit
        let mut buf2 = base.clone();
        apply_frosted_backdrop(
            &mut buf2,
            w,
            h,
            rect,
            10.0,
            6,
            [30, 30, 34, 206],
            &mut scratch,
        );
        assert_eq!(scratch.frosted_cache.hits, 1);
        assert_eq!(buf1, buf2);

        // Mutate underlying background -> cache miss & recompute
        let mut altered = base;
        altered[(30 * w + 40) as usize] = pack_rgb(255, 0, 0);
        let mut buf3 = altered.clone();
        apply_frosted_backdrop(
            &mut buf3,
            w,
            h,
            rect,
            10.0,
            6,
            [30, 30, 34, 206],
            &mut scratch,
        );
        assert_eq!(scratch.frosted_cache.hits, 1);
        let mut fresh_scratch = OverlayScratch::default();
        let mut buf3_ref = altered;
        apply_frosted_backdrop(
            &mut buf3_ref,
            w,
            h,
            rect,
            10.0,
            6,
            [30, 30, 34, 206],
            &mut fresh_scratch,
        );
        assert_eq!(buf3, buf3_ref);
    }

    #[test]
    fn aspect_plugin_is_collapsed_by_default_and_expands_on_click() {
        let sel = PhysicalRect {
            x: 320,
            y: 120,
            w: 800,
            h: 480,
        };
        let collapsed = ToolbarLayout::compute_with_extras(
            sel,
            1920,
            1080,
            2.0,
            None,
            EnabledToolbarTools::default(),
            Locale::ZhCn,
            EmojiPickerLayoutParams::default(),
            AspectBarParams::default(),
        );
        assert!(
            collapsed
                .boxes
                .iter()
                .any(|b| b.hit == ToolbarHit::Button(ToolbarButton::Aspect)),
            "enabled aspect plugin should expose a main toolbar toggle button"
        );
        assert!(
            collapsed.aspect_bar_rect.is_none(),
            "aspect controls should remain collapsed until the Aspect button is clicked"
        );

        let expanded = ToolbarLayout::compute_with_extras(
            sel,
            1920,
            1080,
            2.0,
            Some(ActiveTool::Aspect),
            EnabledToolbarTools::default(),
            Locale::ZhCn,
            EmojiPickerLayoutParams::default(),
            AspectBarParams { menu_open: true },
        );
        let ab = expanded
            .aspect_bar_rect
            .expect("aspect bar should expand when ActiveTool::Aspect is active");
        let main = expanded.main_rect.expect("main toolbar");
        assert!(
            ab.y >= main.y + main.h as i32 || ab.y + ab.h as i32 <= main.y,
            "aspect bar should sit in the secondary sub-toolbar slot rather than beside main bar"
        );
        assert!(
            expanded
                .boxes
                .iter()
                .any(|b| b.hit == ToolbarHit::AspectWidthField)
        );
        assert!(
            expanded
                .boxes
                .iter()
                .any(|b| b.hit == ToolbarHit::AspectDropdownToggle)
        );
        assert!(expanded.aspect_menu_rect.is_some());
    }

    #[test]
    fn emoji_picker_with_anchor_rect_opens_near_element_without_switching_tool() {
        let sel = PhysicalRect {
            x: 200,
            y: 120,
            w: 1400,
            h: 820,
        };
        let variant_pill = PhysicalRect {
            x: 520,
            y: 720,
            w: 96,
            h: 64,
        };
        let layout = ToolbarLayout::compute_with_extras(
            sel,
            2560,
            1440,
            2.0,
            Some(ActiveTool::Arrow),
            EnabledToolbarTools::default(),
            Locale::ZhCn,
            EmojiPickerLayoutParams {
                open: true,
                group_idx: 0,
                scroll_row: 0,
                query: "",
                anchor_rect: Some(variant_pill),
            },
            AspectBarParams::default(),
        );
        let ep = layout
            .emoji_picker
            .as_ref()
            .expect("anchored emoji picker should open even when ActiveTool::Emoji is inactive");
        let pop = ep.popover_rect.expect("popover rect");
        let main = layout.main_rect.expect("main toolbar");
        let dist_to_anchor = ((pop.y + pop.h as i32) - variant_pill.y).abs();
        let dist_to_main = (main.y - (pop.y + pop.h as i32)).abs();
        assert!(
            dist_to_anchor < dist_to_main,
            "popover {pop:?} should anchor near variant pill {variant_pill:?}, not bottom toolbar {main:?}"
        );
    }
}
