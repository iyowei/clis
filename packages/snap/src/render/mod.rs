pub mod emoji;
#[cfg(target_os = "macos")]
pub mod metal;
pub mod parallel;
pub mod sketch;
pub mod softbuf;

use std::sync::Arc;

use winit::window::Window;

use crate::coords::PhysicalRect;

/// 单帧允许追踪并分块上传至 Metal 纹理的最大脏矩形数 (零堆分配).
pub const MAX_DIRTY_RECTS: usize = 24;

/// 固定容量脏矩形批次 (供悬停态十字准星/放大镜与大选区拖拽实现多矩形局部 `replaceRegion` 上传).
#[derive(Debug, Clone, Copy)]
pub struct DirtyRectBatch {
    pub rects: [PhysicalRect; MAX_DIRTY_RECTS],
    pub len: u8,
    pub full: bool,
}

impl Default for DirtyRectBatch {
    fn default() -> Self {
        Self::empty()
    }
}

impl DirtyRectBatch {
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            rects: [PhysicalRect {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            }; MAX_DIRTY_RECTS],
            len: 0,
            full: false,
        }
    }

    #[must_use]
    pub const fn full() -> Self {
        let mut b = Self::empty();
        b.full = true;
        b
    }

    #[must_use]
    pub fn as_slice(&self) -> &[PhysicalRect] {
        &self.rects[..(self.len as usize).min(MAX_DIRTY_RECTS)]
    }

    /// 并入一个矩形; 仅当并集膨胀 `<= 4096 px` 时合并, 避免将十字准星水平/垂直细条合并成全屏.
    /// 若超出容量上限则返回 `false` 并置 `self.full = true`.
    pub fn push_coalesced(&mut self, rect: PhysicalRect, bounds_w: u32, bounds_h: u32) -> bool {
        if self.full {
            return false;
        }
        let clamped = rect.clamp_to_bounds(bounds_w, bounds_h);
        if clamped.w == 0 || clamped.h == 0 {
            return true;
        }
        let cur_len = self.len as usize;
        for existing in &mut self.rects[..cur_len] {
            let ux1 = existing.x.min(clamped.x);
            let uy1 = existing.y.min(clamped.y);
            let ex2 = existing
                .x
                .saturating_add(i32::try_from(existing.w).unwrap_or(0));
            let ey2 = existing
                .y
                .saturating_add(i32::try_from(existing.h).unwrap_or(0));
            let cx2 = clamped
                .x
                .saturating_add(i32::try_from(clamped.w).unwrap_or(0));
            let cy2 = clamped
                .y
                .saturating_add(i32::try_from(clamped.h).unwrap_or(0));
            let ux2 = ex2.max(cx2);
            let uy2 = ey2.max(cy2);
            let uw = u64::try_from(ux2.saturating_sub(ux1).max(0)).unwrap_or(0);
            let uh = u64::try_from(uy2.saturating_sub(uy1).max(0)).unwrap_or(0);
            let union_area = uw.saturating_mul(uh);
            let sum_area = u64::from(existing.w)
                .saturating_mul(u64::from(existing.h))
                .saturating_add(u64::from(clamped.w).saturating_mul(u64::from(clamped.h)));
            if union_area <= sum_area.saturating_add(4_096) {
                *existing = PhysicalRect {
                    x: ux1,
                    y: uy1,
                    w: u32::try_from(uw).unwrap_or(u32::MAX),
                    h: u32::try_from(uh).unwrap_or(u32::MAX),
                };
                return true;
            }
        }
        if cur_len < MAX_DIRTY_RECTS {
            self.rects[cur_len] = clamped;
            self.len = (cur_len + 1) as u8;
            true
        } else {
            self.full = true;
            self.len = 0;
            false
        }
    }

    pub fn extend_from_slice(&mut self, items: &[PhysicalRect], bounds_w: u32, bounds_h: u32) {
        for &r in items {
            if !self.push_coalesced(r, bounds_w, bounds_h) {
                return;
            }
        }
    }

    #[must_use]
    pub fn total_area(&self) -> u64 {
        self.as_slice()
            .iter()
            .map(|r| u64::from(r.w).saturating_mul(u64::from(r.h)))
            .sum()
    }
}

/// 单帧渲染耗时拆分: CPU 绘制阶段 vs 显示层取帧/上传/提交阶段及上传字节数。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameTiming {
    pub cpu_us: u64,
    pub present_us: u64,
    pub upload_bytes: u64,
    pub incremental: bool,
}

/// 跨平台显示表面抽象 (macOS 优先直连 Metal GPU `CAMetalLayer`, 其余平台与无 GPU 回退 `softbuffer`).
pub enum DisplaySurface {
    #[cfg(target_os = "macos")]
    Metal(metal::MetalSurface),
    Softbuffer(softbuf::SoftbufferSurface),
}

