#![allow(unsafe_code)]

use std::ffi::c_void;
use std::ptr::NonNull;

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2_app_kit::NSView;
use objc2_core_foundation::CGSize;
use objc2_metal::{
    MTLCommandBuffer, MTLCommandQueue, MTLCreateSystemDefaultDevice, MTLDevice, MTLDrawable,
    MTLOrigin, MTLPixelFormat, MTLRegion, MTLSize, MTLTexture,
};
use objc2_quartz_core::{CALayer, CAMetalDrawable, CAMetalLayer, CATransaction};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use crate::coords::PhysicalRect;

const DIRTY_RING_CAP: usize = 8;
const DRAWABLE_TRACK_CAP: usize = 4;

/// 绕过 macOS 26/27 `xzone` `libmalloc` `Malloc Large (empty)` 缓存池的匿名 `mmap`/`munmap` `u32` 像素缓冲:
/// 4K 缓冲 (`42.5 MiB`) 在 `Drop` 时通过 `munmap` 毫秒级 100% 归还内核 (`0 KB` 残留 `phys_footprint`),
/// 根除常驻热待机进程因 `malloc_zone_pressure_relief` 忽略 `xzone` 大页导致的 `100+ MB` 空闲常驻内存.
pub(crate) struct MmapU32Buffer {
    ptr: *mut u32,
    len: usize,
    byte_cap: usize,
}

// SAFETY: `MmapU32Buffer` 唯一拥有独立匿名私有映射内存, 无线程局部绑定, 支持跨线程移动与只读共享 (`Arc<MmapU32Buffer>`).
unsafe impl Send for MmapU32Buffer {}
unsafe impl Sync for MmapU32Buffer {}

impl std::fmt::Debug for MmapU32Buffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MmapU32Buffer")
            .field("len", &self.len)
            .field("byte_cap", &self.byte_cap)
            .finish()
    }
}

impl std::ops::Deref for MmapU32Buffer {
    type Target = [u32];

    #[inline]
    fn deref(&self) -> &[u32] {
        if self.len == 0 {
            &[]
        } else {
            // SAFETY: `self.ptr` 指向有效页对齐匿名映射, 长度为 `self.len` 个 `u32`.
            unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
        }
    }
}

impl std::ops::DerefMut for MmapU32Buffer {
    #[inline]
    fn deref_mut(&mut self) -> &mut [u32] {
        self.as_mut_slice()
    }
}

impl AsRef<[u32]> for MmapU32Buffer {
    #[inline]
    fn as_ref(&self) -> &[u32] {
        self
    }
}

impl MmapU32Buffer {
    pub(crate) fn new(len: usize) -> Result<Self, String> {
        if len == 0 {
            return Ok(Self {
                ptr: NonNull::<u32>::dangling().as_ptr(),
                len: 0,
                byte_cap: 0,
            });
        }
        let byte_cap = len
            .checked_mul(std::mem::size_of::<u32>())
            .ok_or_else(|| "mmap buffer byte size overflow".to_string())?;
        // SAFETY: 匿名只读/可写私有映射, 失败返回 `MAP_FAILED`.
        let raw = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                byte_cap,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANON,
                -1,
                0,
            )
        };
        if raw == libc::MAP_FAILED || raw.is_null() {
            return Err(format!("mmap({byte_cap} bytes) failed"));
        }
        Ok(Self {
            ptr: raw.cast::<u32>(),
            len,
            byte_cap,
        })
    }

    pub(crate) fn resize(&mut self, new_len: usize) -> Result<(), String> {
        if new_len == self.len {
            return Ok(());
        }
        let replacement = Self::new(new_len)?;
        *self = replacement;
        Ok(())
    }

    #[inline]
    pub(crate) const fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub(crate) const fn as_ptr(&self) -> *const u32 {
        self.ptr
    }

    #[inline]
    pub(crate) fn as_mut_slice(&mut self) -> &mut [u32] {
        if self.len == 0 {
            &mut []
        } else {
            // SAFETY: `self.ptr` 指向页对齐有效匿名映射, 长度为 `self.len` 个 `u32` (内核零初始化).
            unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
        }
    }
}

