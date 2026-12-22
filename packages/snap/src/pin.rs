use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};

#[cfg(not(target_os = "macos"))]
use std::num::NonZeroU32;
#[cfg(not(target_os = "macos"))]
use std::sync::Arc;
#[cfg(not(target_os = "macos"))]
use std::time::{Duration, Instant};

#[cfg(not(target_os = "macos"))]
use winit::application::ApplicationHandler;
#[cfg(not(target_os = "macos"))]
use winit::dpi::{LogicalPosition, LogicalSize};
#[cfg(not(target_os = "macos"))]
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
#[cfg(not(target_os = "macos"))]
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
#[cfg(not(target_os = "macos"))]
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};
#[cfg(not(target_os = "macos"))]
use winit::window::WindowLevel;
#[cfg(not(target_os = "macos"))]
use winit::window::{CursorIcon, Window, WindowAttributes, WindowId};

use crate::coords::LogicalRect;
use crate::export::OutputFormat;
#[cfg(not(target_os = "macos"))]
use crate::export::{
    downscale_retina_if_enabled, encode_standard_image, encode_with_optional_plugin,
};
use crate::i18n::Locale;
#[cfg(not(target_os = "macos"))]
use crate::overlay::default_pictures_path_for;
#[cfg(not(target_os = "macos"))]
use crate::pal;
#[cfg(not(target_os = "macos"))]
use crate::plugin::ExportOptimizePlugin;
use crate::plugin::optimize::LosslessLevel;
#[cfg(not(target_os = "macos"))]
use crate::plugin::optimize::OptimizePlugin;
#[cfg(not(target_os = "macos"))]
use crate::render::parallel::bilinear_resize_argb_parallel;

const RAW_RGBA_MAGIC: &[u8; 8] = b"SNAPRGBA";
const RAW_RGBA_MAGIC_V2: &[u8; 8] = b"SNAPRGB2";
const MAX_PIN_DIM: u32 = 32_768;
const MAX_PIN_BYTES: usize = 256 * 1024 * 1024;
pub const PIN_READY_TOKEN: &str = "SNAP_PIN_READY";

fn create_private_new_file(path: &Path) -> Result<File, String> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
        .map_err(|e| format!("failed to create pin rgba {}: {e}", path.display()))
}

fn checked_pin_byte_len(w: u32, h: u32) -> Result<usize, String> {
    if w == 0 || h == 0 || w > MAX_PIN_DIM || h > MAX_PIN_DIM {
        return Err(format!("invalid pin dimensions {w}x{h}"));
    }
    let expected = (w as usize)
        .checked_mul(h as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "pin dimensions overflow".to_string())?;
    if expected > MAX_PIN_BYTES {
        return Err("pin payload exceeds maximum size".to_string());
    }
    Ok(expected)
}

fn encode_lossless_tag(level: LosslessLevel) -> u8 {
    match level {
        LosslessLevel::Balanced => 0,
        LosslessLevel::Max => 1,
        LosslessLevel::Off => 2,
    }
}

fn decode_lossless_tag(tag: u8) -> LosslessLevel {
    match tag {
        1 => LosslessLevel::Max,
        2 => LosslessLevel::Off,
        _ => LosslessLevel::Balanced,
    }
}

fn encode_format_tag(format: OutputFormat) -> u8 {
    match format {
        OutputFormat::Png => 0,
        OutputFormat::Avif => 1,
        OutputFormat::Webp => 2,
    }
}

fn decode_format_tag(tag: u8) -> OutputFormat {
    match tag {
        1 => OutputFormat::Avif,
        2 => OutputFormat::Webp,
        _ => OutputFormat::Png,
    }
}

