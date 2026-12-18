use std::num::NonZeroU32;
use std::sync::Arc;

use winit::window::Window;

/// 跨平台 `softbuffer` CPU 回退表面 (Windows / Linux 主路径 + macOS 无 Metal 兜底).
pub struct SoftbufferSurface {
    _context: softbuffer::Context<Arc<Window>>,
    surface: softbuffer::Surface<Arc<Window>, Arc<Window>>,
    size: (u32, u32),
}

impl SoftbufferSurface {
    pub fn new(window: Arc<Window>, width_px: u32, height_px: u32) -> Result<Self, String> {
        let context = softbuffer::Context::new(window.clone())
            .map_err(|e| format!("failed to create softbuffer context: {e}"))?;
        let mut surface = softbuffer::Surface::new(&context, window)
            .map_err(|e| format!("failed to create softbuffer surface: {e}"))?;
        if let (Some(w), Some(h)) = (NonZeroU32::new(width_px), NonZeroU32::new(height_px)) {
            let _ = surface.resize(w, h);
        }
        Ok(Self {
            _context: context,
            surface,
            size: (width_px, height_px),
        })
    }

    pub fn render_frame(
        &mut self,
        width_px: u32,
        height_px: u32,
        draw: impl FnOnce(&mut [u32]),
    ) -> Result<(), String> {
        let w = width_px.max(1);
        let h = height_px.max(1);
        if self.size != (w, h) {
            let (Some(nw), Some(nh)) = (NonZeroU32::new(w), NonZeroU32::new(h)) else {
                return Ok(());
            };
            self.surface
                .resize(nw, nh)
                .map_err(|e| format!("softbuffer resize failed: {e}"))?;
            self.size = (w, h);
        }
        let mut buf = self
            .surface
            .buffer_mut()
            .map_err(|e| format!("softbuffer buffer_mut failed: {e}"))?;
        let need = (w as usize).saturating_mul(h as usize);
        let len = buf.len().min(need);
        draw(&mut buf[..len]);
        buf.present()
            .map_err(|e| format!("softbuffer present failed: {e}"))
    }
}