impl Drop for MmapU32Buffer {
    fn drop(&mut self) {
        if self.byte_cap > 0 {
            // SAFETY: `self.ptr` 与 `self.byte_cap` 由 `libc::mmap` 配对创建并唯一拥有.
            unsafe {
                let _ = libc::munmap(self.ptr.cast::<c_void>(), self.byte_cap);
            }
            self.byte_cap = 0;
            self.len = 0;
        }
    }
}

/// 匿名 `mmap`/`munmap` 字节暂存缓冲 (供 `OverlayScratch` 大尺寸 `pixmap_buf` / `blur_rgba` 复用, `Drop` 时 100% 归还内核零 `xzone` 残留).
pub(crate) struct MmapU8Buffer {
    ptr: *mut u8,
    len: usize,
    byte_cap: usize,
}

// SAFETY: `MmapU8Buffer` 唯一拥有独立匿名私有映射内存.
unsafe impl Send for MmapU8Buffer {}
unsafe impl Sync for MmapU8Buffer {}

impl Default for MmapU8Buffer {
    fn default() -> Self {
        Self {
            ptr: NonNull::<u8>::dangling().as_ptr(),
            len: 0,
            byte_cap: 0,
        }
    }
}

impl std::ops::Deref for MmapU8Buffer {
    type Target = [u8];

    #[inline]
    fn deref(&self) -> &[u8] {
        if self.len == 0 {
            &[]
        } else {
            // SAFETY: `self.ptr` 指向有效页对齐匿名映射, 长度为 `self.len` 字节.
            unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
        }
    }
}

impl std::ops::DerefMut for MmapU8Buffer {
    #[inline]
    fn deref_mut(&mut self) -> &mut [u8] {
        if self.len == 0 {
            &mut []
        } else {
            // SAFETY: `self.ptr` 指向有效页对齐匿名映射, 长度为 `self.len` 字节.
            unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
        }
    }
}

impl MmapU8Buffer {
    pub(crate) fn try_ensure_len(&mut self, need: usize) -> Result<(), String> {
        if need <= self.len {
            return Ok(());
        }
        if need <= self.byte_cap {
            self.len = need;
            return Ok(());
        }
        let alloc_bytes = need
            .checked_next_multiple_of(16 * 1024)
            .ok_or_else(|| format!("mmap byte size overflow for {need} bytes"))?;
        // SAFETY: 匿名只读/可写私有映射, 失败返回 `MAP_FAILED`.
        let raw = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                alloc_bytes,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANON,
                -1,
                0,
            )
        };
        if raw == libc::MAP_FAILED || raw.is_null() {
            return Err(format!("mmap({alloc_bytes} bytes) failed"));
        }
        if self.byte_cap > 0 {
            // SAFETY: 释放旧映射.
            unsafe {
                let _ = libc::munmap(self.ptr.cast::<c_void>(), self.byte_cap);
            }
        }
        self.ptr = raw.cast::<u8>();
        self.len = need;
        self.byte_cap = alloc_bytes;
        Ok(())
    }
}

impl Drop for MmapU8Buffer {
    fn drop(&mut self) {
        if self.byte_cap > 0 {
            // SAFETY: `self.ptr` 与 `self.byte_cap` 由 `libc::mmap` 配对创建并唯一拥有.
            unsafe {
                let _ = libc::munmap(self.ptr.cast::<c_void>(), self.byte_cap);
            }
            self.byte_cap = 0;
            self.len = 0;
        }
    }
}

/// 针对 `CAMetalLayer` 三缓冲轮转纹理的精确脏矩形追踪器:
/// 为每个活跃 `MTLTexture` 记录上次已上传帧号, 上传时自动求并集 `(last_gen + 1 ..= cur_gen)`,
/// 彻底避免三缓冲跳过中间脏区导致的残影/闪烁, 同时将拖拽期 4K 纹理带宽降至 1/10–1/50.
#[derive(Debug)]
struct DrawableDirtyTracker {
    frame_gen: u64,
    surface_size: (usize, usize),
    ring: [(u64, PhysicalRect); DIRTY_RING_CAP],
    ring_len: usize,
    ring_cursor: usize,
    drawables: [(usize, u64); DRAWABLE_TRACK_CAP],
    drawable_len: usize,
}