/// 写入零压缩直传 RGBA v2 临时文件 (`SNAPRGB2` + `w/h` + `level/format/downscale/scale` + RGBA 原始像素), 用于瞬间移交 Pin 窗口.
#[allow(clippy::too_many_arguments)]
pub fn write_pin_raw_rgba_v2(
    path: &Path,
    w: u32,
    h: u32,
    level: LosslessLevel,
    format: OutputFormat,
    downscale_2x: bool,
    source_scale: f32,
    rgba: &[u8],
) -> Result<(), String> {
    let f = create_private_new_file(path)?;
    let write_res = (|| -> Result<(), String> {
        let mut writer = BufWriter::new(f);
        writer
            .write_all(RAW_RGBA_MAGIC_V2)
            .map_err(|e| format!("failed to write pin header: {e}"))?;
        writer
            .write_all(&w.to_le_bytes())
            .map_err(|e| format!("failed to write pin width: {e}"))?;
        writer
            .write_all(&h.to_le_bytes())
            .map_err(|e| format!("failed to write pin height: {e}"))?;
        writer
            .write_all(&[
                encode_lossless_tag(level),
                encode_format_tag(format),
                u8::from(downscale_2x),
            ])
            .map_err(|e| format!("failed to write pin flags: {e}"))?;
        writer
            .write_all(&source_scale.to_le_bytes())
            .map_err(|e| format!("failed to write pin scale: {e}"))?;
        writer
            .write_all(rgba)
            .map_err(|e| format!("failed to write pin pixels: {e}"))?;
        writer
            .flush()
            .map_err(|e| format!("failed to flush pin rgba: {e}"))
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(path);
    }
    write_res
}

/// 写入零压缩直传 RGBA 临时文件 (`SNAPRGBA` + `u32 w` + `u32 h` + `u8 level` + RGBA 原始像素), 用于兼容调用方瞬间移交 Pin 窗口.
#[cfg_attr(not(test), allow(dead_code))]
#[cfg(test)]
pub fn write_pin_raw_rgba(
    path: &Path,
    w: u32,
    h: u32,
    level: LosslessLevel,
    rgba: &[u8],
) -> Result<(), String> {
    let f = create_private_new_file(path)?;
    let mut writer = BufWriter::new(f);
    writer
        .write_all(RAW_RGBA_MAGIC)
        .map_err(|e| format!("failed to write pin header: {e}"))?;
    writer
        .write_all(&w.to_le_bytes())
        .map_err(|e| format!("failed to write pin width: {e}"))?;
    writer
        .write_all(&h.to_le_bytes())
        .map_err(|e| format!("failed to write pin height: {e}"))?;
    writer
        .write_all(&[encode_lossless_tag(level)])
        .map_err(|e| format!("failed to write pin level: {e}"))?;
    writer
        .write_all(rgba)
        .map_err(|e| format!("failed to write pin pixels: {e}"))?;
    writer
        .flush()
        .map_err(|e| format!("failed to flush pin rgba: {e}"))
}

pub struct PinImageInput {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub lossless_level: LosslessLevel,
    pub output_format: OutputFormat,
    pub downscale_2x: bool,
    pub source_scale: f64,
    pub pre_encoded_png: Option<Vec<u8>>,
}

/// 读取 Pin 输入文件: 流式单缓冲直接读入 `SNAPRGB2`、`SNAPRGBA` 与标准 PNG, 避免双份整帧内存拷贝.
pub fn read_pin_input(path: &Path) -> Result<PinImageInput, String> {
    let mut file = File::open(path)
        .map_err(|e| format!("failed to read pin input {}: {e}", path.display()))?;
    let mut hdr = [0_u8; 23];
    let mut hdr_len = 0_usize;
    while hdr_len < hdr.len() {
        match file.read(&mut hdr[hdr_len..]) {
            Ok(0) => break,
            Ok(n) => hdr_len += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("failed to read pin input {}: {e}", path.display())),
        }
    }
    if hdr_len >= 23 && &hdr[..8] == RAW_RGBA_MAGIC_V2 {
        let w = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]);
        let h = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]);
        let level = decode_lossless_tag(hdr[16]);
        let output_format = decode_format_tag(hdr[17]);
        let downscale_2x = hdr[18] != 0;
        let source_scale = f64::from(f32::from_le_bytes([hdr[19], hdr[20], hdr[21], hdr[22]]));
        let expected = checked_pin_byte_len(w, h)?;
        let mut rgba = vec![0_u8; expected];
        file.read_exact(&mut rgba)
            .map_err(|_| "truncated SNAPRGB2 payload".to_string())?;
        return Ok(PinImageInput {
            width: w,
            height: h,
            rgba,
            lossless_level: level,
            output_format,
            downscale_2x,
            source_scale: if source_scale.is_finite() {
                source_scale.clamp(1.0, 16.0)
            } else {
                1.0
            },
            pre_encoded_png: None,
        });
    }
    if hdr_len >= 17 && &hdr[..8] == RAW_RGBA_MAGIC {
        let w = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]);
        let h = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]);
        let level = decode_lossless_tag(hdr[16]);
        let expected = checked_pin_byte_len(w, h)?;
        let mut rgba = vec![0_u8; expected];
        let carried = (hdr_len - 17).min(expected);
        rgba[..carried].copy_from_slice(&hdr[17..17 + carried]);
        if carried < expected {
            file.read_exact(&mut rgba[carried..])
                .map_err(|_| "truncated SNAPRGBA payload".to_string())?;
        }
        return Ok(PinImageInput {
            width: w,
            height: h,
            rgba,
            lossless_level: level,
            output_format: OutputFormat::Png,
            downscale_2x: false,
            source_scale: 1.0,
            pre_encoded_png: None,
        });
    }

    let mut raw = Vec::with_capacity(64 * 1024);
    raw.extend_from_slice(&hdr[..hdr_len]);
    file.take(MAX_PIN_BYTES as u64 + 1)
        .read_to_end(&mut raw)
        .map_err(|e| format!("failed to read pin PNG {}: {e}", path.display()))?;
    if raw.len() > MAX_PIN_BYTES {
        return Err("pin PNG input exceeds maximum allowed size".to_string());
    }
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(&raw), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_PIN_DIM);
    limits.max_image_height = Some(MAX_PIN_DIM);
    limits.max_alloc = Some(MAX_PIN_BYTES as u64);
    reader.limits(limits);
    let dyn_img = reader
        .decode()
        .map_err(|e| format!("failed to decode pin PNG: {e}"))?;
    let rgba_img = dyn_img.to_rgba8();
    let (w, h) = rgba_img.dimensions();
    Ok(PinImageInput {
        width: w,
        height: h,
        rgba: rgba_img.into_raw(),
        lossless_level: LosslessLevel::Balanced,
        output_format: OutputFormat::Png,
        downscale_2x: false,
        source_scale: 1.0,
        pre_encoded_png: Some(raw),
    })
}

