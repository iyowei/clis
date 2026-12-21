#![allow(unsafe_code)]

use std::ffi::CStr;
use std::path::Path;

use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder, RgbaImage};
use libavif_sys as avif;
use serde::{Deserialize, Serialize};

use crate::plugin::ExportOptimizePlugin;

/// 导出图像容器格式 (内核原语: 默认 PNG, 支持 AVIF 与 WebP).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum OutputFormat {
    #[default]
    Png,
    Avif,
    Webp,
}

impl OutputFormat {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Avif => "avif",
            Self::Webp => "webp",
        }
    }

    #[must_use]
    pub const fn extension(self) -> &'static str {
        self.as_str()
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "png" => Some(Self::Png),
            "avif" => Some(Self::Avif),
            "webp" => Some(Self::Webp),
            _ => None,
        }
    }

    #[must_use]
    pub fn from_path(path: &Path) -> Option<Self> {
        path.extension()
            .and_then(|s| s.to_str())
            .and_then(Self::parse)
    }

    #[cfg(target_os = "macos")]
    #[must_use]
    pub const fn uti_macos(self) -> &'static str {
        match self {
            Self::Png => "public.png",
            Self::Avif => "public.avif",
            Self::Webp => "org.webmproject.webp",
        }
    }
}

/// 当启用「将 Retina 2x 图自动缩为 1x」且当前屏幕缩放因子 >= 1.5 时, 采用预乘 Alpha 的 Lanczos3 滤镜精确缩回 1x 逻辑像素尺寸, 避免透明裁剪边缘发黑.
#[must_use]
pub fn downscale_retina_if_enabled(
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    scale_factor: f64,
    enabled: bool,
) -> (u32, u32, Vec<u8>) {
    if !enabled || !scale_factor.is_finite() || scale_factor < 1.5 || width <= 1 || height <= 1 {
        return (width, height, rgba);
    }
    let expected = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    if rgba.len() != expected {
        return (width, height, rgba);
    }

    let tw = ((f64::from(width) / scale_factor).round() as u32).max(1);
    let th = ((f64::from(height) / scale_factor).round() as u32).max(1);
    if tw >= width && th >= height {
        return (width, height, rgba);
    }

    // macOS 优先走 Apple Accelerate/vImage NEON+AMX 硬件高质量 Lanczos 缩放 (含预乘 Alpha 保护), 失败或非 macOS 平滑回退 CPU 路径
    if let Some(scaled) = crate::pal::downscale_rgba_accelerated(&rgba, width, height, tw, th) {
        return (tw, th, scaled);
    }

    let has_alpha = has_transparent_pixels(&rgba);
    if !has_alpha {
        let Some(src) = RgbaImage::from_raw(width, height, rgba) else {
            return (width, height, Vec::new());
        };
        let resized = image::imageops::resize(&src, tw, th, image::imageops::FilterType::Lanczos3);
        return (tw, th, resized.into_raw());
    }

    // 对含透明通道截图先转为预乘 Alpha 再缩放, 防止全透明黑色像素向边缘渗色
    let mut premul = rgba;
    for px in premul.as_chunks_mut::<4>().0 {
        let a = u16::from(px[3]);
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        } else if a < 255 {
            px[0] = ((u16::from(px[0]) * a + 127) / 255) as u8;
            px[1] = ((u16::from(px[1]) * a + 127) / 255) as u8;
            px[2] = ((u16::from(px[2]) * a + 127) / 255) as u8;
        }
    }
    let Some(src) = RgbaImage::from_raw(width, height, premul) else {
        return (width, height, Vec::new());
    };
    let mut out =
        image::imageops::resize(&src, tw, th, image::imageops::FilterType::Lanczos3).into_raw();
    for px in out.as_chunks_mut::<4>().0 {
        let a = u16::from(px[3]);
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        } else if a < 255 {
            px[0] = ((u16::from(px[0]) * 255 + a / 2) / a).min(255) as u8;
            px[1] = ((u16::from(px[1]) * 255 + a / 2) / a).min(255) as u8;
            px[2] = ((u16::from(px[2]) * 255 + a / 2) / a).min(255) as u8;
        }
    }
    (tw, th, out)
}