impl Default for DrawableDirtyTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl DrawableDirtyTracker {
    fn new() -> Self {
        Self {
            frame_gen: 0,
            surface_size: (0, 0),
            ring: [(
                0,
                PhysicalRect {
                    x: 0,
                    y: 0,
                    w: 0,
                    h: 0,
                },
            ); DIRTY_RING_CAP],
            ring_len: 0,
            ring_cursor: 0,
            drawables: [(0, 0); DRAWABLE_TRACK_CAP],
            drawable_len: 0,
        }
    }

    fn set_drawable_gen(&mut self, tex_id: usize, gen_val: u64) {
        for slot in &mut self.drawables[..self.drawable_len] {
            if slot.0 == tex_id {
                slot.1 = gen_val;
                return;
            }
        }
        if self.drawable_len < DRAWABLE_TRACK_CAP {
            self.drawables[self.drawable_len] = (tex_id, gen_val);
            self.drawable_len += 1;
        } else {
            // 替换最旧帧号的槽位
            let mut oldest_idx = 0;
            for i in 1..DRAWABLE_TRACK_CAP {
                if self.drawables[i].1 < self.drawables[oldest_idx].1 {
                    oldest_idx = i;
                }
            }
            self.drawables[oldest_idx] = (tex_id, gen_val);
        }
    }

    fn lookup_drawable_gen(&self, tex_id: usize) -> Option<u64> {
        self.drawables[..self.drawable_len]
            .iter()
            .find(|(id, _)| *id == tex_id)
            .map(|(_, g)| *g)
    }

    fn push_dirty(&mut self, gen_val: u64, rect: PhysicalRect) {
        self.ring[self.ring_cursor] = (gen_val, rect);
        self.ring_cursor = (self.ring_cursor + 1) % DIRTY_RING_CAP;
        if self.ring_len < DIRTY_RING_CAP {
            self.ring_len += 1;
        }
    }

    /// 解析本次应上传给目标 `MTLTexture` (`tex_id`) 的 `(x, y, w, h)` 物理像素子区域.
    fn resolve_upload_region(
        &mut self,
        tex_id: usize,
        tex_w: usize,
        tex_h: usize,
        dirty: Option<PhysicalRect>,
    ) -> (usize, usize, usize, usize) {
        self.frame_gen = self.frame_gen.saturating_add(1);
        let cur_gen = self.frame_gen;
        let full = (0, 0, tex_w, tex_h);

        let size_changed = self.surface_size != (tex_w, tex_h);
        if size_changed || dirty.is_none() {
            self.surface_size = (tex_w, tex_h);
            self.ring_len = 0;
            self.ring_cursor = 0;
            self.drawable_len = 0;
            self.set_drawable_gen(tex_id, cur_gen);
            return full;
        }

        let Some(raw_dirty) = dirty else {
            return full;
        };
        let clamped = raw_dirty.clamp_to_bounds(
            u32::try_from(tex_w).unwrap_or(u32::MAX),
            u32::try_from(tex_h).unwrap_or(u32::MAX),
        );
        if clamped.w == 0 || clamped.h == 0 {
            self.set_drawable_gen(tex_id, cur_gen);
            return (0, 0, 0, 0);
        }
        self.push_dirty(cur_gen, clamped);

        let Some(last_gen) = self.lookup_drawable_gen(tex_id) else {
            self.set_drawable_gen(tex_id, cur_gen);
            return full;
        };
        let missed = cur_gen.saturating_sub(last_gen);
        if missed == 0 || (missed as usize) > self.ring_len {
            self.set_drawable_gen(tex_id, cur_gen);
            return full;
        }

        let mut ux1 = tex_w;
        let mut uy1 = tex_h;
        let mut ux2 = 0_usize;
        let mut uy2 = 0_usize;
        let mut found = 0_usize;
        for &(g, r) in &self.ring[..self.ring_len] {
            if g > last_gen && g <= cur_gen {
                let rx1 = usize::try_from(r.x).unwrap_or(0).min(tex_w);
                let ry1 = usize::try_from(r.y).unwrap_or(0).min(tex_h);
                let rx2 = rx1.saturating_add(r.w as usize).min(tex_w);
                let ry2 = ry1.saturating_add(r.h as usize).min(tex_h);
                if rx2 > rx1 && ry2 > ry1 {
                    ux1 = ux1.min(rx1);
                    uy1 = uy1.min(ry1);
                    ux2 = ux2.max(rx2);
                    uy2 = uy2.max(ry2);
                    found += 1;
                }
            }
        }
        self.set_drawable_gen(tex_id, cur_gen);
        if found == 0 || ux2 <= ux1 || uy2 <= uy1 {
            full
        } else {
            (ux1, uy1, ux2 - ux1, uy2 - uy1)
        }
    }
}

