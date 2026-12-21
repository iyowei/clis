#![allow(unsafe_code)]

#[cfg(any(target_os = "macos", test))]
use std::borrow::Cow;

use crate::coords::PhysicalRect;
use crate::i18n::Locale;

/// 超过此物理边长时先按面积均值下采样至多 2560px, 兼顾小号 CJK 文字召回率与后台推理耗时.
const MAX_DETECT_DIM_PX: u32 = 2560;
/// `recognize_text_local` 全图文字识别保留更高分辨率上限, 保护密集小字截图精度.
#[cfg(target_os = "macos")]
const MAX_RECOGNIZE_DIM_PX: u32 = 3200;
/// 过小裁切图 (短边 < 120px) 在送入 Vision 前先 2x 双线性放大以提升小号字体召回率.
#[cfg(any(target_os = "macos", test))]
const MIN_UPSCALE_SHORT_SIDE_PX: u32 = 120;
/// 放大后的长边上限, 避免极细长选区占用过多内存.
#[cfg(any(target_os = "macos", test))]
const MAX_UPSCALE_LONG_SIDE_PX: u32 = 2560;
/// 送入 Vision 前四周补齐的边缘背景留白 (像素), 防止贴边文字被裁切漏检.
#[cfg(any(target_os = "macos", test))]
const VISION_BORDER_PAD_PX: u32 = 16;
/// 触发 2D 重叠分块识别的物理边长阈值 (高于此尺寸时 Vision 内部缩放会漏检 4K/5K 12pt Retina 小字).
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const VISION_TILE_TRIGGER_DIM_PX: u32 = 1800;
/// 2D 分块单块最大边长 (兼顾 100% 12pt Retina 召回与单块 ~150ms 耗时).
#[cfg(any(target_os = "macos", test))]
const VISION_TILE_MAX_DIM_PX: u32 = 1600;
/// 相邻分块重叠带 (像素), 防止跨缝字符或行被腰斩.
#[cfg(any(target_os = "macos", test))]
const VISION_TILE_OVERLAP_PX: u32 = 96;
/// 像素墨迹前景对比阈值 (兼容抗锯齿暗色注释与低对比度标点).
#[cfg(any(target_os = "macos", test))]
const INK_RGB_DIFF_THRESHOLD: u8 = 26;
#[cfg(not(target_os = "macos"))]
const INK_GRAY_DIFF_THRESHOLD: u8 = 24;

/// 本地离线文字行物理包围盒 (以选区左上角为原点, 物理像素坐标).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextLineBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl TextLineBox {
    #[inline]
    #[must_use]
    pub const fn right(self) -> f32 {
        self.x + self.w
    }

    #[inline]
    #[must_use]
    pub const fn bottom(self) -> f32 {
        self.y + self.h
    }

    #[inline]
    #[must_use]
    pub const fn mid_y(self) -> f32 {
        self.y + self.h * 0.5
    }
}

/// 100% 本地离线检测图像中的文字行包围盒 (macOS 走神经 `VNRecognizeTextRequest` 精准行检测, 严禁任何网络请求).
#[cfg_attr(any(not(test), not(target_os = "macos")), allow(dead_code))]
#[must_use]
pub fn detect_text_lines_local(
    width: u32,
    height: u32,
    rgba: &[u8],
    locale: Locale,
) -> Vec<TextLineBox> {
    if width < 8 || height < 8 {
        return Vec::new();
    }
    let Some(expected) = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
    else {
        return Vec::new();
    };
    if rgba.len() != expected {
        return Vec::new();
    }

    #[cfg(target_os = "macos")]
    {
        detect_text_lines_from_view(
            RgbView::Rgba {
                data: rgba,
                width,
                height,
            },
            locale,
        )
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = locale;
        let gray: Vec<u8> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|px| {
                ((u16::from(px[0]) * 77 + u16::from(px[1]) * 150 + u16::from(px[2]) * 29) >> 8)
                    as u8
            })
            .collect();
        detect_text_lines_from_luma_projection(width, height, &gray)
    }
}