#[inline]
fn blend_1px_pixel(rgba: &mut [u8], p: usize) {
    let luma =
        (u16::from(rgba[p]) * 77 + u16::from(rgba[p + 1]) * 150 + u16::from(rgba[p + 2]) * 29) >> 8;
    let (tr, tg, tb, mix) = if luma > 142 {
        (46_u16, 48_u16, 56_u16, 98_u16)
    } else {
        (226_u16, 230_u16, 238_u16, 86_u16)
    };
    let inv = 255 - mix;
    rgba[p] = ((u16::from(rgba[p]) * inv + tr * mix + 127) / 255) as u8;
    rgba[p + 1] = ((u16::from(rgba[p + 1]) * inv + tg * mix + 127) / 255) as u8;
    rgba[p + 2] = ((u16::from(rgba[p + 2]) * inv + tb * mix + 127) / 255) as u8;
}

/// 为导出的 RGBA8 截图外围轮廓绘制细腻自适应 1px 描边 (透明抠图按不透明外缘像素精准描边, 零堆分配).
pub fn apply_1px_border_rgba(width: u32, height: u32, rgba: &mut [u8]) {
    if width < 2 || height < 2 {
        return;
    }
    let w = width as usize;
    let h = height as usize;
    let Some(expected) = w.checked_mul(h).and_then(|n| n.checked_mul(4)) else {
        return;
    };
    if rgba.len() != expected {
        return;
    }

    if rgba.as_chunks::<4>().0.iter().all(|px| px[3] >= 16) {
        for x in 0..w {
            blend_1px_pixel(rgba, x * 4);
            blend_1px_pixel(rgba, ((h - 1) * w + x) * 4);
        }
        for y in 1..h.saturating_sub(1) {
            blend_1px_pixel(rgba, (y * w) * 4);
            blend_1px_pixel(rgba, (y * w + (w - 1)) * 4);
        }
        return;
    }

    // 修改 RGB 不会影响 alpha >= 16 判定, 直接行序原地判断零堆分配
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let idx = row + x;
            if rgba[idx * 4 + 3] < 16 {
                continue;
            }
            let perimeter = x == 0
                || y == 0
                || x + 1 == w
                || y + 1 == h
                || rgba[(idx - 1) * 4 + 3] < 16
                || rgba[(idx + 1) * 4 + 3] < 16
                || rgba[(idx - w) * 4 + 3] < 16
                || rgba[(idx + w) * 4 + 3] < 16;
            if perimeter {
                blend_1px_pixel(rgba, idx * 4);
            }
        }
    }
}

/// 内核零压缩快速标准 PNG 编码 (不依赖 `oxipng`, 供默认复制/常规保存/缩略图/外部插件临时文件使用).
/// macOS 优先直调 Apple `ImageIO` (`CGImageDestination` 硬件 SIMD zlib/filter, 4K ~73ms), 失败或非 macOS 回退 `PngEncoder`.
pub fn encode_fast_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    validate_rgba_dimensions(width, height, rgba)?;
    #[cfg(target_os = "macos")]
    {
        if let Ok(bytes) = crate::pal::macos::encode_fast_png_macos(width, height, rgba) {
            return Ok(bytes);
        }
    }
    let mut out = Vec::new();
    let encoder = PngEncoder::new(&mut out);
    encoder
        .write_image(rgba, width, height, ExtendedColorType::Rgba8)
        .map_err(|e| format!("PNG encode failed: {e}"))?;
    Ok(out)
}

/// 内核标准快速图像编码 (不执行重度无损压缩优化; 当 `builtin.optimize` 未启用时作为平滑回退通道).
pub fn encode_standard_image(
    width: u32,
    height: u32,
    rgba: &[u8],
    format: OutputFormat,
) -> Result<Vec<u8>, String> {
    validate_rgba_dimensions(width, height, rgba)?;
    match format {
        OutputFormat::Png => encode_fast_png(width, height, rgba),
        OutputFormat::Webp => encode_webp_preset(width, height, rgba, 0, 25.0),
        OutputFormat::Avif => encode_avif_preset(width, height, rgba, 9),
    }
}