/// 计算子区域 `replaceRegion` 上传的 `(MTLRegion, 起始像素偏移, bytes_per_row)` 参数.
#[inline]
fn subrect_upload_params(
    stride_px: usize,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
) -> (MTLRegion, usize, usize) {
    let region = MTLRegion {
        origin: MTLOrigin { x, y, z: 0 },
        size: MTLSize {
            width: w,
            height: h,
            depth: 1,
        },
    };
    let pixel_offset = y.saturating_mul(stride_px).saturating_add(x);
    let bytes_per_row = stride_px.saturating_mul(4);
    (region, pixel_offset, bytes_per_row)
}

/// macOS 原生 Metal GPU 显示表面 (`CAMetalLayer` 直连纹理提交 + 双缓冲 120Hz VSync + 脏矩形子区域上传 + `mmap` 零残留暂存区).
pub struct MetalSurface {
    layer: Retained<CAMetalLayer>,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    staging: MmapU32Buffer,
    initial_sync: bool,
    dirty_tracker: Box<DrawableDirtyTracker>,
}

impl MetalSurface {
    pub fn new(
        window: &Window,
        width_px: u32,
        height_px: u32,
        scale_factor: f64,
    ) -> Result<Self, String> {
        autoreleasepool(|_| {
            let handle = window
                .window_handle()
                .map_err(|e| format!("window handle unavailable: {e}"))?;
            let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
                return Err("not an AppKit window".to_string());
            };
            let Some(device) = MTLCreateSystemDefaultDevice() else {
                return Err("no Metal GPU device available".to_string());
            };
            let Some(queue) = device.newCommandQueue() else {
                return Err("failed to create Metal command queue".to_string());
            };

            let layer = CAMetalLayer::layer();
            layer.setDevice(Some(&device));
            layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
            layer.setFramebufferOnly(false);
            layer.setOpaque(true);
            layer.setDisplaySyncEnabled(true);
            layer.setMaximumDrawableCount(2);
            layer.setPresentsWithTransaction(true);
            layer.setContentsScale(scale_factor.clamp(1.0, 3.0));
            layer.setDrawableSize(CGSize::new(
                f64::from(width_px.max(1)),
                f64::from(height_px.max(1)),
            ));

            // SAFETY: `appkit.ns_view` 指向主线程当前存活的 `WinitView` 实例.
            let ns_view: &NSView = unsafe { appkit.ns_view.cast().as_ref() };
            let ca_layer: &CALayer = &layer;
            // 若当前视图已挂有快速冻结层 (`SnapFastFreezeLayer`), 在同一无动画事务内将其迁移至新 `CAMetalLayer` 顶层,
            // 避免 `setLayer` 替换根层后、Metal 首帧绘制前出现黑闪, 待 `detach_fast_freeze_layer` 原子摘除.
            let migrated_freeze: Vec<Retained<CALayer>> = ns_view
                .layer()
                // SAFETY: 主线程读取当前有效根 `CALayer` 的子层快照数组, 随即在下方遍历前拷贝保留目标子层引用.
                .and_then(|old_root| unsafe { old_root.sublayers() })
                .map(|subs| {
                    let mut found = Vec::new();
                    for idx in 0..subs.count() {
                        let sub = subs.objectAtIndex(idx);
                        if sub
                            .name()
                            .is_some_and(|n| n.to_string() == "SnapFastFreezeLayer")
                        {
                            found.push(sub);
                        }
                    }
                    found
                })
                .unwrap_or_default();

            CATransaction::begin();
            CATransaction::setDisableActions(true);
            ca_layer.setFrame(ns_view.bounds());
            for freeze in &migrated_freeze {
                // taut-ignore: copy/rust-calayer-contents-leak (reparenting freeze layer onto ca_layer; CGImage contents must stay intact until detach_fast_freeze_layer)
                freeze.removeFromSuperlayer();
                ca_layer.addSublayer(freeze);
            }
            ns_view.setLayer(Some(ca_layer));
            ns_view.setWantsLayer(true);
            CATransaction::commit();

            let len = (width_px.max(1) as usize).saturating_mul(height_px.max(1) as usize);
            let staging = MmapU32Buffer::new(len)?;
            Ok(Self {
                layer,
                queue,
                staging,
                initial_sync: true,
                dirty_tracker: Box::new(DrawableDirtyTracker::new()),
            })
        })
    }

    pub fn finish_initial_reveal(&mut self) {
        if self.initial_sync {
            self.initial_sync = false;
            self.layer.setPresentsWithTransaction(false);
        }
    }

    pub fn update_scale(&mut self, scale_factor: f64) {
        self.layer.setContentsScale(scale_factor.clamp(1.0, 3.0));
    }

    /// 按需仅上传发生变化的脏矩形子区域至 `CAMetalLayer` 当前 `MTLTexture` (自动跨双/三缓冲并集防残影),
    /// 拖拽与悬停重绘期间将 4K 纹理带宽降至 1/10–1/50; `dirty = None` 时执行整帧上传.
    pub fn render_frame_dirty(
        &mut self,
        width_px: u32,
        height_px: u32,
        dirty: Option<PhysicalRect>,
        draw: impl FnOnce(&mut [u32]),
    ) -> Result<(), String> {
        let w = width_px.max(1);
        let h = height_px.max(1);
        let need = (w as usize).saturating_mul(h as usize);
        if self.staging.len() != need {
            self.staging.resize(need)?;
        }

        let target_size = CGSize::new(f64::from(w), f64::from(h));
        let cur_size = self.layer.drawableSize();
        if (cur_size.width - target_size.width).abs() > 0.5
            || (cur_size.height - target_size.height).abs() > 0.5
        {
            self.layer.setDrawableSize(target_size);
        }

        draw(&mut self.staging.as_mut_slice()[..need]);

        autoreleasepool(|_| {
            let Some(drawable) = self.layer.nextDrawable() else {
                return Err("Metal nextDrawable returned None".to_string());
            };
            let tex = drawable.texture();
            let tex_w = tex.width().min(w as usize);
            let tex_h = tex.height().min(h as usize);
            if tex_w == 0 || tex_h == 0 {
                return Ok(());
            }

            let tex_id = Retained::as_ptr(&tex) as usize;
            let (rx, ry, rw, rh) = self
                .dirty_tracker
                .resolve_upload_region(tex_id, tex_w, tex_h, dirty);
            if rw > 0 && rh > 0 {
                let stride_px = w as usize;
                let (region, pixel_offset, bytes_per_row) =
                    subrect_upload_params(stride_px, rx, ry, rw, rh);
                let end_needed = (ry + rh - 1)
                    .saturating_mul(stride_px)
                    .saturating_add(rx + rw);
                if end_needed <= self.staging.len()
                    && let Some(ptr) = NonNull::new(
                        // SAFETY: 已验证 `end_needed <= self.staging.len()` 且 `pixel_offset < end_needed`.
                        unsafe { self.staging.as_ptr().add(pixel_offset) }
                            .cast::<c_void>()
                            .cast_mut(),
                    )
                {
                    // SAFETY: `ptr` 指向 `self.staging[pixel_offset..]` 有效只读 `BGRA8Unorm` 像素, 与 `region` 及 `bytes_per_row` 匹配.
                    unsafe {
                        tex.replaceRegion_mipmapLevel_withBytes_bytesPerRow(
                            region,
                            0,
                            ptr,
                            bytes_per_row,
                        );
                    }
                }
            }

            let Some(cmd_buf) = self.queue.commandBuffer() else {
                return Err("failed to allocate Metal command buffer".to_string());
            };
            let mtl_drawable: &ProtocolObject<dyn MTLDrawable> =
                ProtocolObject::from_ref(&*drawable);
            if self.initial_sync {
                cmd_buf.commit();
                cmd_buf.waitUntilScheduled();
                mtl_drawable.present();
            } else {
                cmd_buf.presentDrawable(mtl_drawable);
                cmd_buf.commit();
            }
            Ok(())
        })
    }
}