#[cfg(not(target_os = "macos"))]
struct PinApp {
    png_bytes: Option<Vec<u8>>,
    lossless_level: LosslessLevel,
    output_format: OutputFormat,
    downscale_2x: bool,
    source_scale: f64,
    orig_rgba: Vec<u8>,
    orig_w: u32,
    orig_h: u32,
    base_w: f64,
    base_h: f64,
    initial_rect: LogicalRect,
    zoom_scale: f64,
    opacity: f64,
    window: Option<Arc<Window>>,
    surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
    surface_size: (u32, u32),
    modifiers: ModifiersState,
    cursor_pos: Option<(f64, f64)>,
    last_click_at: Option<(Instant, (f64, f64))>,
    status_flash_until: Option<Instant>,
    status_text: Option<&'static str>,
    locale: Locale,
    revealed: bool,
    font_preloaded: bool,
}

#[cfg(not(target_os = "macos"))]
impl PinApp {
    fn ensure_png_bytes(&mut self) -> Option<(u32, u32, Vec<u8>, Vec<u8>)> {
        let (w, h, rgba) = downscale_retina_if_enabled(
            self.orig_w,
            self.orig_h,
            self.orig_rgba.clone(),
            self.source_scale,
            self.downscale_2x,
        );
        if let Some(bytes) = &self.png_bytes {
            return Some((w, h, rgba, bytes.clone()));
        }
        let opt = (self.lossless_level != LosslessLevel::Off)
            .then(|| OptimizePlugin::new(self.lossless_level));
        let opt_ref = opt.as_ref().map(|p| p as &dyn ExportOptimizePlugin);
        if let Ok(encoded) = encode_with_optional_plugin(w, h, &rgba, self.output_format, opt_ref) {
            self.png_bytes = Some(encoded.clone());
            return Some((w, h, rgba, encoded));
        }
        None
    }