/// 直接从只读 `0xFFRRGGBB` 画布缓存按选区裁剪并探测文字行 (支持后台线程并行运行, macOS 保留全彩 RGB 对比度).
#[must_use]
pub fn detect_text_lines_from_argb_crop(
    orig_argb: &[u32],
    stride_px: u32,
    crop: PhysicalRect,
    locale: Locale,
) -> Vec<TextLineBox> {
    if crop.w < 8 || crop.h < 8 || stride_px == 0 {
        return Vec::new();
    }
    let x0 = usize::try_from(crop.x.max(0)).unwrap_or(0);
    let y0 = usize::try_from(crop.y.max(0)).unwrap_or(0);
    let cw = crop.w as usize;
    let ch = crop.h as usize;
    let stride = stride_px as usize;
    let Some(end_x) = x0.checked_add(cw) else {
        return Vec::new();
    };
    let Some(end_y) = y0.checked_add(ch) else {
        return Vec::new();
    };
    let Some(required_len) = end_y.checked_mul(stride) else {
        return Vec::new();
    };
    if end_x > stride || required_len > orig_argb.len() {
        return Vec::new();
    }

    #[cfg(target_os = "macos")]
    {
        detect_text_lines_from_view(
            RgbView::ArgbCrop {
                data: orig_argb,
                stride,
                x0,
                y0,
                width: crop.w,
                height: crop.h,
            },
            locale,
        )
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = locale;
        let Some(pixel_count) = cw.checked_mul(ch) else {
            return Vec::new();
        };
        let mut gray = Vec::with_capacity(pixel_count);
        for row in 0..ch {
            let start = (y0 + row) * stride + x0;
            for &px in &orig_argb[start..start + cw] {
                let r = (px >> 16) & 0xff;
                let g = (px >> 8) & 0xff;
                let b = px & 0xff;
                gray.push(((r * 77 + g * 150 + b * 29) >> 8) as u8);
            }
        }
        detect_text_lines_from_luma_projection(crop.w, crop.h, &gray)
    }
}

mod image_prep;
#[cfg(target_os = "macos")]
mod mac_vision;
mod postprocess;
#[cfg(test)]
mod tests;

use image_prep::*;
#[cfg(target_os = "macos")]
use mac_vision::{detect_text_lines_macos_vision_view, recognize_text_macos_vision};
use postprocess::*;

#[cfg(target_os = "macos")]
fn detect_text_lines_from_view(view: RgbView<'_>, locale: Locale) -> Vec<TextLineBox> {
    let raw_fragments = detect_text_lines_macos_vision_view(view, locale).unwrap_or_default();
    let probe = |x0: f32, x1: f32, mid_y: f32, ref_h: f32| {
        has_text_ink_in_gap_view(view, x0, x1, mid_y, ref_h)
    };
    let mut merged = merge_same_line_fragments(raw_fragments, Some(&probe));
    refine_line_vertical_ink_view(&mut merged, view);
    normalize_line_heights(&mut merged, view.height() as f32);
    extend_boxes_to_adjacent_ink_view(&mut merged, view);
    merged
}

#[cfg(not(target_os = "macos"))]
fn detect_text_lines_from_luma_projection(
    width: u32,
    height: u32,
    gray: &[u8],
) -> Vec<TextLineBox> {
    let max_dim = width.max(height);
    let (det_w, det_h, downscaled);
    let det_buf: &[u8] = if max_dim > MAX_DETECT_DIM_PX {
        let scale = f64::from(MAX_DETECT_DIM_PX) / f64::from(max_dim);
        det_w = (f64::from(width) * scale).round().max(8.0) as u32;
        det_h = (f64::from(height) * scale).round().max(8.0) as u32;
        downscaled = downscale_gray_area(width, height, gray, det_w, det_h);
        &downscaled
    } else {
        det_w = width;
        det_h = height;
        gray
    };
    let raw_lines = detect_text_lines_projection_gray(det_w, det_h, det_buf, width, height);
    let fragments = raw_lines
        .into_iter()
        .map(|rect| DetectedFragment { rect, strong: true })
        .collect();
    let probe = |x0: f32, x1: f32, mid_y: f32, ref_h: f32| {
        has_text_ink_in_gap_gray(gray, width, height, x0, x1, mid_y, ref_h)
    };
    let mut merged = merge_same_line_fragments(fragments, Some(&probe));
    refine_line_vertical_ink_gray(&mut merged, gray, width, height);
    normalize_line_heights(&mut merged, height as f32);
    extend_boxes_to_adjacent_ink_gray(&mut merged, gray, width, height);
    merged
}