impl Drop for MetalSurface {
    fn drop(&mut self) {
        autoreleasepool(|_| {
            // 同步等待在途 GPU 命令缓冲完成, 避免 `CAContext` 仍持有上一帧 4K IOSurface 引用导致 `owned unmapped` 残留.
            if let Some(cmd_buf) = self.queue.commandBuffer() {
                cmd_buf.commit();
                cmd_buf.waitUntilCompleted();
            }
            CATransaction::begin();
            CATransaction::setDisableActions(true);
            self.layer.setDrawableSize(CGSize::new(1.0, 1.0));
            // SAFETY: 释放 `CAMetalLayer` 内容引用、脱离父层并解绑 GPU 设备后强制冲刷事务,
            // 令 WindowServer 立即回收 `owned unmapped` 4K IOSurface 显存 (85.6 MB -> 0 MB).
            unsafe {
                self.layer.setContents(None);
            }
            self.layer.removeFromSuperlayer();
            self.layer.setDevice(None);
            CATransaction::commit();
            CATransaction::flush();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mmap_u32_buffer_allocates_resizes_and_unmaps_cleanly() {
        let mut empty = MmapU32Buffer::new(0).expect("zero-len mmap");
        assert_eq!(empty.len(), 0);
        assert!(empty.as_mut_slice().is_empty());

        empty.resize(4096).expect("resize to 4096 u32");
        assert_eq!(empty.len(), 4096);
        assert_eq!(empty.as_mut_slice()[0], 0);
        empty.as_mut_slice()[0] = 0xFF11_2233;
        empty.as_mut_slice()[4095] = 0xFFAA_BBCC;
        assert_eq!(empty.as_mut_slice()[0], 0xFF11_2233);
        assert_eq!(empty.as_mut_slice()[4095], 0xFFAA_BBCC);

        empty.resize(0).expect("shrink back to 0");
        assert_eq!(empty.len(), 0);
    }

    #[test]
    fn mmap_u8_buffer_rejects_overflow_and_allocates_cleanly() {
        let mut buf = MmapU8Buffer::default();
        assert!(buf.try_ensure_len(usize::MAX).is_err());
        assert_eq!(buf.len(), 0);

        buf.try_ensure_len(4096).expect("allocate 4096 bytes");
        assert_eq!(buf.len(), 4096);
        buf[0] = 0xAA;
        buf[4095] = 0x55;
        assert_eq!(buf[0], 0xAA);
        assert_eq!(buf[4095], 0x55);
    }

    #[test]
    fn dirty_tracker_handles_triple_buffering_without_stale_regions() {
        let mut tracker = DrawableDirtyTracker::new();
        let (w, h) = (4128_usize, 2694_usize);
        let (tex_a, tex_b, tex_c) = (0x1001_usize, 0x1002_usize, 0x1003_usize);

        // Frame 1 (full): tex_a gets full frame
        assert_eq!(
            tracker.resolve_upload_region(tex_a, w, h, None),
            (0, 0, w, h)
        );

        // Frame 2 (dirty r1): tex_b never seen -> must upload full frame
        let r1 = PhysicalRect {
            x: 100,
            y: 200,
            w: 120,
            h: 80,
        };
        assert_eq!(
            tracker.resolve_upload_region(tex_b, w, h, Some(r1)),
            (0, 0, w, h)
        );

        // Frame 3 (dirty r2): tex_c never seen -> must upload full frame
        let r2 = PhysicalRect {
            x: 300,
            y: 240,
            w: 100,
            h: 90,
        };
        assert_eq!(
            tracker.resolve_upload_region(tex_c, w, h, Some(r2)),
            (0, 0, w, h)
        );

        // Frame 4 (dirty r3): tex_a returns (last_gen=1, missed r1 + r2 + r3) -> exact union!
        let r3 = PhysicalRect {
            x: 150,
            y: 180,
            w: 80,
            h: 60,
        };
        // Union of r1 [100..220, 200..280], r2 [300..400, 240..330], r3 [150..230, 180..240]
        // -> [100..400, 180..330] => (100, 180, 300, 150)
        assert_eq!(
            tracker.resolve_upload_region(tex_a, w, h, Some(r3)),
            (100, 180, 300, 150)
        );

        // Frame 5 (dirty r4): tex_b returns (last_gen=2, missed r2 + r3 + r4)
        let r4 = PhysicalRect {
            x: 350,
            y: 300,
            w: 60,
            h: 50,
        };
        // Union of r2 [300..400, 240..330], r3 [150..230, 180..240], r4 [350..410, 300..350]
        // -> [150..410, 180..350] => (150, 180, 260, 170)
        assert_eq!(
            tracker.resolve_upload_region(tex_b, w, h, Some(r4)),
            (150, 180, 260, 170)
        );

        // Resize invalidates all drawables -> full frame
        assert_eq!(
            tracker.resolve_upload_region(tex_c, 2560, 1440, Some(r4)),
            (0, 0, 2560, 1440)
        );
    }

    #[test]
    fn dirty_tracker_full_frame_reset_evicts_stale_popover_from_all_swapchain_textures() {
        let mut tracker = DrawableDirtyTracker::new();
        let (w, h) = (3840_usize, 2160_usize);
        let (tex_a, tex_b, tex_c) = (0x2001_usize, 0x2002_usize, 0x2003_usize);
        let small = PhysicalRect {
            x: 200,
            y: 200,
            w: 500,
            h: 220,
        };

        // Frame 1 (Emoji 选择器打开, 全帧): tex_a 写入含弹窗的整帧
        assert_eq!(
            tracker.resolve_upload_region(tex_a, w, h, None),
            (0, 0, w, h)
        );
        // Frame 2 (Emoji 选择器关闭, 过渡帧强制全帧): tex_b 写入干净整帧并清空旧纹理追踪
        assert_eq!(
            tracker.resolve_upload_region(tex_b, w, h, None),
            (0, 0, w, h)
        );
        // Frame 3 (悬停局部脏区): tex_a 曾画过旧弹窗, 因已被清空追踪必须整帧重传彻底擦除旧弹窗
        assert_eq!(
            tracker.resolve_upload_region(tex_a, w, h, Some(small)),
            (0, 0, w, h)
        );
        // Frame 4 (悬停局部脏区): tex_c 未见过干净帧, 同样整帧重传
        assert_eq!(
            tracker.resolve_upload_region(tex_c, w, h, Some(small)),
            (0, 0, w, h)
        );
        // Frame 5 (悬停局部脏区): tex_b 自 Frame 2 起已干净, 可安全恢复局部上传
        assert_eq!(
            tracker.resolve_upload_region(tex_b, w, h, Some(small)),
            (200, 200, 500, 220)
        );
    }

    #[test]
    fn subrect_upload_params_compute_exact_offset_and_stride() {
        let (region, offset, bpr) = subrect_upload_params(4128, 120, 340, 200, 150);
        assert_eq!(region.origin.x, 120);
        assert_eq!(region.origin.y, 340);
        assert_eq!(region.origin.z, 0);
        assert_eq!(region.size.width, 200);
        assert_eq!(region.size.height, 150);
        assert_eq!(region.size.depth, 1);
        assert_eq!(offset, 340 * 4128 + 120);
        assert_eq!(bpr, 4128 * 4);
    }
}