/// 按插件边界统一导出: 启用了导出优化插件时交由插件执行无损优化, 否则回退至内核标准快速编码.
pub fn encode_with_optional_plugin(
    width: u32,
    height: u32,
    rgba: &[u8],
    format: OutputFormat,
    optimizer: Option<&dyn ExportOptimizePlugin>,
) -> Result<Vec<u8>, String> {
    if let Some(plugin) = optimizer {
        plugin.encode_optimized(width, height, rgba, format)
    } else {
        encode_standard_image(width, height, rgba, format)
    }
}

pub(crate) fn validate_rgba_dimensions(width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("image dimensions must be non-zero".to_string());
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "image byte size overflow".to_string())?;
    if rgba.len() != expected {
        return Err(format!(
            "RGBA length mismatch: expected {expected}, got {}",
            rgba.len()
        ));
    }
    Ok(())
}

pub(crate) fn has_transparent_pixels(rgba: &[u8]) -> bool {
    rgba.as_chunks::<4>().0.iter().any(|px| px[3] < 255)
}

pub(crate) fn encode_webp_preset(
    width: u32,
    height: u32,
    rgba: &[u8],
    method: i32,
    quality: f32,
) -> Result<Vec<u8>, String> {
    let mut config =
        webp::WebPConfig::new().map_err(|()| "failed to initialize WebPConfig".to_string())?;
    config.lossless = 1;
    config.exact = 1;
    config.alpha_compression = 0;
    config.method = method;
    config.quality = quality;
    config.thread_level = 1;

    let enc = webp::Encoder::from_rgba(rgba, width, height);
    let mem = enc
        .encode_advanced(&config)
        .map_err(|e| format!("WebP lossless encode failed: {e:?}"))?;
    Ok(mem.to_vec())
}

struct AvifImageGuard(*mut avif::avifImage);
impl Drop for AvifImageGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` 由 `avifImageCreate` / `avifImageCreateEmpty` 创建并唯一拥有.
            unsafe { avif::avifImageDestroy(self.0) };
        }
    }
}

struct AvifEncoderGuard(*mut avif::avifEncoder);
impl Drop for AvifEncoderGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` 由 `avifEncoderCreate` 创建并唯一拥有.
            unsafe { avif::avifEncoderDestroy(self.0) };
        }
    }
}

struct AvifRWDataGuard(avif::avifRWData);
impl Drop for AvifRWDataGuard {
    fn drop(&mut self) {
        if !self.0.data.is_null() {
            // SAFETY: `self.0` 由 `avifEncoderWrite` 填充且唯一拥有堆缓冲区.
            unsafe { avif::avifRWDataFree(&raw mut self.0) };
        }
    }
}

fn avif_err_str(res: avif::avifResult) -> String {
    // SAFETY: `avifResultToString` 返回静态只读 C 字符串指针.
    let ptr = unsafe { avif::avifResultToString(res) };
    if ptr.is_null() {
        format!("avifResult({res})")
    } else {
        // SAFETY: 静态字符串以 NUL 结尾.
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    }
}

