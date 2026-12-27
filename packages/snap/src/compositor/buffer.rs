use super::*;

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

pub(super) const EXPORT_MMAP_THRESHOLD_BYTES: usize = 4 * 1024 * 1024;

pub(super) enum ScratchBytes {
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
    pub(super) fn ensure_len(&mut self, need: usize) {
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
    pub(super) fn as_mut_slice(&mut self) -> &mut [u8] {
        match self {
            #[cfg(target_os = "macos")]
            Self::Mmap(m) => m,
            Self::Vec(v) => v.as_mut_slice(),
        }
    }

    /// 导出链路大缓冲 (>= 4 MiB) 优先使用匿名 `mmap` 克隆, Drop 即 100% 归还内核, 避免 `_warm` 驻留 `xzone` `Malloc Large`.
    pub(super) fn from_slice_for_export(src: &[u8]) -> Self {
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

pub(super) enum ScratchU32 {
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
    pub(super) fn ensure_len(&mut self, need: usize) {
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
    pub(super) fn as_slice(&self) -> &[u32] {
        match self {
            #[cfg(target_os = "macos")]
            Self::Mmap(m) => m,
            Self::Vec(v) => v.as_slice(),
        }
    }

    #[inline]
    pub(super) fn as_mut_slice(&mut self) -> &mut [u32] {
        match self {
            #[cfg(target_os = "macos")]
            Self::Mmap(m) => m.as_mut_slice(),
            Self::Vec(v) => v.as_mut_slice(),
        }
    }
}

pub(super) const FROSTED_CACHE_SLOTS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FrostedCacheKey {
    pub(super) cache_ptr: usize,
    pub(super) rect: PhysicalRect,
    pub(super) rad_bits: u32,
    pub(super) blur_radius: i32,
    pub(super) tint: [u8; 4],
    pub(super) bg_fingerprint: u64,
}

pub(super) struct FrostedCacheEntry {
    pub(super) key: FrostedCacheKey,
    pub(super) pixels: ScratchU32,
    pub(super) len: usize,
    pub(super) stamp: u64,
}

#[derive(Default)]
pub(super) struct FrostedBackdropCache {
    pub(super) entries: Vec<FrostedCacheEntry>,
    pub(super) stamp: u64,
    #[cfg(test)]
    pub(super) hits: u64,
}

impl FrostedBackdropCache {
    pub(super) fn lookup(&mut self, key: FrostedCacheKey) -> Option<&[u32]> {
        self.stamp = self.stamp.saturating_add(1);
        let stamp = self.stamp;
        let idx = self.entries.iter().position(|e| e.key == key)?;
        self.entries[idx].stamp = stamp;
        #[cfg(test)]
        {
            self.hits += 1;
        }
        let entry = &self.entries[idx];
        Some(&entry.pixels.as_slice()[..entry.len])
    }

    pub(super) fn insert(&mut self, key: FrostedCacheKey, pixels: ScratchU32, len: usize) {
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
            slot.len = len;
            slot.stamp = stamp;
            return;
        }
        if self.entries.len() < FROSTED_CACHE_SLOTS {
            self.entries.push(FrostedCacheEntry {
                key,
                pixels,
                len,
                stamp,
            });
        } else if let Some((oldest_idx, _)) =
            self.entries.iter().enumerate().min_by_key(|(_, e)| e.stamp)
        {
            self.entries[oldest_idx] = FrostedCacheEntry {
                key,
                pixels,
                len,
                stamp,
            };
        }
    }
}

pub(super) struct BufBaseState {
    pub(super) buf_ptr: usize,
    pub(super) cache_ptr: usize,
    pub(super) mon_w: u32,
    pub(super) mon_h: u32,
    pub(super) reveal_rect: Option<PhysicalRect>,
    pub(super) had_live_preview: bool,
    pub(super) had_nonrect_mask: bool,
    pub(super) had_selection_effects: bool,
    pub(super) overlay_rects: Vec<PhysicalRect>,
    pub(super) sentinel: [u32; 8],
}

#[inline]
pub(super) fn sample_buf_sentinel(buf: &[u32], mon_w: u32, mon_h: u32) -> [u32; 8] {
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
pub(super) fn expand_rect_clamped(
    r: PhysicalRect,
    pad: i32,
    mon_w: u32,
    mon_h: u32,
) -> PhysicalRect {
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
pub(super) fn push_rect_diff(out: &mut Vec<PhysicalRect>, a: PhysicalRect, b: PhysicalRect) {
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
pub(super) fn push_rect_border_strips(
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
    pub(super) blur_temp: ScratchU32,
    pub(super) blur_col_sums: Vec<[u32; 3]>,
    pub(super) blur_rgba: ScratchBytes,
    pub(super) pixmap_buf: ScratchBytes,
    pub(super) loupe_src: ScratchU32,
    pub(super) backdrop_fg: ScratchU32,
    pub(super) cached_shape_mask: Option<ShapeMask>,
    pub(super) frosted_cache: FrostedBackdropCache,
    pub(super) active_cache_ptr: usize,
    pub(super) live_alpha_mode: bool,
    pub(super) cur_overlay_rects: Vec<PhysicalRect>,
    pub(super) last_dirty_batch: crate::render::DirtyRectBatch,
    pub(super) buf_states: Vec<BufBaseState>,
}

impl OverlayScratch {
    #[inline]
    #[must_use]
    pub fn last_dirty_batch(&self) -> crate::render::DirtyRectBatch {
        self.last_dirty_batch
    }

    #[inline]
    pub(super) fn record_overlay_rect(&mut self, rect: PhysicalRect) {
        if rect.w > 0 && rect.h > 0 {
            self.cur_overlay_rects.push(rect);
        }
    }

    pub(super) fn get_shape_mask(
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

    pub(super) fn render_subrect(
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
            self.live_alpha_mode,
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

    /// 构造零像素占用的实时透视占位缓存 (未点击锁帧前零 4K 缓冲分配, 画面由底层 WindowServer 实时透传).
    #[must_use]
    pub fn empty_live(width_px: u32, height_px: u32) -> Self {
        Self {
            width_px,
            height_px,
            orig_argb: Arc::new(PixelU32Buffer::zeroed(0)),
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