    fn copy_to_clipboard(&mut self) {
        let (w, h, rgba) = downscale_retina_if_enabled(
            self.orig_w,
            self.orig_h,
            self.orig_rgba.clone(),
            self.source_scale,
            self.downscale_2x,
        );
        let Ok(encoded_bytes) = encode_standard_image(w, h, &rgba, self.output_format) else {
            return;
        };
        if pal::copy_image_to_clipboard(w, h, &rgba, &encoded_bytes, self.output_format).is_ok() {
            self.status_text = Some(if self.locale.is_zh() {
                "已复制"
            } else {
                "Copied"
            });
            self.status_flash_until = Some(Instant::now() + Duration::from_millis(900));
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        }
    }

    fn save_to_disk(&mut self) {
        let Some((_, _, _, png_bytes)) = self.ensure_png_bytes() else {
            return;
        };
        let target = default_pictures_path_for(self.output_format);
        if let Some(parent) = target.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = fs::create_dir_all(parent);
        }
        if fs::write(&target, &png_bytes).is_ok() {
            self.status_text = Some(if self.locale.is_zh() {
                "已保存"
            } else {
                "Saved"
            });
            self.status_flash_until = Some(Instant::now() + Duration::from_millis(900));
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        }
    }

    fn redraw(&mut self) {
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let phys = window.inner_size();
        let w = phys.width.max(1);
        let h = phys.height.max(1);
        let scale = window.scale_factor().clamp(1.0, 3.0) as f32;

        let Some(surface) = self.surface.as_mut() else {
            return;
        };
        if self.surface_size != (w, h) {
            let (Some(nw), Some(nh)) = (NonZeroU32::new(w), NonZeroU32::new(h)) else {
                return;
            };
            if surface.resize(nw, nh).is_err() {
                return;
            }
            self.surface_size = (w, h);
        }
        let Ok(mut buf) = surface.buffer_mut() else {
            return;
        };

        let ow = self.orig_w;
        let oh = self.orig_h;
        if ow == w && oh == h {
            for (dst, px) in buf.iter_mut().zip(self.orig_rgba.as_chunks::<4>().0.iter()) {
                *dst = 0xFF00_0000
                    | (u32::from(px[0]) << 16)
                    | (u32::from(px[1]) << 8)
                    | u32::from(px[2]);
            }
        } else {
            bilinear_resize_argb_parallel(&self.orig_rgba, ow, oh, &mut buf, w, h);
        }

        // 瞬态操作提示条 ("已复制" / "已保存"): 按需懒加载字体
        if let Some(until) = self.status_flash_until
            && Instant::now() < until
            && let Some(msg) = self.status_text
            && let Some(mut pm) = tiny_skia::Pixmap::new(w, h)
        {
            if !self.font_preloaded {
                crate::text::TextEngine::preload_for_locale(self.locale);
                self.font_preloaded = true;
            }
            let font_px = 12.0 * scale;
            let (tw, th) = crate::text::TextEngine::global().measure(msg, font_px, false);
            let pad_x = 12.0 * scale;
            let pad_y = 6.0 * scale;
            let pw = (tw + pad_x * 2.0).ceil();
            let ph = (th + pad_y * 2.0).ceil();
            let px = ((w as f32) - pw) * 0.5;
            let py = ((h as f32) - ph) * 0.5;
            if let Some(rect) = tiny_skia::Rect::from_xywh(px, py, pw, ph) {
                let mut paint = tiny_skia::Paint::default();
                paint.set_color(tiny_skia::Color::from_rgba8(24, 24, 28, 220));
                pm.fill_rect(rect, &paint, tiny_skia::Transform::identity(), None);
                crate::text::TextEngine::global().draw(
                    &mut pm.as_mut(),
                    msg,
                    px + pad_x,
                    py + pad_y,
                    font_px,
                    [245, 245, 247, 255],
                    false,
                );
                let data = pm.data();
                for (dst, src) in buf.iter_mut().zip(data.as_chunks::<4>().0) {
                    let sa = u32::from(src[3]);
                    if sa == 0 {
                        continue;
                    }
                    let inv = 255 - sa;
                    let bg = *dst;
                    let nr = (u32::from(src[0]) + ((((bg >> 16) & 0xff) * inv) >> 8)).min(255);
                    let ng = (u32::from(src[1]) + ((((bg >> 8) & 0xff) * inv) >> 8)).min(255);
                    let nb = (u32::from(src[2]) + (((bg & 0xff) * inv) >> 8)).min(255);
                    *dst = (nr << 16) | (ng << 8) | nb;
                }
            }
        }

        let _ = buf.present();
    }
}