pub(crate) fn encode_avif_preset(
    width: u32,
    height: u32,
    rgba: &[u8],
    speed: i32,
) -> Result<Vec<u8>, String> {
    validate_rgba_dimensions(width, height, rgba)?;
    let row_bytes = width
        .checked_mul(4)
        .ok_or_else(|| "AVIF rowBytes overflow".to_string())?;

    // SAFETY: 按 `libavif` C ABI 规范分配 `avifImage`、`avifEncoder` 与输出缓冲区, 并通过 `Drop` 守卫保证零泄漏.
    unsafe {
        let raw_img = avif::avifImageCreate(width, height, 8, avif::AVIF_PIXEL_FORMAT_YUV444);
        if raw_img.is_null() {
            return Err("avifImageCreate returned null".to_string());
        }
        let img = AvifImageGuard(raw_img);
        (*img.0).yuvRange = avif::AVIF_RANGE_FULL;
        (*img.0).colorPrimaries = avif::AVIF_COLOR_PRIMARIES_BT709 as u16;
        (*img.0).transferCharacteristics = avif::AVIF_TRANSFER_CHARACTERISTICS_SRGB as u16;
        (*img.0).matrixCoefficients = avif::AVIF_MATRIX_COEFFICIENTS_IDENTITY as u16;

        let mut rgb = avif::avifRGBImage::default();
        avif::avifRGBImageSetDefaults(&raw mut rgb, img.0);
        rgb.format = avif::AVIF_RGB_FORMAT_RGBA;
        rgb.depth = 8;
        rgb.pixels = rgba.as_ptr().cast_mut();
        rgb.rowBytes = row_bytes;

        let conv_res = avif::avifImageRGBToYUV(img.0, &raw const rgb);
        if conv_res != avif::AVIF_RESULT_OK {
            return Err(format!(
                "avifImageRGBToYUV failed: {}",
                avif_err_str(conv_res)
            ));
        }

        let raw_enc = avif::avifEncoderCreate();
        if raw_enc.is_null() {
            return Err("avifEncoderCreate returned null".to_string());
        }
        let enc = AvifEncoderGuard(raw_enc);
        (*enc.0).quality = avif::AVIF_QUALITY_LOSSLESS as i32;
        (*enc.0).qualityAlpha = avif::AVIF_QUALITY_LOSSLESS as i32;
        (*enc.0).speed = speed;
        (*enc.0).maxThreads = i32::try_from(rayon::current_num_threads().clamp(1, 8)).unwrap_or(4);

        let mut out = AvifRWDataGuard(avif::avifRWData::default());
        let enc_res = avif::avifEncoderWrite(enc.0, img.0, &raw mut out.0);
        if enc_res != avif::AVIF_RESULT_OK {
            return Err(format!(
                "avifEncoderWrite failed: {}",
                avif_err_str(enc_res)
            ));
        }
        if out.0.data.is_null() || out.0.size == 0 {
            return Err("avifEncoderWrite produced empty output".to_string());
        }
        Ok(std::slice::from_raw_parts(out.0.data, out.0.size).to_vec())
    }
}

