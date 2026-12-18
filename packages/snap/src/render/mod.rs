pub mod emoji;
#[cfg(target_os = "macos")]
pub mod metal;
pub mod parallel;
pub mod sketch;
pub mod softbuf;

use std::sync::Arc;

use winit::window::Window;

use crate::coords::PhysicalRect;

/// 跨平台显示表面抽象 (macOS 优先直连 Metal GPU `CAMetalLayer`, 其余平台与无 GPU 回退 `softbuffer`).
pub enum DisplaySurface {
    #[cfg(target_os = "macos")]
    Metal(metal::MetalSurface),
    Softbuffer(softbuf::SoftbufferSurface),
}

impl DisplaySurface {
    pub fn create(
        window: Arc<Window>,
        width_px: u32,
        height_px: u32,
        scale_factor: f64,
    ) -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        {
            if let Ok(m) = metal::MetalSurface::new(&window, width_px, height_px, scale_factor) {
                return Ok(Self::Metal(m));
            }
        }
        let _ = scale_factor;
        let sb = softbuf::SoftbufferSurface::new(window, width_px, height_px)?;
        Ok(Self::Softbuffer(sb))
    }

    /// 按需仅上传发生变化的脏矩形子区域至底层显示表面 (macOS Metal 自动跨双/三缓冲并集防残影; `softbuffer` 自动回退整帧).
    pub fn render_frame_dirty(
        &mut self,
        width_px: u32,
        height_px: u32,
        dirty: Option<PhysicalRect>,
        draw: impl FnOnce(&mut [u32]),
    ) -> Result<(), String> {
        match self {
            #[cfg(target_os = "macos")]
            Self::Metal(m) => m.render_frame_dirty(width_px, height_px, dirty, draw),
            Self::Softbuffer(sb) => {
                let _ = dirty;
                sb.render_frame(width_px, height_px, draw)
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