#[cfg(not(target_os = "macos"))]
impl ApplicationHandler for PinApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let has_transparency = self
            .orig_rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[3] < 250);
        let attrs = WindowAttributes::default()
            .with_title("snap pin")
            .with_decorations(false)
            .with_resizable(false)
            .with_transparent(has_transparency)
            .with_visible(false)
            .with_position(LogicalPosition::new(
                self.initial_rect.x,
                self.initial_rect.y,
            ))
            .with_inner_size(LogicalSize::new(self.base_w, self.base_h));

        let Ok(win) = event_loop.create_window(attrs) else {
            event_loop.exit();
            return;
        };
        let window = Arc::new(win);
        window.set_cursor(CursorIcon::Grab);

        let Ok(context) = softbuffer::Context::new(window.clone()) else {
            event_loop.exit();
            return;
        };
        let Ok(surface) = softbuffer::Surface::new(&context, window.clone()) else {
            event_loop.exit();
            return;
        };

        self.window = Some(window.clone());
        self.surface = Some(surface);
        self.redraw();

        if !self.revealed {
            window.set_window_level(WindowLevel::AlwaysOnTop);
            window.set_visible(true);
            window.focus_window();
            self.revealed = true;
        }

        // 首帧已经完整上屏后通知父进程退出叠加层, 彻底消除交替真空期闪屏
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{PIN_READY_TOKEN}");
        let _ = out.flush();
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        if let Some(until) = self.status_flash_until {
            if now >= until {
                self.status_flash_until = None;
                self.status_text = None;
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            } else {
                event_loop.set_control_flow(ControlFlow::WaitUntil(until));
                return;
            }
        }
        event_loop.set_control_flow(ControlFlow::Wait);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::RedrawRequested => self.redraw(),
            WindowEvent::Resized(_) => {
                self.redraw();
            }
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor_pos = Some((position.x, position.y));
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let pos = self.cursor_pos.unwrap_or((0.0, 0.0));
                if let Some((prev_t, prev_p)) = self.last_click_at
                    && prev_t.elapsed() < Duration::from_millis(320)
                    && (pos.0 - prev_p.0).hypot(pos.1 - prev_p.1) < 8.0
                {
                    self.last_click_at = None;
                    self.copy_to_clipboard();
                    return;
                }
                self.last_click_at = Some((Instant::now(), pos));
                if let Some(w) = &self.window {
                    let _ = w.drag_window();
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            }
            | WindowEvent::CloseRequested => {
                event_loop.exit();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => (p.y as f32) / 14.0,
                };
                if dy.abs() < 0.05 {
                    return;
                }
                if self.modifiers.shift_key() || self.modifiers.alt_key() {
                    self.opacity = (self.opacity + f64::from(dy) * 0.05).clamp(0.15, 1.0);
                    let _ = self.opacity;
                } else {
                    self.zoom_scale =
                        (self.zoom_scale * (1.0 + f64::from(dy) * 0.06)).clamp(0.25, 4.0);
                    let nw = (self.base_w * self.zoom_scale).round().max(40.0);
                    let nh = (self.base_h * self.zoom_scale).round().max(40.0);
                    if let Some(w) = &self.window {
                        let _ = w.request_inner_size(LogicalSize::new(nw, nh));
                        w.request_redraw();
                    }
                }
            }
            WindowEvent::KeyboardInput { event: kev, .. }
                if kev.state == ElementState::Pressed && !kev.repeat =>
            {
                let cmd = self.modifiers.super_key() || self.modifiers.control_key();
                if matches!(kev.logical_key, Key::Named(NamedKey::Escape)) {
                    event_loop.exit();
                    return;
                }
                if let PhysicalKey::Code(code) = kev.physical_key {
                    match code {
                        KeyCode::KeyW if cmd => event_loop.exit(),
                        KeyCode::KeyC if cmd => self.copy_to_clipboard(),
                        KeyCode::KeyS if cmd => self.save_to_disk(),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

/// 仅允许在确认属于临时目录内的内部交接文件 (`snap-pin-*` 非符号链接常规文件) 时自动清理，避免误删用户手动传入的常规 PNG 文件.
fn is_internal_pin_handoff_file(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return false;
    }
    let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if !file_name.starts_with("snap-pin-") {
        return false;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    let (Ok(canon_parent), Ok(canon_tmp)) = (
        fs::canonicalize(parent),
        fs::canonicalize(std::env::temp_dir()),
    ) else {
        return false;
    };
    canon_parent == canon_tmp
}

/// 启动独立零常驻置顶贴图浮窗 (`Esc`/右键即退出并释放全部内存).
pub fn run_pin_window(
    png_path: PathBuf,
    initial_rect: LogicalRect,
    primary_height_logical: f64,
    locale: Locale,
) -> Result<(), String> {
    let input = read_pin_input(&png_path)?;
    if is_internal_pin_handoff_file(&png_path) {
        let _ = fs::remove_file(&png_path);
    }

    #[cfg(target_os = "macos")]
    {
        crate::pin_macos::run_pin_window_macos(input, initial_rect, primary_height_logical, locale)
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = primary_height_logical;
        let event_loop = EventLoop::builder()
            .build()
            .map_err(|e| format!("pin event loop error: {e}"))?;

        let mut app = PinApp {
            png_bytes: input.pre_encoded_png,
            lossless_level: input.lossless_level,
            output_format: input.output_format,
            downscale_2x: input.downscale_2x,
            source_scale: input.source_scale,
            orig_rgba: input.rgba,
            orig_w: input.width,
            orig_h: input.height,
            base_w: initial_rect.w.max(32.0),
            base_h: initial_rect.h.max(32.0),
            initial_rect: LogicalRect {
                x: initial_rect.x,
                y: initial_rect.y,
                w: initial_rect.w.max(32.0),
                h: initial_rect.h.max(32.0),
            },
            zoom_scale: 1.0,
            opacity: 1.0,
            window: None,
            surface: None,
            surface_size: (0, 0),
            modifiers: ModifiersState::default(),
            cursor_pos: None,
            last_click_at: None,
            status_flash_until: None,
            status_text: None,
            locale,
            revealed: false,
            font_preloaded: false,
        };
        event_loop
            .run_app(&mut app)
            .map_err(|e| format!("pin window failed: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_rgba_handover_round_trips_losslessly_and_quickly() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("snap-pin-test-{}.rgba", std::process::id()));
        let _ = fs::remove_file(&path);
        let rgba = vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 12, 34, 56, 255,
        ];
        write_pin_raw_rgba(&path, 2, 2, LosslessLevel::Max, &rgba).expect("write raw rgba");
        let input = read_pin_input(&path).expect("read raw rgba");
        let _ = fs::remove_file(&path);
        assert_eq!((input.width, input.height), (2, 2));
        assert_eq!(input.lossless_level, LosslessLevel::Max);
        assert_eq!(input.rgba, rgba);
        assert!(input.pre_encoded_png.is_none());
    }

    #[test]
    fn raw_rgba_v2_handover_preserves_format_and_scale() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("snap-pin-v2-test-{}.rgba", std::process::id()));
        let _ = fs::remove_file(&path);
        let rgba = vec![
            255, 0, 0, 200, 0, 255, 0, 0, 0, 0, 255, 255, 12, 34, 56, 128,
        ];
        write_pin_raw_rgba_v2(
            &path,
            2,
            2,
            LosslessLevel::Max,
            OutputFormat::Avif,
            true,
            2.0,
            &rgba,
        )
        .expect("write raw rgba v2");
        let input = read_pin_input(&path).expect("read raw rgba v2");
        let _ = fs::remove_file(&path);
        assert_eq!((input.width, input.height), (2, 2));
        assert_eq!(input.lossless_level, LosslessLevel::Max);
        assert_eq!(input.output_format, OutputFormat::Avif);
        assert!(input.downscale_2x);
        assert!((input.source_scale - 2.0).abs() < 1e-4);
        assert_eq!(input.rgba, rgba);
    }

    #[test]
    fn raw_rgba_rejects_oversized_or_zero_dimensions_before_allocating() {
        let path = std::env::temp_dir().join(format!("snap-pin-bad-{}.rgba", std::process::id()));
        let _ = fs::remove_file(&path);
        let mut hdr = [0_u8; 23];
        hdr[..8].copy_from_slice(RAW_RGBA_MAGIC_V2);
        hdr[8..12].copy_from_slice(&40_000_u32.to_le_bytes());
        hdr[12..16].copy_from_slice(&40_000_u32.to_le_bytes());
        fs::write(&path, hdr).unwrap();
        assert!(read_pin_input(&path).is_err());
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn only_internal_temp_snap_pin_files_qualify_for_auto_unlink() {
        let tmp = std::env::temp_dir();
        let pid = std::process::id();
        let internal = tmp.join(format!("snap-pin-unlink-ok-{pid}.rgba"));
        let user_png = tmp.join(format!("user-important-{pid}.png"));
        let nested_dir = tmp.join(format!("snap-pin-nested-dir-{pid}"));
        let nested_file = nested_dir.join("snap-pin-nested.rgba");

        let _ = fs::remove_file(&internal);
        let _ = fs::remove_file(&user_png);
        let _ = fs::remove_dir_all(&nested_dir);

        fs::write(&internal, b"ok").unwrap();
        fs::write(&user_png, b"keep").unwrap();
        fs::create_dir_all(&nested_dir).unwrap();
        fs::write(&nested_file, b"keep").unwrap();

        assert!(is_internal_pin_handoff_file(&internal));
        assert!(!is_internal_pin_handoff_file(&user_png));
        assert!(!is_internal_pin_handoff_file(&nested_file));

        #[cfg(unix)]
        {
            let link = tmp.join(format!("snap-pin-symlink-{pid}.rgba"));
            let _ = fs::remove_file(&link);
            std::os::unix::fs::symlink(&user_png, &link).unwrap();
            assert!(!is_internal_pin_handoff_file(&link));
            let _ = fs::remove_file(&link);
        }

        let _ = fs::remove_file(&internal);
        let _ = fs::remove_file(&user_png);
        let _ = fs::remove_dir_all(&nested_dir);
    }
}