#[cfg(test)]
pub(crate) fn decode_avif_rgba_for_test(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    struct AvifDecoderGuard(*mut avif::avifDecoder);
    impl Drop for AvifDecoderGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` 由 `avifDecoderCreate` 创建并唯一拥有.
                unsafe { avif::avifDecoderDestroy(self.0) };
            }
        }
    }

    struct AvifRgbPixelsGuard(avif::avifRGBImage);
    impl Drop for AvifRgbPixelsGuard {
        fn drop(&mut self) {
            if !self.0.pixels.is_null() {
                // SAFETY: `self.0.pixels` 由 `avifRGBImageAllocatePixels` 分配并唯一拥有.
                unsafe { avif::avifRGBImageFreePixels(&raw mut self.0) };
            }
        }
    }

    // SAFETY: 测试内按 `libavif` 解码规范构造只读内存输入并释放所有分配.
    unsafe {
        let dec = AvifDecoderGuard(avif::avifDecoderCreate());
        assert!(!dec.0.is_null());
        let img = AvifImageGuard(avif::avifImageCreateEmpty());
        assert!(!img.0.is_null());
        let res = avif::avifDecoderReadMemory(dec.0, img.0, bytes.as_ptr(), bytes.len());
        assert_eq!(res, avif::AVIF_RESULT_OK, "{}", avif_err_str(res));

        let mut rgb = avif::avifRGBImage::default();
        avif::avifRGBImageSetDefaults(&raw mut rgb, img.0);
        rgb.format = avif::AVIF_RGB_FORMAT_RGBA;
        rgb.depth = 8;
        let alloc_res = avif::avifRGBImageAllocatePixels(&raw mut rgb);
        assert_eq!(alloc_res, avif::AVIF_RESULT_OK);
        let mut rgb_guard = AvifRgbPixelsGuard(rgb);
        let yuv_res = avif::avifImageYUVToRGB(img.0, &raw mut rgb_guard.0);
        assert_eq!(yuv_res, avif::AVIF_RESULT_OK, "{}", avif_err_str(yuv_res));

        let w = rgb_guard.0.width;
        let h = rgb_guard.0.height;
        let row_bytes = rgb_guard.0.rowBytes as usize;
        let cap = (w as usize)
            .checked_mul(h as usize)
            .and_then(|n| n.checked_mul(4))
            .expect("test RGBA buffer size overflow");
        let mut out = Vec::with_capacity(cap);
        let src_ptr = rgb_guard.0.pixels;
        for y in 0..h as usize {
            let row = std::slice::from_raw_parts(src_ptr.add(y * row_bytes), (w * 4) as usize);
            out.extend_from_slice(row);
        }
        (w, h, out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::optimize::{LosslessLevel, OptimizePlugin};

    #[test]
    fn retina_downscale_halves_2x_preserves_alpha_and_skips_1x() {
        let (w, h) = (200_u32, 120_u32);
        let mut rgba = vec![0_u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                let inside = (x > 30 && x < 170) && (y > 20 && y < 100);
                if inside {
                    rgba[idx] = 240;
                    rgba[idx + 1] = 245;
                    rgba[idx + 2] = 250;
                    rgba[idx + 3] = 255;
                }
            }
        }
        let (w1, h1, out1) = downscale_retina_if_enabled(w, h, rgba.clone(), 1.0, true);
        assert_eq!((w1, h1), (200, 120));
        assert_eq!(out1, rgba);

        let (w_off, h_off, _) = downscale_retina_if_enabled(w, h, rgba.clone(), 2.0, false);
        assert_eq!((w_off, h_off), (200, 120));

        let (w2, h2, out2) = downscale_retina_if_enabled(w, h, rgba, 2.0, true);
        assert_eq!((w2, h2), (100, 60));
        assert_eq!(out2.len(), 100 * 60 * 4);
        // 透明角落保持零 RGB 零 Alpha, 内部中心保持白亮不发灰
        assert_eq!(&out2[0..4], &[0, 0, 0, 0]);
        let mid_idx = ((30 * 100 + 50) * 4) as usize;
        assert_eq!(out2[mid_idx + 3], 255);
        assert!(out2[mid_idx] >= 235);
    }

    #[test]
    fn one_px_border_draws_perimeter_without_altering_interior() {
        let (w, h) = (16_u32, 16_u32);
        let mut rgba = vec![240_u8; (w * h * 4) as usize];
        for px in rgba.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        apply_1px_border_rgba(w, h, &mut rgba);
        assert!(rgba[0] < 200);
        let center = ((8 * w + 8) * 4) as usize;
        assert_eq!(&rgba[center..center + 4], &[240, 240, 240, 255]);
    }

    #[test]
    fn encode_with_optional_plugin_falls_back_cleanly_when_disabled() {
        let (w, h) = (64_u32, 48_u32);
        let mut rgba = vec![0_u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                rgba[idx] = if (x / 8 + y / 8) % 2 == 0 { 24 } else { 220 };
                rgba[idx + 1] = 128;
                rgba[idx + 2] = 240;
                rgba[idx + 3] = 255;
            }
        }
        let standard = encode_with_optional_plugin(w, h, &rgba, OutputFormat::Png, None)
            .expect("kernel standard fallback");
        let plugin = OptimizePlugin::new(LosslessLevel::Balanced);
        let optimized = encode_with_optional_plugin(w, h, &rgba, OutputFormat::Png, Some(&plugin))
            .expect("plugin optimized encode");

        assert!(optimized.len() <= standard.len());
        let dec_std = image::load_from_memory(&standard)
            .expect("decode standard png")
            .to_rgba8();
        let dec_opt = image::load_from_memory(&optimized)
            .expect("decode optimized png")
            .to_rgba8();
        assert_eq!(dec_std.as_raw().as_slice(), rgba.as_slice());
        assert_eq!(dec_opt.as_raw().as_slice(), rgba.as_slice());
    }

    #[test]
    fn encode_avif_preset_rejects_zero_short_and_overflow_buffers() {
        assert!(encode_avif_preset(0, 10, &[], 6).is_err());
        assert!(encode_avif_preset(10, 0, &[], 6).is_err());
        assert!(encode_avif_preset(4, 4, &[0_u8; 4 * 4 * 4 - 1], 6).is_err());
        assert!(encode_avif_preset(u32::MAX, u32::MAX, &[0_u8; 16], 6).is_err());
    }
}