impl DisplaySurface {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn create(
        window: Arc<Window>,
        width_px: u32,
        height_px: u32,
        scale_factor: f64,
    ) -> Result<Self, String> {
        Self::create_with_opacity(window, width_px, height_px, scale_factor, true)
    }

    pub fn create_with_opacity(
        window: Arc<Window>,
        width_px: u32,
        height_px: u32,
        scale_factor: f64,
        opaque: bool,
    ) -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        {
            if let Ok(m) = metal::MetalSurface::new_with_opacity(
                &window,
                width_px,
                height_px,
                scale_factor,
                opaque,
            ) {
                return Ok(Self::Metal(m));
            }
        }
        let _ = (scale_factor, opaque);
        let sb = softbuf::SoftbufferSurface::new(window, width_px, height_px)?;
        Ok(Self::Softbuffer(sb))
    }

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn set_opaque(&mut self, opaque: bool) {
        #[cfg(target_os = "macos")]
        if let Self::Metal(m) = self {
            m.set_opaque(opaque);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = opaque;
    }

    /// 按需仅上传发生变化的脏矩形子区域至底层显示表面 (macOS Metal 支持多矩形局部上传并自动跨双/三缓冲并集防残影; `softbuffer` 自动回退整帧).
    pub fn render_frame_dirty(
        &mut self,
        width_px: u32,
        height_px: u32,
        dirty: Option<PhysicalRect>,
        draw: impl FnOnce(&mut [u32]),
    ) -> Result<FrameTiming, String> {
        #[cfg(target_os = "macos")]
        let fallback_batch = {
            let mut batch = DirtyRectBatch::empty();
            if let Some(r) = dirty {
                let _ = batch.push_coalesced(r, width_px, height_px);
            } else {
                batch.full = true;
            }
            batch
        };
        #[cfg(not(target_os = "macos"))]
        let _ = dirty;
        match self {
            #[cfg(target_os = "macos")]
            Self::Metal(m) => m.render_frame_dirty_batch(width_px, height_px, |buf| {
                draw(buf);
                fallback_batch
            }),
            Self::Softbuffer(sb) => {
                let mut cpu_us = 0_u64;
                let total_started = std::time::Instant::now();
                sb.render_frame(width_px, height_px, |buf| {
                    let cpu_started = std::time::Instant::now();
                    draw(buf);
                    cpu_us = u64::try_from(cpu_started.elapsed().as_micros()).unwrap_or(u64::MAX);
                })?;
                let total_us =
                    u64::try_from(total_started.elapsed().as_micros()).unwrap_or(u64::MAX);
                Ok(FrameTiming {
                    cpu_us,
                    present_us: total_us.saturating_sub(cpu_us),
                    upload_bytes: u64::from(width_px)
                        .saturating_mul(u64::from(height_px))
                        .saturating_mul(4),
                    incremental: false,
                })
            }
        }
    }

    /// 以绘制回调动态产出的多矩形脏区批次上传显示表面 (悬停十字准星/放大镜与大选区拖拽免全屏 4K 上传).
    pub fn render_frame_with_dirty_fn(
        &mut self,
        width_px: u32,
        height_px: u32,
        draw: impl FnOnce(&mut [u32]) -> DirtyRectBatch,
    ) -> Result<FrameTiming, String> {
        match self {
            #[cfg(target_os = "macos")]
            Self::Metal(m) => m.render_frame_with_dirty_fn(width_px, height_px, draw),
            Self::Softbuffer(sb) => {
                let mut cpu_us = 0_u64;
                let total_started = std::time::Instant::now();
                sb.render_frame(width_px, height_px, |buf| {
                    let cpu_started = std::time::Instant::now();
                    let _ = draw(buf);
                    cpu_us = u64::try_from(cpu_started.elapsed().as_micros()).unwrap_or(u64::MAX);
                })?;
                let total_us =
                    u64::try_from(total_started.elapsed().as_micros()).unwrap_or(u64::MAX);
                Ok(FrameTiming {
                    cpu_us,
                    present_us: total_us.saturating_sub(cpu_us),
                    upload_bytes: u64::from(width_px)
                        .saturating_mul(u64::from(height_px))
                        .saturating_mul(4),
                    incremental: false,
                })
            }
        }
    }

    pub fn finish_initial_reveal(&mut self) {
        #[cfg(target_os = "macos")]
        if let Self::Metal(m) = self {
            m.finish_initial_reveal();
        }
    }

    pub fn update_scale(&mut self, scale_factor: f64) {
        #[cfg(target_os = "macos")]
        if let Self::Metal(m) = self {
            m.update_scale(scale_factor);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = scale_factor;
    }
}