/// 100% 本地离线 OCR 文字识别 (macOS 调用原生 `Vision.framework` `VNRecognizeTextRequest`, 严禁任何网络请求).
pub fn recognize_text_local(
    width: u32,
    height: u32,
    rgba: &[u8],
    locale: Locale,
) -> Result<String, String> {
    if width == 0 || height == 0 {
        return Err("image dimensions must be non-zero".to_string());
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "image size overflow".to_string())?;
    if rgba.len() != expected {
        return Err(format!(
            "RGBA buffer mismatch: expected {expected}, got {}",
            rgba.len()
        ));
    }

    #[cfg(target_os = "macos")]
    {
        recognize_text_macos_vision(width, height, rgba, locale)
    }
    #[cfg(not(target_os = "macos"))]
    {
        recognize_text_local_tesseract(width, height, rgba, locale)
    }
}

#[cfg(target_os = "macos")]
fn recognition_language_tags(locale: Locale) -> Vec<&'static str> {
    match locale {
        Locale::ZhCn => vec!["zh-Hans", "zh-Hant", "en-US"],
        Locale::ZhHk | Locale::ZhMo => vec!["zh-Hant", "zh-Hans", "en-US"],
        Locale::Ja => vec!["ja-JP", "en-US"],
        Locale::Ko | Locale::KoKp => vec!["ko-KR", "en-US"],
        Locale::Fr => vec!["fr-FR", "en-US"],
        Locale::Ru => vec!["ru-RU", "en-US"],
        Locale::Ar => vec!["ar-SA", "en-US"],
        Locale::Fa => vec!["fa-IR", "ar-SA", "en-US"],
        Locale::He => vec!["he-IL", "en-US"],
        Locale::Tr => vec!["tr-TR", "en-US"],
        Locale::En => vec!["en-US", "zh-Hans"],
    }
}

#[cfg(not(target_os = "macos"))]
fn recognize_text_local_tesseract(
    width: u32,
    height: u32,
    rgba: &[u8],
    locale: Locale,
) -> Result<String, String> {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    const MAX_TESSERACT_OUT_BYTES: u64 = 4 * 1024 * 1024;
    const TESSERACT_TIMEOUT: Duration = Duration::from_secs(20);

    let png_bytes = crate::export::encode_fast_png(width, height, rgba)?;
    let lang = match locale {
        Locale::ZhCn => "chi_sim+eng",
        Locale::ZhHk | Locale::ZhMo => "chi_tra+eng",
        Locale::Ja => "jpn+eng",
        Locale::Ko | Locale::KoKp => "kor+eng",
        _ => "eng",
    };
    let mut child = Command::new("tesseract")
        .args(["stdin", "stdout", "-l", lang, "--psm", "6"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| {
            "Local offline OCR requires `tesseract` installed on this system".to_string()
        })?;
    // 独立线程异步写 stdin + 有界读取 stdout/stderr + 超时强杀, 防止大图管道死锁或无限输出
    if let Some(mut stdin) = child.stdin.take() {
        std::thread::spawn(move || {
            let _ = stdin.write_all(&png_bytes);
        });
    }
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_reader = std::thread::spawn(move || -> Vec<u8> {
        let mut buf = Vec::new();
        if let Some(pipe) = stdout_pipe {
            let _ = pipe.take(MAX_TESSERACT_OUT_BYTES).read_to_end(&mut buf);
        }
        buf
    });
    let stderr_reader = std::thread::spawn(move || -> Vec<u8> {
        let mut buf = Vec::new();
        if let Some(pipe) = stderr_pipe {
            let _ = pipe.take(65_536).read_to_end(&mut buf);
        }
        buf
    });

    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if started.elapsed() >= TESSERACT_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("tesseract OCR timed out".to_string());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(15)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("tesseract failed: {e}"));
            }
        }
    };
    let stdout_buf = stdout_reader.join().unwrap_or_default();
    let stderr_buf = stderr_reader.join().unwrap_or_default();
    if !status.success() {
        return Err(String::from_utf8_lossy(&stderr_buf).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&stdout_buf).trim().to_string())
}
