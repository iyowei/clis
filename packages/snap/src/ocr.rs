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

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy)]
enum RgbView<'a> {
    Rgba {
        data: &'a [u8],
        width: u32,
        height: u32,
    },
    ArgbCrop {
        data: &'a [u32],
        stride: usize,
        x0: usize,
        y0: usize,
        width: u32,
        height: u32,
    },
}

#[cfg(any(target_os = "macos", test))]
impl RgbView<'_> {
    #[inline]
    fn width(&self) -> u32 {
        match *self {
            Self::Rgba { width, .. } | Self::ArgbCrop { width, .. } => width,
        }
    }

    #[inline]
    fn height(&self) -> u32 {
        match *self {
            Self::Rgba { height, .. } | Self::ArgbCrop { height, .. } => height,
        }
    }

    #[inline]
    fn is_known_opaque(&self) -> bool {
        matches!(self, Self::ArgbCrop { .. })
    }

    fn is_valid(&self) -> bool {
        match *self {
            Self::Rgba {
                data,
                width,
                height,
            } => (width as usize)
                .checked_mul(height as usize)
                .and_then(|n| n.checked_mul(4))
                .is_some_and(|need| data.len() >= need),
            Self::ArgbCrop {
                data,
                stride,
                x0,
                y0,
                width,
                height,
            } => {
                x0.checked_add(width as usize)
                    .is_some_and(|end_x| end_x <= stride)
                    && y0
                        .checked_add(height as usize)
                        .and_then(|end_y| end_y.checked_mul(stride))
                        .is_some_and(|need| data.len() >= need)
            }
        }
    }

    #[inline]
    fn rgba_at(&self, x: usize, y: usize) -> [u8; 4] {
        match *self {
            Self::Rgba { data, width, .. } => {
                let off = (y * (width as usize) + x) * 4;
                [data[off], data[off + 1], data[off + 2], data[off + 3]]
            }
            Self::ArgbCrop {
                data,
                stride,
                x0,
                y0,
                ..
            } => {
                let px = data[(y0 + y) * stride + x0 + x];
                [
                    ((px >> 16) & 0xff) as u8,
                    ((px >> 8) & 0xff) as u8,
                    (px & 0xff) as u8,
                    255,
                ]
            }
        }
    }

    #[inline]
    fn rgb_at(&self, x: usize, y: usize) -> [u8; 3] {
        match *self {
            Self::Rgba { data, width, .. } => {
                let off = (y * (width as usize) + x) * 4;
                [data[off], data[off + 1], data[off + 2]]
            }
            Self::ArgbCrop {
                data,
                stride,
                x0,
                y0,
                ..
            } => {
                let px = data[(y0 + y) * stride + x0 + x];
                [
                    ((px >> 16) & 0xff) as u8,
                    ((px >> 8) & 0xff) as u8,
                    (px & 0xff) as u8,
                ]
            }
        }
    }

    fn copy_row_rgba_into(&self, y: usize, x0: usize, count: usize, dst: &mut [u8]) {
        match *self {
            Self::Rgba { data, width, .. } => {
                let src = (y * (width as usize) + x0) * 4;
                dst.copy_from_slice(&data[src..src + count * 4]);
            }
            Self::ArgbCrop {
                data,
                stride,
                x0: crop_x0,
                y0: crop_y0,
                ..
            } => {
                let start = (crop_y0 + y) * stride + crop_x0 + x0;
                let src_row = &data[start..start + count];
                for (out_px, &px) in dst.as_chunks_mut::<4>().0.iter_mut().zip(src_row) {
                    *out_px = [
                        ((px >> 16) & 0xff) as u8,
                        ((px >> 8) & 0xff) as u8,
                        (px & 0xff) as u8,
                        255,
                    ];
                }
            }
        }
    }

    fn extract_tile_rgba(&self, tx: u32, ty: u32, tw: u32, th: u32) -> Vec<u8> {
        let tw_usize = tw as usize;
        let th_usize = th as usize;
        let row_bytes = tw_usize * 4;
        let mut out = vec![0_u8; row_bytes * th_usize];
        for r in 0..th_usize {
            let dst = &mut out[r * row_bytes..(r + 1) * row_bytes];
            self.copy_row_rgba_into((ty as usize) + r, tx as usize, tw_usize, dst);
        }
        out
    }

    fn tile_has_transparency(&self, tx: u32, ty: u32, tw: u32, th: u32) -> bool {
        match *self {
            Self::ArgbCrop { .. } => false,
            Self::Rgba { data, width, .. } => {
                let stride = (width as usize) * 4;
                let x_byte = (tx as usize) * 4;
                let row_bytes = (tw as usize) * 4;
                for r in 0..(th as usize) {
                    let start = ((ty as usize) + r) * stride + x_byte;
                    if data[start..start + row_bytes]
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|px| px[3] < 255)
                    {
                        return true;
                    }
                }
                false
            }
        }
    }
}

#[cfg(any(target_os = "macos", test))]
struct MedianScratch {
    rs: Vec<u8>,
    gs: Vec<u8>,
    bs: Vec<u8>,
}

#[cfg(any(target_os = "macos", test))]
impl MedianScratch {
    fn with_capacity(cap: usize) -> Self {
        Self {
            rs: Vec::with_capacity(cap),
            gs: Vec::with_capacity(cap),
            bs: Vec::with_capacity(cap),
        }
    }

    fn clear(&mut self) {
        self.rs.clear();
        self.gs.clear();
        self.bs.clear();
    }

    fn finish_median(&mut self) -> Option<[u8; 3]> {
        if self.rs.is_empty() {
            return None;
        }
        self.rs.sort_unstable();
        self.gs.sort_unstable();
        self.bs.sort_unstable();
        let mid = self.rs.len() / 2;
        Some([self.rs[mid], self.gs[mid], self.bs[mid]])
    }
}

/// 校验传入 CoreGraphics / Vision FFI 边界的 RGBX8 尺寸与字节缓冲长度, 防止溢出或越界读.
#[cfg(any(target_os = "macos", test))]
fn validate_vision_rgbx_bounds(
    width: u32,
    height: u32,
    buf_len: usize,
) -> Result<(usize, usize), String> {
    if width == 0 || height == 0 {
        return Err("Vision RGBX dimensions must be non-zero".to_string());
    }
    let row_bytes = (width as usize)
        .checked_mul(4)
        .ok_or_else(|| "Vision RGBX row_bytes overflow".to_string())?;
    let expected = row_bytes
        .checked_mul(height as usize)
        .ok_or_else(|| "Vision RGBX buffer size overflow".to_string())?;
    if buf_len < expected {
        return Err(format!(
            "Vision RGBX buffer too small: expected at least {expected} bytes, got {buf_len}"
        ));
    }
    Ok((row_bytes, expected))
}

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

#[cfg(any(target_os = "macos", test))]
struct PreparedRgba {
    width: u32,
    height: u32,
    pad_px: u32,
    scale_x: f64,
    scale_y: f64,
    /// 不透明 RGBX8 缓冲 (`alpha == 255`), 供 CoreGraphics `kCGImageAlphaNoneSkipLast` 零歧义消费.
    rgba: Vec<u8>,
}

#[cfg(any(target_os = "macos", test))]
impl PreparedRgba {
    /// 将 Vision 归一化包围盒 (左下原点, 基于填充后尺寸) 反向映射回原裁切图物理像素坐标 (左上原点).
    fn map_vision_bbox_to_orig(
        &self,
        origin_x: f64,
        origin_y: f64,
        size_w: f64,
        size_h: f64,
        orig_w: u32,
        orig_h: u32,
    ) -> TextLineBox {
        let prep_w = f64::from(self.width);
        let prep_h = f64::from(self.height);
        let pad = f64::from(self.pad_px);
        let vx0 = origin_x * prep_w;
        let vx1 = (origin_x + size_w) * prep_w;
        let vy0 = (1.0 - (origin_y + size_h)) * prep_h;
        let vy1 = (1.0 - origin_y) * prep_h;

        let ow = f64::from(orig_w);
        let oh = f64::from(orig_h);
        let ox0 = ((vx0 - pad) / self.scale_x).clamp(0.0, ow);
        let ox1 = ((vx1 - pad) / self.scale_x).clamp(0.0, ow);
        let oy0 = ((vy0 - pad) / self.scale_y).clamp(0.0, oh);
        let oy1 = ((vy1 - pad) / self.scale_y).clamp(0.0, oh);
        TextLineBox {
            x: ox0 as f32,
            y: oy0 as f32,
            w: (ox1 - ox0).max(0.0) as f32,
            h: (oy1 - oy0).max(0.0) as f32,
        }
    }
}

#[cfg(any(target_os = "macos", test))]
fn sample_edge_median_rgb_tile(view: RgbView<'_>, tx: u32, ty: u32, tw: u32, th: u32) -> [u8; 3] {
    let w = tw as usize;
    let h = th as usize;
    let tx_u = tx as usize;
    let ty_u = ty as usize;
    if w == 0 || h == 0 || !view.is_valid() {
        return [255, 255, 255];
    }
    if tx_u.saturating_add(w) > (view.width() as usize)
        || ty_u.saturating_add(h) > (view.height() as usize)
    {
        return [255, 255, 255];
    }
    let step_x = (w / 64).max(1);
    let step_y = (h / 64).max(1);
    let mut scratch = MedianScratch::with_capacity(256);

    let mut push_px = |x: usize, y: usize| {
        let px = view.rgba_at(tx_u + x, ty_u + y);
        if px[3] >= 240 {
            scratch.rs.push(px[0]);
            scratch.gs.push(px[1]);
            scratch.bs.push(px[2]);
        }
    };

    for x in (0..w).step_by(step_x) {
        push_px(x, 0);
        if h > 1 {
            push_px(x, h - 1);
        }
    }
    for y in (1..h.saturating_sub(1)).step_by(step_y) {
        push_px(0, y);
        if w > 1 {
            push_px(w - 1, y);
        }
    }

    scratch.finish_median().unwrap_or([255, 255, 255])
}

#[cfg(any(target_os = "macos", test))]
fn build_pad_row(pw_usize: usize, bg: [u8; 3]) -> Vec<u8> {
    let fill_px = [bg[0], bg[1], bg[2], 255];
    let mut row = vec![0_u8; pw_usize * 4];
    for dst_px in row.as_chunks_mut::<4>().0 {
        *dst_px = fill_px;
    }
    row
}

#[cfg(any(target_os = "macos", test))]
fn flatten_rgba_to_opaque<'a>(rgba: &'a [u8], bg: [u8; 3]) -> Cow<'a, [u8]> {
    let has_alpha = rgba.as_chunks::<4>().0.iter().any(|px| px[3] < 255);
    if !has_alpha {
        return Cow::Borrowed(rgba);
    }
    let mut out = Vec::with_capacity(rgba.len());
    for px in rgba.as_chunks::<4>().0 {
        let a = u16::from(px[3]);
        if a == 255 {
            out.extend_from_slice(&[px[0], px[1], px[2], 255]);
        } else if a == 0 {
            out.extend_from_slice(&[bg[0], bg[1], bg[2], 255]);
        } else {
            let inv = 255 - a;
            let premul = px[0] <= px[3] && px[1] <= px[3] && px[2] <= px[3];
            let blend = |c: u8, b: u8| -> u8 {
                let fg = if premul {
                    u16::from(c)
                } else {
                    (u16::from(c) * a + 127) / 255
                };
                (fg + (u16::from(b) * inv + 127) / 255).min(255) as u8
            };
            out.extend_from_slice(&[
                blend(px[0], bg[0]),
                blend(px[1], bg[1]),
                blend(px[2], bg[2]),
                255,
            ]);
        }
    }
    Cow::Owned(out)
}

#[cfg(any(target_os = "macos", test))]
fn downscale_rgba_area(src_w: u32, src_h: u32, rgba: &[u8], dst_w: u32, dst_h: u32) -> Vec<u8> {
    let sw = src_w as usize;
    let sh = src_h as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;
    let mut out = vec![255_u8; dw * dh * 4];
    for dy in 0..dh {
        let sy0 = (dy * sh) / dh;
        let sy1 = (((dy + 1) * sh) / dh).max(sy0 + 1).min(sh);
        for dx in 0..dw {
            let sx0 = (dx * sw) / dw;
            let sx1 = (((dx + 1) * sw) / dw).max(sx0 + 1).min(sw);
            let mut sum_r = 0_u32;
            let mut sum_g = 0_u32;
            let mut sum_b = 0_u32;
            let mut cnt = 0_u32;
            for sy in sy0..sy1 {
                let row = sy * sw;
                for sx in sx0..sx1 {
                    let idx = (row + sx) * 4;
                    sum_r += u32::from(rgba[idx]);
                    sum_g += u32::from(rgba[idx + 1]);
                    sum_b += u32::from(rgba[idx + 2]);
                    cnt += 1;
                }
            }
            let c = cnt.max(1);
            let dst = (dy * dw + dx) * 4;
            out[dst] = (sum_r / c) as u8;
            out[dst + 1] = (sum_g / c) as u8;
            out[dst + 2] = (sum_b / c) as u8;
            out[dst + 3] = 255;
        }
    }
    out
}

#[cfg(any(target_os = "macos", test))]
fn upscale_rgba_2x_bilinear(src_w: u32, src_h: u32, rgba: &[u8]) -> (u32, u32, Vec<u8>) {
    let sw = src_w as usize;
    let sh = src_h as usize;
    let dw = sw * 2;
    let dh = sh * 2;
    let mut out = vec![255_u8; dw * dh * 4];
    for dy in 0..dh {
        let fy = ((dy as f32) + 0.5) * 0.5 - 0.5;
        let y0 = (fy.floor().max(0.0) as usize).min(sh - 1);
        let y1 = (y0 + 1).min(sh - 1);
        let wy = (fy - (y0 as f32)).clamp(0.0, 1.0);
        let iwy = 1.0 - wy;
        for dx in 0..dw {
            let fx = ((dx as f32) + 0.5) * 0.5 - 0.5;
            let x0 = (fx.floor().max(0.0) as usize).min(sw - 1);
            let x1 = (x0 + 1).min(sw - 1);
            let wx = (fx - (x0 as f32)).clamp(0.0, 1.0);
            let iwx = 1.0 - wx;

            let i00 = (y0 * sw + x0) * 4;
            let i10 = (y0 * sw + x1) * 4;
            let i01 = (y1 * sw + x0) * 4;
            let i11 = (y1 * sw + x1) * 4;
            let dst = (dy * dw + dx) * 4;

            for ch in 0..3 {
                let top = f32::from(rgba[i00 + ch]) * iwx + f32::from(rgba[i10 + ch]) * wx;
                let bot = f32::from(rgba[i01 + ch]) * iwx + f32::from(rgba[i11 + ch]) * wx;
                out[dst + ch] = (top * iwy + bot * wy).round().clamp(0.0, 255.0) as u8;
            }
            out[dst + 3] = 255;
        }
    }
    (dw as u32, dh as u32, out)
}

#[cfg(any(target_os = "macos", test))]
fn prepare_rgba_for_vision(width: u32, height: u32, rgba: &[u8], max_dim: u32) -> PreparedRgba {
    let bg = sample_edge_median_rgb_tile(
        RgbView::Rgba {
            data: rgba,
            width,
            height,
        },
        0,
        0,
        width,
        height,
    );
    let opaque = flatten_rgba_to_opaque(rgba, bg);

    let max_side = width.max(height);
    let min_side = width.min(height);
    let (scaled_w, scaled_h, scaled_buf): (u32, u32, Cow<'_, [u8]>) = if max_side > max_dim {
        let scale = f64::from(max_dim) / f64::from(max_side);
        let dw = (f64::from(width) * scale).round().max(8.0) as u32;
        let dh = (f64::from(height) * scale).round().max(8.0) as u32;
        let buf = downscale_rgba_area(width, height, &opaque, dw, dh);
        (dw, dh, Cow::Owned(buf))
    } else if min_side < MIN_UPSCALE_SHORT_SIDE_PX
        && max_side.saturating_mul(2) <= MAX_UPSCALE_LONG_SIDE_PX
    {
        let (dw, dh, buf) = upscale_rgba_2x_bilinear(width, height, &opaque);
        (dw, dh, Cow::Owned(buf))
    } else {
        (width, height, opaque)
    };

    let pad = VISION_BORDER_PAD_PX;
    let pw = scaled_w + pad * 2;
    let ph = scaled_h + pad * 2;
    let pw_usize = pw as usize;
    let sw_usize = scaled_w as usize;
    let pad_usize = pad as usize;
    let pad_bytes = pad_usize * 4;
    let src_row_bytes = sw_usize * 4;

    let pad_row = build_pad_row(pw_usize, bg);
    let pad_side = &pad_row[..pad_bytes];
    let mut padded = Vec::with_capacity(pw_usize * (ph as usize) * 4);

    for _ in 0..pad_usize {
        padded.extend_from_slice(&pad_row);
    }
    for row in 0..(scaled_h as usize) {
        padded.extend_from_slice(pad_side);
        let src_start = row * src_row_bytes;
        padded.extend_from_slice(&scaled_buf[src_start..src_start + src_row_bytes]);
        padded.extend_from_slice(pad_side);
    }
    for _ in 0..pad_usize {
        padded.extend_from_slice(&pad_row);
    }

    PreparedRgba {
        width: pw,
        height: ph,
        pad_px: pad,
        scale_x: f64::from(scaled_w) / f64::from(width),
        scale_y: f64::from(scaled_h) / f64::from(height),
        rgba: padded,
    }
}

/// 从只读像素视图直接构建单个 Vision 分块的留白不透明 RGBX8 缓冲:
/// 对于 4K 分块及常规不透明裁切零中间分块拷贝、零逐像素 alpha 扫描, 直接一次写入目标留白缓冲.
#[cfg(any(target_os = "macos", test))]
fn prepare_view_tile_for_vision(
    view: RgbView<'_>,
    tx: u32,
    ty: u32,
    tw: u32,
    th: u32,
    max_dim: u32,
) -> PreparedRgba {
    let max_side = tw.max(th);
    let min_side = tw.min(th);
    let needs_scale = max_side > max_dim
        || (min_side < MIN_UPSCALE_SHORT_SIDE_PX
            && max_side.saturating_mul(2) <= MAX_UPSCALE_LONG_SIDE_PX);

    if !needs_scale && (view.is_known_opaque() || !view.tile_has_transparency(tx, ty, tw, th)) {
        let bg = sample_edge_median_rgb_tile(view, tx, ty, tw, th);
        let pad = VISION_BORDER_PAD_PX;
        let pw = tw + pad * 2;
        let ph = th + pad * 2;
        let pw_usize = pw as usize;
        let tw_usize = tw as usize;
        let th_usize = th as usize;
        let pad_usize = pad as usize;
        let row_bytes = pw_usize * 4;
        let pad_bytes = pad_usize * 4;
        let inner_bytes = tw_usize * 4;

        let pad_row = build_pad_row(pw_usize, bg);
        let pad_side = &pad_row[..pad_bytes];
        let mut padded = vec![0_u8; row_bytes * (ph as usize)];

        for r in 0..pad_usize {
            padded[r * row_bytes..(r + 1) * row_bytes].copy_from_slice(&pad_row);
        }
        for r in 0..th_usize {
            let row_off = (pad_usize + r) * row_bytes;
            padded[row_off..row_off + pad_bytes].copy_from_slice(pad_side);
            view.copy_row_rgba_into(
                (ty as usize) + r,
                tx as usize,
                tw_usize,
                &mut padded[row_off + pad_bytes..row_off + pad_bytes + inner_bytes],
            );
            padded[row_off + pad_bytes + inner_bytes..row_off + row_bytes]
                .copy_from_slice(pad_side);
        }
        for r in 0..pad_usize {
            let dst_start = (pad_usize + th_usize + r) * row_bytes;
            padded[dst_start..dst_start + row_bytes].copy_from_slice(&pad_row);
        }

        return PreparedRgba {
            width: pw,
            height: ph,
            pad_px: pad,
            scale_x: 1.0,
            scale_y: 1.0,
            rgba: padded,
        };
    }

    if let RgbView::Rgba {
        data,
        width,
        height,
    } = view
        && tx == 0
        && ty == 0
        && tw == width
        && th == height
    {
        return prepare_rgba_for_vision(tw, th, data, max_dim);
    }

    let tile_rgba = view.extract_tile_rgba(tx, ty, tw, th);
    prepare_rgba_for_vision(tw, th, &tile_rgba, max_dim)
}

#[cfg(not(target_os = "macos"))]
fn downscale_gray_area(src_w: u32, src_h: u32, gray: &[u8], dst_w: u32, dst_h: u32) -> Vec<u8> {
    let sw = src_w as usize;
    let sh = src_h as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;
    let mut out = vec![0_u8; dw * dh];
    for dy in 0..dh {
        let sy0 = (dy * sh) / dh;
        let sy1 = (((dy + 1) * sh) / dh).max(sy0 + 1).min(sh);
        let dst_row = dy * dw;
        for dx in 0..dw {
            let sx0 = (dx * sw) / dw;
            let sx1 = (((dx + 1) * sw) / dw).max(sx0 + 1).min(sw);
            let mut sum = 0_u32;
            let mut cnt = 0_u32;
            for sy in sy0..sy1 {
                let row = sy * sw;
                for sx in sx0..sx1 {
                    sum += u32::from(gray[row + sx]);
                    cnt += 1;
                }
            }
            out[dst_row + dx] = (sum / cnt.max(1)) as u8;
        }
    }
    out
}

fn weighted_median(mut pairs: Vec<(f32, f32)>) -> f32 {
    if pairs.is_empty() {
        return 0.0;
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let total_w: f32 = pairs.iter().map(|&(_, w)| w.max(0.0)).sum();
    if total_w <= 0.0 {
        return pairs[pairs.len() / 2].0;
    }
    let half = total_w * 0.5;
    let mut acc = 0.0_f32;
    for (idx, &(val, w)) in pairs.iter().enumerate() {
        acc += w.max(0.0);
        if acc >= half {
            if (acc - half).abs() < 1e-4
                && let Some(&(next_val, _)) = pairs.get(idx + 1)
            {
                return (val + next_val) * 0.5;
            }
            return val;
        }
    }
    pairs.last().map_or(0.0, |&(v, _)| v)
}

fn percentile_sorted(sorted: &[f32], q: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    if sorted.len() == 1 {
        return sorted[0];
    }
    let pos = q.clamp(0.0, 1.0) * ((sorted.len() - 1) as f32);
    let lo = (pos.floor() as usize).min(sorted.len() - 1);
    let hi = (lo + 1).min(sorted.len() - 1);
    let frac = pos - (lo as f32);
    sorted[lo] + (sorted[hi] - sorted[lo]) * frac
}

#[cfg(any(target_os = "macos", test))]
fn compute_axis_tiles(len: u32, max_tile: u32, overlap: u32) -> Vec<(u32, u32)> {
    if len <= max_tile {
        return vec![(0, len)];
    }
    let eff_overlap = overlap.min(max_tile / 4);
    let max_step = max_tile.saturating_sub(eff_overlap).max(1);
    let count = len.saturating_sub(eff_overlap).div_ceil(max_step).max(2);
    let total_with_overlaps = len.saturating_add(eff_overlap.saturating_mul(count - 1));
    let tile_len = total_with_overlaps.div_ceil(count).min(max_tile).max(8);
    let step = tile_len.saturating_sub(eff_overlap).max(1);
    let mut spans = Vec::with_capacity(count as usize);
    for i in 0..count {
        let start = if i + 1 == count {
            len.saturating_sub(tile_len)
        } else {
            (i * step).min(len.saturating_sub(tile_len))
        };
        let size = tile_len.min(len.saturating_sub(start));
        if size >= 8 && spans.last().is_none_or(|&(ps, _)| ps != start) {
            spans.push((start, size));
        }
    }
    spans
}

#[cfg(any(target_os = "macos", test))]
fn compute_vision_tile_rects(width: u32, height: u32) -> Vec<(u32, u32, u32, u32)> {
    let xs = compute_axis_tiles(width, VISION_TILE_MAX_DIM_PX, VISION_TILE_OVERLAP_PX);
    let ys = compute_axis_tiles(height, VISION_TILE_MAX_DIM_PX, VISION_TILE_OVERLAP_PX);
    let mut rects = Vec::with_capacity(xs.len() * ys.len());
    for &(ty, th) in &ys {
        for &(tx, tw) in &xs {
            rects.push((tx, ty, tw, th));
        }
    }
    rects
}

#[cfg(test)]
fn crop_rgba_tile(rgba: &[u8], img_w: u32, tx: u32, ty: u32, tw: u32, th: u32) -> Vec<u8> {
    let stride = (img_w as usize) * 4;
    let row_bytes = (tw as usize) * 4;
    let x_byte = (tx as usize) * 4;
    let mut out = Vec::with_capacity(row_bytes * (th as usize));
    for r in 0..(th as usize) {
        let src = ((ty as usize) + r) * stride + x_byte;
        out.extend_from_slice(&rgba[src..src + row_bytes]);
    }
    out
}

#[cfg(any(target_os = "macos", test))]
fn box_overlap_metrics(a: TextLineBox, b: TextLineBox) -> (f32, f32) {
    let ix0 = a.x.max(b.x);
    let iy0 = a.y.max(b.y);
    let ix1 = a.right().min(b.right());
    let iy1 = a.bottom().min(b.bottom());
    let iw = (ix1 - ix0).max(0.0);
    let ih = (iy1 - iy0).max(0.0);
    let inter = iw * ih;
    if inter <= 0.0 {
        return (0.0, 0.0);
    }
    let area_a = (a.w * a.h).max(1.0);
    let area_b = (b.w * b.h).max(1.0);
    let union = (area_a + area_b - inter).max(1.0);
    let min_area = area_a.min(area_b).max(1.0);
    (inter / union, inter / min_area)
}

#[cfg(any(target_os = "macos", test))]
fn dedup_overlapping_fragments(mut frags: Vec<DetectedFragment>) -> Vec<DetectedFragment> {
    if frags.len() < 2 {
        return frags;
    }
    frags.sort_by(|a, b| {
        b.strong
            .cmp(&a.strong)
            .then_with(|| (b.rect.w * b.rect.h).total_cmp(&(a.rect.w * a.rect.h)))
    });
    let mut kept: Vec<DetectedFragment> = Vec::with_capacity(frags.len());
    for f in frags {
        let dup = kept.iter().any(|k| {
            let (iou, contain) = box_overlap_metrics(k.rect, f.rect);
            iou > 0.55 || contain >= 0.85
        });
        if !dup {
            kept.push(f);
        }
    }
    kept
}

#[cfg(target_os = "macos")]
fn dedup_overlapping_text_boxes(
    mut items: Vec<(TextLineBox, String)>,
) -> Vec<(TextLineBox, String)> {
    if items.len() < 2 {
        return items;
    }
    items.sort_by(|a, b| {
        b.1.chars()
            .count()
            .cmp(&a.1.chars().count())
            .then_with(|| (b.0.w * b.0.h).total_cmp(&(a.0.w * a.0.h)))
    });
    let mut kept: Vec<(TextLineBox, String)> = Vec::with_capacity(items.len());
    for item in items {
        let dup = kept.iter().any(|k| {
            let (iou, contain) = box_overlap_metrics(k.0, item.0);
            iou > 0.55 || contain >= 0.85
        });
        if !dup {
            kept.push(item);
        }
    }
    kept
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct DetectedFragment {
    rect: TextLineBox,
    /// `true` 表示已通过高置信度验证的文字片段; `false` 表示仅用于桥接同行运算符/短符号的弱片段.
    strong: bool,
}

#[cfg(any(target_os = "macos", test))]
fn has_text_ink_in_gap_view(view: RgbView<'_>, x0: f32, x1: f32, mid_y: f32, ref_h: f32) -> bool {
    let w = view.width() as usize;
    let h = view.height() as usize;
    if w < 8 || h < 4 || !view.is_valid() {
        return false;
    }
    let gx0 = (x0.ceil().max(0.0) as usize).saturating_add(2).min(w);
    let gx1 = (x1.floor().max(0.0) as usize).saturating_sub(2).min(w);
    if gx1 <= gx0 + 3 {
        return false;
    }
    let band_half = (ref_h * 0.38).max(2.0);
    let gy0 = (mid_y - band_half).floor().max(0.0) as usize;
    let gy1 = ((mid_y + band_half).ceil().max(0.0) as usize).min(h);
    if gy1 <= gy0 + 2 {
        return false;
    }

    // 采样间隙局部中位 RGB 作为背景基准 (兼容深色终端、浅色文档与高亮代码块)
    let gw = gx1 - gx0;
    let gh = gy1 - gy0;
    let step_x = (gw / 32).max(1);
    let step_y = (gh / 16).max(1);
    let mut scratch = MedianScratch::with_capacity(256);
    for y in (gy0..gy1).step_by(step_y) {
        for x in (gx0..gx1).step_by(step_x) {
            let rgb = view.rgb_at(x, y);
            scratch.rs.push(rgb[0]);
            scratch.gs.push(rgb[1]);
            scratch.bs.push(rgb[2]);
        }
    }
    let Some(bg) = scratch.finish_median() else {
        return false;
    };

    let ext_half = (ref_h * 0.65).max(band_half + 3.0);
    let ey0 = (mid_y - ext_half).floor().max(0.0) as usize;
    let ey1 = ((mid_y + ext_half).ceil().max(0.0) as usize).min(h);
    let ext_rows = ey1.saturating_sub(ey0);
    let check_divider = ext_rows >= gh + 4;

    let is_ink = |x: usize, y: usize| -> bool {
        let rgb = view.rgb_at(x, y);
        let dr = rgb[0].abs_diff(bg[0]);
        let dg = rgb[1].abs_diff(bg[1]);
        let db = rgb[2].abs_diff(bg[2]);
        dr.max(dg).max(db) >= INK_RGB_DIFF_THRESHOLD
    };

    let mut active_cols = 0_usize;
    let mut ink_pixels = 0_usize;
    let mut row_has_ink = vec![false; gh];
    let mut col_hits = Vec::with_capacity(gh);
    for x in gx0..gx1 {
        col_hits.clear();
        for (off, y) in (gy0..gy1).enumerate() {
            if is_ink(x, y) {
                col_hits.push(off);
            }
        }
        let col_band_ink = col_hits.len();
        if col_band_ink == 0 {
            continue;
        }
        // 排除贯穿上下行距的纵向栏分隔线 (> 90% 连续前景像素); 复用已统计的 gy0..gy1 墨迹数, 仅补扫上下翼
        if check_divider {
            let mut col_ext_ink = col_band_ink;
            for y in ey0..gy0 {
                if is_ink(x, y) {
                    col_ext_ink += 1;
                }
            }
            for y in gy1..ey1 {
                if is_ink(x, y) {
                    col_ext_ink += 1;
                }
            }
            if col_ext_ink * 10 > ext_rows * 9 {
                continue;
            }
        }
        active_cols += 1;
        ink_pixels += col_band_ink;
        for &off in &col_hits {
            row_has_ink[off] = true;
        }
    }

    let active_rows = row_has_ink.into_iter().filter(|&v| v).count();
    let total_pixels = gw * gh;
    let min_cols = (ref_h * 0.18).ceil().max(4.0) as usize;
    active_cols >= min_cols && active_rows >= 2 && ink_pixels * 100 <= total_pixels * 75
}

#[cfg(test)]
fn has_text_ink_in_gap_rgba(
    rgba: &[u8],
    img_w: u32,
    img_h: u32,
    x0: f32,
    x1: f32,
    mid_y: f32,
    ref_h: f32,
) -> bool {
    has_text_ink_in_gap_view(
        RgbView::Rgba {
            data: rgba,
            width: img_w,
            height: img_h,
        },
        x0,
        x1,
        mid_y,
        ref_h,
    )
}

#[cfg(not(target_os = "macos"))]
fn has_text_ink_in_gap_gray(
    gray: &[u8],
    img_w: u32,
    img_h: u32,
    x0: f32,
    x1: f32,
    mid_y: f32,
    ref_h: f32,
) -> bool {
    let w = img_w as usize;
    let h = img_h as usize;
    if w < 8 || h < 4 || gray.len() < w * h {
        return false;
    }
    let gx0 = (x0.ceil().max(0.0) as usize).saturating_add(2).min(w);
    let gx1 = (x1.floor().max(0.0) as usize).saturating_sub(2).min(w);
    if gx1 <= gx0 + 3 {
        return false;
    }
    let band_half = (ref_h * 0.38).max(2.0);
    let gy0 = (mid_y - band_half).floor().max(0.0) as usize;
    let gy1 = ((mid_y + band_half).ceil().max(0.0) as usize).min(h);
    if gy1 <= gy0 + 2 {
        return false;
    }

    let gw = gx1 - gx0;
    let gh = gy1 - gy0;
    let step_x = (gw / 32).max(1);
    let step_y = (gh / 16).max(1);
    let mut vals = Vec::with_capacity(256);
    for y in (gy0..gy1).step_by(step_y) {
        let row = y * w;
        for x in (gx0..gx1).step_by(step_x) {
            vals.push(gray[row + x]);
        }
    }
    if vals.is_empty() {
        return false;
    }
    vals.sort_unstable();
    let bg = vals[vals.len() / 2];

    let ext_half = (ref_h * 0.65).max(band_half + 3.0);
    let ey0 = (mid_y - ext_half).floor().max(0.0) as usize;
    let ey1 = ((mid_y + ext_half).ceil().max(0.0) as usize).min(h);
    let ext_rows = ey1.saturating_sub(ey0);
    let check_divider = ext_rows >= gh + 4;

    let is_ink =
        |x: usize, y: usize| -> bool { gray[y * w + x].abs_diff(bg) >= INK_GRAY_DIFF_THRESHOLD };

    let mut active_cols = 0_usize;
    let mut ink_pixels = 0_usize;
    let mut row_has_ink = vec![false; gh];
    let mut col_hits = Vec::with_capacity(gh);
    for x in gx0..gx1 {
        col_hits.clear();
        for (off, y) in (gy0..gy1).enumerate() {
            if is_ink(x, y) {
                col_hits.push(off);
            }
        }
        let col_band_ink = col_hits.len();
        if col_band_ink == 0 {
            continue;
        }
        if check_divider {
            let mut col_ext_ink = col_band_ink;
            for y in ey0..gy0 {
                if is_ink(x, y) {
                    col_ext_ink += 1;
                }
            }
            for y in gy1..ey1 {
                if is_ink(x, y) {
                    col_ext_ink += 1;
                }
            }
            if col_ext_ink * 10 > ext_rows * 9 {
                continue;
            }
        }
        active_cols += 1;
        ink_pixels += col_band_ink;
        for &off in &col_hits {
            row_has_ink[off] = true;
        }
    }

    let active_rows = row_has_ink.into_iter().filter(|&v| v).count();
    let total_pixels = gw * gh;
    let min_cols = (ref_h * 0.18).ceil().max(4.0) as usize;
    active_cols >= min_cols && active_rows >= 2 && ink_pixels * 100 <= total_pixels * 75
}

fn fuse_fragment_span(span: &[DetectedFragment]) -> Option<TextLineBox> {
    let strong_rects: Vec<TextLineBox> = span.iter().filter(|f| f.strong).map(|f| f.rect).collect();
    if strong_rects.is_empty() {
        return None;
    }
    if span.len() == 1 {
        return Some(strong_rects[0]);
    }
    let x = span.iter().map(|f| f.rect.x).fold(f32::INFINITY, f32::min);
    let right = span
        .iter()
        .map(|f| f.rect.right())
        .fold(f32::NEG_INFINITY, f32::max);
    let h = weighted_median(strong_rects.iter().map(|b| (b.h, b.w.max(1.0))).collect());
    let mid_y = weighted_median(
        strong_rects
            .iter()
            .map(|b| (b.mid_y(), b.w.max(1.0)))
            .collect(),
    );
    Some(TextLineBox {
        x,
        y: (mid_y - h * 0.5).max(0.0),
        w: (right - x).max(1.0),
        h: h.max(4.0),
    })
}

/// 将同一视觉基线上的相邻词/字/运算符片段合成为连续整行框, 结合强弱片段分级与像素墨迹桥接防误拆, 同时保留多栏空白间隔.
fn merge_same_line_fragments(
    fragments: Vec<DetectedFragment>,
    gap_has_ink: Option<&dyn Fn(f32, f32, f32, f32) -> bool>,
) -> Vec<TextLineBox> {
    let mut strong_valid: Vec<DetectedFragment> = Vec::new();
    let mut weak_valid: Vec<DetectedFragment> = Vec::new();
    for f in fragments {
        let b = f.rect;
        if !b.x.is_finite() || !b.y.is_finite() || !b.w.is_finite() || !b.h.is_finite() {
            continue;
        }
        if f.strong {
            if b.w >= 4.0 && b.h >= 4.0 {
                strong_valid.push(f);
            }
        } else if b.w >= 3.0 && b.h >= 3.0 {
            weak_valid.push(f);
        }
    }
    if strong_valid.is_empty() {
        return Vec::new();
    }
    strong_valid.sort_by(|a, b| {
        a.rect
            .mid_y()
            .total_cmp(&b.rect.mid_y())
            .then_with(|| a.rect.x.total_cmp(&b.rect.x))
    });

    struct RowCluster {
        items: Vec<DetectedFragment>,
        weighted_mid_y: f32,
        weighted_h: f32,
        total_w: f32,
    }

    // Pass 1: 仅使用强片段按垂直重叠率 + 行高兼容性聚类行组, 避免薄运算符片段拉偏行高
    let mut clusters: Vec<RowCluster> = Vec::new();
    for f in strong_valid {
        let b = f.rect;
        let mut best_match: Option<(usize, f32)> = None;
        for (idx, c) in clusters.iter().enumerate().rev() {
            let c_top = c.weighted_mid_y - c.weighted_h * 0.5;
            let c_bot = c.weighted_mid_y + c.weighted_h * 0.5;
            if b.y > c_bot + c.weighted_h.max(b.h) {
                break;
            }
            let min_h = c.weighted_h.min(b.h).max(1.0);
            let max_h = c.weighted_h.max(b.h);
            if max_h > min_h * 2.2 {
                continue;
            }
            let overlap_y = (c_bot.min(b.bottom()) - c_top.max(b.y)).max(0.0);
            let mid_diff = (c.weighted_mid_y - b.mid_y()).abs();
            if overlap_y >= min_h * 0.45 || mid_diff <= min_h * 0.45 {
                let better = match best_match {
                    None => true,
                    Some((_, best_diff)) => mid_diff < best_diff,
                };
                if better {
                    best_match = Some((idx, mid_diff));
                }
            }
        }
        if let Some((idx, _)) = best_match {
            let c = &mut clusters[idx];
            let w = b.w.max(1.0);
            let new_w = c.total_w + w;
            c.weighted_mid_y = (c.weighted_mid_y * c.total_w + b.mid_y() * w) / new_w;
            c.weighted_h = (c.weighted_h * c.total_w + b.h * w) / new_w;
            c.total_w = new_w;
            c.items.push(f);
        } else {
            clusters.push(RowCluster {
                items: vec![f],
                weighted_mid_y: b.mid_y(),
                weighted_h: b.h,
                total_w: b.w.max(1.0),
            });
        }
    }

    // Pass 2: 将同行运算符/短符号弱片段挂载到命中的强行组 (孤立弱片段自动丢弃)
    for f in weak_valid {
        let mid_y = f.rect.mid_y();
        let mut best: Option<(usize, f32)> = None;
        for (idx, c) in clusters.iter().enumerate() {
            let c_top = c.weighted_mid_y - c.weighted_h * 0.5 - 2.0;
            let c_bot = c.weighted_mid_y + c.weighted_h * 0.5 + 2.0;
            if (c_top..=c_bot).contains(&mid_y) {
                let diff = (c.weighted_mid_y - mid_y).abs();
                if best.is_none_or(|(_, d)| diff < d) {
                    best = Some((idx, diff));
                }
            }
        }
        if let Some((idx, _)) = best {
            clusters[idx].items.push(f);
        }
    }

    // 同行簇内按 X 排序: 间距 <= 2.4 * ref_h 无条件融合; (2.4..=6.0] * ref_h 经像素墨迹验证桥接
    let mut merged = Vec::with_capacity(clusters.len());
    for mut cluster in clusters {
        cluster.items.sort_by(|a, b| a.rect.x.total_cmp(&b.rect.x));
        let mut iter = cluster.items.into_iter();
        let Some(first) = iter.next() else {
            continue;
        };
        let mut span = vec![first];
        let mut span_right = first.rect.right();
        let mut span_strong_hw = if first.strong {
            first.rect.h * first.rect.w.max(1.0)
        } else {
            0.0
        };
        let mut span_strong_mid_yw = if first.strong {
            first.rect.mid_y() * first.rect.w.max(1.0)
        } else {
            0.0
        };
        let mut span_strong_w = if first.strong {
            first.rect.w.max(1.0)
        } else {
            0.0
        };

        for next in iter {
            let span_h = if span_strong_w > 0.0 {
                span_strong_hw / span_strong_w
            } else {
                cluster.weighted_h
            };
            let span_mid_y = if span_strong_w > 0.0 {
                span_strong_mid_yw / span_strong_w
            } else {
                cluster.weighted_mid_y
            };
            let next_h = if next.strong {
                next.rect.h
            } else {
                cluster.weighted_h
            };
            let ref_h = span_h.max(next_h);
            let gap = next.rect.x - span_right;
            let should_merge = if gap <= ref_h * 2.4 {
                true
            } else if gap <= ref_h * 6.0
                && let Some(probe) = gap_has_ink
            {
                probe(span_right, next.rect.x, span_mid_y, ref_h)
            } else {
                false
            };

            if should_merge {
                span_right = span_right.max(next.rect.right());
                if next.strong {
                    let nw = next.rect.w.max(1.0);
                    span_strong_hw += next.rect.h * nw;
                    span_strong_mid_yw += next.rect.mid_y() * nw;
                    span_strong_w += nw;
                }
                span.push(next);
            } else {
                if let Some(box_out) = fuse_fragment_span(&span) {
                    merged.push(box_out);
                }
                span.clear();
                span_right = next.rect.right();
                if next.strong {
                    let nw = next.rect.w.max(1.0);
                    span_strong_hw = next.rect.h * nw;
                    span_strong_mid_yw = next.rect.mid_y() * nw;
                    span_strong_w = nw;
                } else {
                    span_strong_hw = 0.0;
                    span_strong_mid_yw = 0.0;
                    span_strong_w = 0.0;
                }
                span.push(next);
            }
        }
        if let Some(box_out) = fuse_fragment_span(&span) {
            merged.push(box_out);
        }
    }

    merged.sort_by(|a, b| {
        a.mid_y()
            .total_cmp(&b.mid_y())
            .then_with(|| a.x.total_cmp(&b.x))
    });
    merged
}

/// 将同一视觉基线上的相邻词/字片段合成为连续整行框, 同时抗单片段异常拉高并保留多栏横向间隔.
#[cfg_attr(not(test), allow(dead_code))]
fn merge_same_line_boxes(lines: Vec<TextLineBox>) -> Vec<TextLineBox> {
    let fragments = lines
        .into_iter()
        .map(|rect| DetectedFragment { rect, strong: true })
        .collect();
    merge_same_line_fragments(fragments, None)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EdgeColKind {
    Blank,
    GlyphInk {
        count: usize,
        min_y: usize,
        max_y: usize,
    },
    Barrier,
}

struct EdgeScanParams {
    start_x: usize,
    limit_x: usize,
    step_right: bool,
    band_h: usize,
    line_h: f32,
    max_ext: usize,
    max_blank_gap: usize,
}

fn same_row_horizontal_limits(lines: &[TextLineBox], idx: usize, img_w: usize) -> (usize, usize) {
    let li = lines[idx];
    let mut left_limit = 0_usize;
    let mut right_limit = img_w;
    for (j, &lj) in lines.iter().enumerate() {
        if idx == j {
            continue;
        }
        let min_h = li.h.min(lj.h).max(1.0);
        if (lj.mid_y() - li.mid_y()).abs() > min_h * 0.55 {
            continue;
        }
        if lj.right() <= li.x + 2.0 {
            let lim = (lj.right().ceil().max(0.0) as usize)
                .saturating_add(2)
                .min(img_w);
            left_limit = left_limit.max(lim);
        } else if lj.x >= li.right() - 2.0 {
            let lim = (lj.x.floor().max(0.0) as usize)
                .saturating_sub(2)
                .min(img_w);
            right_limit = right_limit.min(lim);
        }
    }
    (left_limit, right_limit)
}

/// 从文字行左右边界向外按列扫描紧邻前景字形墨迹 (无字符硬编码), 自动补全被 OCR 截掉的句末/行首标点、括号、项目符号等, 遇大空白/纵栏分隔线/实心色块/水平虚实分隔线立即止步.
fn scan_adjacent_glyph_edge(
    params: EdgeScanParams,
    classify: &dyn Fn(usize) -> EdgeColKind,
) -> Option<usize> {
    let thin_y_limit = (params.line_h * 0.22).ceil().max(3.0) as usize;
    let long_rule_cols = (params.line_h * 1.2).ceil().max(12.0) as usize;
    let dash_rule_span = (params.line_h * 0.90).ceil().max(10.0) as usize;

    let mut best: Option<usize> = None;
    let mut best_before_dashes: Option<usize> = None;
    let mut thin_dash_run = 0_usize;
    let mut thin_dash_mid_y: Option<usize> = None;
    let mut dash_span_start = params.start_x;

    let mut blank_run = 0_usize;
    let mut cur_cols = 0_usize;
    let mut cur_ink = 0_usize;
    let mut cur_min_y = usize::MAX;
    let mut cur_max_y = 0_usize;
    let mut cur_first_col = params.start_x;
    let mut last_col = params.start_x;

    let mut finalize_cluster = |cols: usize,
                                ink: usize,
                                min_y: usize,
                                max_y: usize,
                                first_col: usize,
                                edge: usize|
     -> bool {
        if cols == 0 || ink < 2 {
            return true;
        }
        // 拒绝实心 UI 色块; 细长竖笔画 (如 "|" / "I" 主干) 宽度远小于行高, 虽然带内填充率很高
        // 仍属正常字形, 仅当宽度达到行高比例阈值时才按实心色块拒判.
        let solid_block_min_cols = (params.line_h * 0.30).ceil().max(6.0) as usize;
        if cols >= solid_block_min_cols && ink * 100 > cols * params.band_h * 80 {
            return false;
        }
        let y_span = max_y.saturating_sub(min_y) + 1;
        // 拒绝紧贴文字的长条细水平分隔线 (<hr> / ────────)
        if cols >= long_rule_cols && y_span <= thin_y_limit {
            return false;
        }
        // 检测重复细虚线分隔符 (如 "---------"), 同时保留紧凑省略号 ("...")
        let is_thin_dash = y_span <= thin_y_limit && cols >= 2;
        if is_thin_dash {
            let mid_y = (min_y + max_y) / 2;
            if thin_dash_run == 0 {
                best_before_dashes = best;
                thin_dash_run = 1;
                thin_dash_mid_y = Some(mid_y);
                dash_span_start = first_col;
                best = Some(edge);
                return true;
            }
            if thin_dash_mid_y.is_some_and(|py| py.abs_diff(mid_y) <= 2) {
                thin_dash_run += 1;
                let total_dash_span = edge.abs_diff(dash_span_start) + 1;
                if thin_dash_run >= 4 || (thin_dash_run >= 3 && total_dash_span >= dash_rule_span) {
                    best = best_before_dashes;
                    return false;
                }
                best = Some(edge);
                return true;
            }
            // 新 Y 层的细笔画, 重启计数
            best_before_dashes = best;
            thin_dash_run = 1;
            thin_dash_mid_y = Some(mid_y);
            dash_span_start = first_col;
            best = Some(edge);
            return true;
        }
        thin_dash_run = 0;
        thin_dash_mid_y = None;
        best = Some(edge);
        true
    };

    let mut visit = |col_x: usize| -> bool {
        match classify(col_x) {
            EdgeColKind::Barrier => {
                let _ = finalize_cluster(
                    cur_cols,
                    cur_ink,
                    cur_min_y,
                    cur_max_y,
                    cur_first_col,
                    last_col,
                );
                cur_cols = 0;
                cur_ink = 0;
                cur_min_y = usize::MAX;
                cur_max_y = 0;
                false
            }
            EdgeColKind::Blank => {
                let ok = finalize_cluster(
                    cur_cols,
                    cur_ink,
                    cur_min_y,
                    cur_max_y,
                    cur_first_col,
                    last_col,
                );
                cur_cols = 0;
                cur_ink = 0;
                cur_min_y = usize::MAX;
                cur_max_y = 0;
                if !ok {
                    return false;
                }
                blank_run += 1;
                blank_run <= params.max_blank_gap
            }
            EdgeColKind::GlyphInk {
                count,
                min_y,
                max_y,
            } => {
                if cur_cols == 0 {
                    cur_first_col = col_x;
                }
                blank_run = 0;
                cur_cols += 1;
                cur_ink += count;
                cur_min_y = cur_min_y.min(min_y);
                cur_max_y = cur_max_y.max(max_y);
                last_col = col_x;
                true
            }
        }
    };

    let mut stopped_early = false;
    let mut hit_max_ext = false;
    if params.step_right {
        let start = params.start_x.min(params.limit_x);
        let end = start.saturating_add(params.max_ext).min(params.limit_x);
        hit_max_ext = end.saturating_sub(start) >= params.max_ext;
        for col_x in start..end {
            if !visit(col_x) {
                stopped_early = true;
                break;
            }
        }
    } else if params.start_x > params.limit_x {
        let end = params
            .start_x
            .saturating_sub(params.max_ext)
            .max(params.limit_x);
        hit_max_ext = params.start_x.saturating_sub(end) >= params.max_ext;
        for col_x in (end..params.start_x).rev() {
            if !visit(col_x) {
                stopped_early = true;
                break;
            }
        }
    }

    let ok_tail = finalize_cluster(
        cur_cols,
        cur_ink,
        cur_min_y,
        cur_max_y,
        cur_first_col,
        last_col,
    );
    // 若直抵 max_ext 仍未终止且正在延续细虚线序列, 回退到虚线前的最后真实字形边界
    if ok_tail && !stopped_early && hit_max_ext && thin_dash_run >= 2 {
        best = best_before_dashes;
    }
    best
}

#[cfg(any(target_os = "macos", test))]
fn sample_window_median_view(
    view: RgbView<'_>,
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
    scratch: &mut MedianScratch,
) -> Option<[u8; 3]> {
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let step_x = ((x1 - x0) / 32).max(1);
    let step_y = ((y1 - y0) / 12).max(1);
    scratch.clear();
    for y in (y0..y1).step_by(step_y) {
        for x in (x0..x1).step_by(step_x) {
            let rgb = view.rgb_at(x, y);
            scratch.rs.push(rgb[0]);
            scratch.gs.push(rgb[1]);
            scratch.bs.push(rgb[2]);
        }
    }
    scratch.finish_median()
}

#[cfg(any(target_os = "macos", test))]
fn extend_boxes_to_adjacent_ink_view(lines: &mut [TextLineBox], view: RgbView<'_>) {
    let w = view.width() as usize;
    let h = view.height() as usize;
    if lines.is_empty() || w < 8 || h < 4 || !view.is_valid() {
        return;
    }
    let snapshot: Vec<TextLineBox> = lines.to_vec();
    let mut scratch = MedianScratch::with_capacity(256);
    for (idx, line) in lines.iter_mut().enumerate() {
        let (left_limit, right_limit) = same_row_horizontal_limits(&snapshot, idx, w);
        let band_half = (line.h * 0.48).max(2.0);
        let gy0 = (line.mid_y() - band_half).floor().max(0.0) as usize;
        let gy1 = ((line.mid_y() + band_half).ceil().max(0.0) as usize).min(h);
        if gy1 <= gy0 + 2 {
            continue;
        }
        let gh = gy1 - gy0;
        let ext_half = (line.h * 0.68).max(band_half + 4.0);
        let ey0 = (line.mid_y() - ext_half).floor().max(0.0) as usize;
        let ey1 = ((line.mid_y() + ext_half).ceil().max(0.0) as usize).min(h);
        let ext_rows = ey1.saturating_sub(ey0);
        let check_divider = ext_rows >= gh + 4;

        let max_ext = (line.h * 2.0).ceil().max(8.0) as usize;
        let max_blank_gap = (line.h * 0.65).ceil().max(4.0) as usize;

        let classify_for_bg = |bg: [u8; 3], col_x: usize| -> EdgeColKind {
            let is_ink = |y: usize| -> bool {
                let rgb = view.rgb_at(col_x, y);
                let dr = rgb[0].abs_diff(bg[0]);
                let dg = rgb[1].abs_diff(bg[1]);
                let db = rgb[2].abs_diff(bg[2]);
                dr.max(dg).max(db) >= INK_RGB_DIFF_THRESHOLD
            };
            let mut band_ink = 0_usize;
            let mut min_y = usize::MAX;
            let mut max_y = 0_usize;
            for y in gy0..gy1 {
                if is_ink(y) {
                    band_ink += 1;
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                }
            }
            if band_ink == 0 {
                return EdgeColKind::Blank;
            }
            if check_divider {
                let mut ext_ink = band_ink;
                for y in ey0..gy0 {
                    if is_ink(y) {
                        ext_ink += 1;
                    }
                }
                for y in gy1..ey1 {
                    if is_ink(y) {
                        ext_ink += 1;
                    }
                }
                if ext_ink * 10 > ext_rows * 9 {
                    return EdgeColKind::Barrier;
                }
            }
            EdgeColKind::GlyphInk {
                count: band_ink,
                min_y,
                max_y,
            }
        };

        // 仅采样右侧外扩窗口自身的局部中位背景, 避免行内代码底色/徽章底色干扰行外标点检测
        let right_start = (line.right().ceil().max(0.0) as usize).min(right_limit);
        let right_end = right_start.saturating_add(max_ext).min(right_limit);
        if let Some(bg) =
            sample_window_median_view(view, right_start, right_end, gy0, gy1, &mut scratch)
            && let Some(ext_col) = scan_adjacent_glyph_edge(
                EdgeScanParams {
                    start_x: right_start,
                    limit_x: right_limit,
                    step_right: true,
                    band_h: gh,
                    line_h: line.h,
                    max_ext,
                    max_blank_gap,
                },
                &|col_x| classify_for_bg(bg, col_x),
            )
        {
            let new_right = ((ext_col + 1) as f32).min(right_limit as f32);
            if new_right > line.right() {
                line.w = new_right - line.x;
            }
        }

        // 仅采样左侧外扩窗口自身的局部中位背景
        let left_start = (line.x.floor().max(0.0) as usize).min(w);
        let left_end = left_start.saturating_sub(max_ext).max(left_limit);
        if let Some(bg) =
            sample_window_median_view(view, left_end, left_start, gy0, gy1, &mut scratch)
            && let Some(ext_col) = scan_adjacent_glyph_edge(
                EdgeScanParams {
                    start_x: left_start,
                    limit_x: left_limit,
                    step_right: false,
                    band_h: gh,
                    line_h: line.h,
                    max_ext,
                    max_blank_gap,
                },
                &|col_x| classify_for_bg(bg, col_x),
            )
        {
            let new_x = (ext_col as f32).max(left_limit as f32);
            if new_x < line.x {
                let old_right = line.right();
                line.x = new_x;
                line.w = (old_right - new_x).max(line.w);
            }
        }
    }
}

#[cfg(test)]
fn extend_boxes_to_adjacent_ink_rgba(
    lines: &mut [TextLineBox],
    rgba: &[u8],
    img_w: u32,
    img_h: u32,
) {
    extend_boxes_to_adjacent_ink_view(
        lines,
        RgbView::Rgba {
            data: rgba,
            width: img_w,
            height: img_h,
        },
    );
}

#[cfg(not(target_os = "macos"))]
fn sample_window_median_gray(
    gray: &[u8],
    img_w: usize,
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
    vals: &mut Vec<u8>,
) -> Option<u8> {
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let step_x = ((x1 - x0) / 32).max(1);
    let step_y = ((y1 - y0) / 12).max(1);
    vals.clear();
    for y in (y0..y1).step_by(step_y) {
        let row = y * img_w;
        for x in (x0..x1).step_by(step_x) {
            vals.push(gray[row + x]);
        }
    }
    if vals.is_empty() {
        return None;
    }
    vals.sort_unstable();
    Some(vals[vals.len() / 2])
}

#[cfg(not(target_os = "macos"))]
fn extend_boxes_to_adjacent_ink_gray(
    lines: &mut [TextLineBox],
    gray: &[u8],
    img_w: u32,
    img_h: u32,
) {
    let w = img_w as usize;
    let h = img_h as usize;
    if lines.is_empty() || w < 8 || h < 4 || gray.len() < w * h {
        return;
    }
    let snapshot: Vec<TextLineBox> = lines.to_vec();
    let mut vals = Vec::with_capacity(256);
    for (idx, line) in lines.iter_mut().enumerate() {
        let (left_limit, right_limit) = same_row_horizontal_limits(&snapshot, idx, w);
        let band_half = (line.h * 0.48).max(2.0);
        let gy0 = (line.mid_y() - band_half).floor().max(0.0) as usize;
        let gy1 = ((line.mid_y() + band_half).ceil().max(0.0) as usize).min(h);
        if gy1 <= gy0 + 2 {
            continue;
        }
        let gh = gy1 - gy0;
        let ext_half = (line.h * 0.68).max(band_half + 4.0);
        let ey0 = (line.mid_y() - ext_half).floor().max(0.0) as usize;
        let ey1 = ((line.mid_y() + ext_half).ceil().max(0.0) as usize).min(h);
        let ext_rows = ey1.saturating_sub(ey0);
        let check_divider = ext_rows >= gh + 4;

        let max_ext = (line.h * 2.0).ceil().max(8.0) as usize;
        let max_blank_gap = (line.h * 0.65).ceil().max(4.0) as usize;

        let classify_for_bg = |bg: u8, col_x: usize| -> EdgeColKind {
            let is_ink =
                |y: usize| -> bool { gray[y * w + col_x].abs_diff(bg) >= INK_GRAY_DIFF_THRESHOLD };
            let mut band_ink = 0_usize;
            let mut min_y = usize::MAX;
            let mut max_y = 0_usize;
            for y in gy0..gy1 {
                if is_ink(y) {
                    band_ink += 1;
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                }
            }
            if band_ink == 0 {
                return EdgeColKind::Blank;
            }
            if check_divider {
                let mut ext_ink = band_ink;
                for y in ey0..gy0 {
                    if is_ink(y) {
                        ext_ink += 1;
                    }
                }
                for y in gy1..ey1 {
                    if is_ink(y) {
                        ext_ink += 1;
                    }
                }
                if ext_ink * 10 > ext_rows * 9 {
                    return EdgeColKind::Barrier;
                }
            }
            EdgeColKind::GlyphInk {
                count: band_ink,
                min_y,
                max_y,
            }
        };

        let right_start = (line.right().ceil().max(0.0) as usize).min(right_limit);
        let right_end = right_start.saturating_add(max_ext).min(right_limit);
        if let Some(bg) =
            sample_window_median_gray(gray, w, right_start, right_end, gy0, gy1, &mut vals)
            && let Some(ext_col) = scan_adjacent_glyph_edge(
                EdgeScanParams {
                    start_x: right_start,
                    limit_x: right_limit,
                    step_right: true,
                    band_h: gh,
                    line_h: line.h,
                    max_ext,
                    max_blank_gap,
                },
                &|col_x| classify_for_bg(bg, col_x),
            )
        {
            let new_right = ((ext_col + 1) as f32).min(right_limit as f32);
            if new_right > line.right() {
                line.w = new_right - line.x;
            }
        }

        let left_start = (line.x.floor().max(0.0) as usize).min(w);
        let left_end = left_start.saturating_sub(max_ext).max(left_limit);
        if let Some(bg) =
            sample_window_median_gray(gray, w, left_end, left_start, gy0, gy1, &mut vals)
            && let Some(ext_col) = scan_adjacent_glyph_edge(
                EdgeScanParams {
                    start_x: left_start,
                    limit_x: left_limit,
                    step_right: false,
                    band_h: gh,
                    line_h: line.h,
                    max_ext,
                    max_blank_gap,
                },
                &|col_x| classify_for_bg(bg, col_x),
            )
        {
            let new_x = (ext_col as f32).max(left_limit as f32);
            if new_x < line.x {
                let old_right = line.right();
                line.x = new_x;
                line.w = (old_right - new_x).max(line.w);
            }
        }
    }
}

fn same_column_vertical_limits(lines: &[TextLineBox], idx: usize, img_h: usize) -> (usize, usize) {
    let li = lines[idx];
    let mut scan_y0 = (li.y - li.h * 0.15).floor().max(0.0) as usize;
    let mut scan_y1 = ((li.bottom() + li.h * 0.15).ceil().max(0.0) as usize).min(img_h);
    for (j, &lj) in lines.iter().enumerate() {
        if idx == j {
            continue;
        }
        let horiz_overlap = li.right().min(lj.right()) - li.x.max(lj.x);
        let left_aligned = (li.x - lj.x).abs() <= li.h.max(lj.h) * 1.5;
        if horiz_overlap <= 0.0 && !left_aligned {
            continue;
        }
        let dy = lj.mid_y() - li.mid_y();
        if dy.abs() <= li.h.min(lj.h) * 0.45 {
            continue;
        }
        if dy < 0.0 {
            let sep = if j < idx {
                // 上方相邻行已在前序迭代完成真实墨迹精修, 直接以其真实底边作为安全上界, 避免 Vision 下偏中点裁切本行顶边
                if lj.bottom() <= li.y {
                    (lj.bottom() + li.y) * 0.5
                } else {
                    lj.bottom()
                }
            } else if lj.bottom() <= li.y {
                (lj.bottom() + li.y) * 0.5
            } else {
                (lj.mid_y() * li.h + li.mid_y() * lj.h) / (li.h + lj.h).max(1.0)
            };
            scan_y0 = scan_y0.max(sep.ceil().max(0.0) as usize);
        } else {
            let sep = if li.bottom() <= lj.y {
                (li.bottom() + lj.y) * 0.5
            } else {
                (li.mid_y() * lj.h + lj.mid_y() * li.h) / (li.h + lj.h).max(1.0)
            };
            scan_y1 = scan_y1.min((sep.floor().max(0.0) as usize).min(img_h));
        }
    }
    (scan_y0, scan_y1)
}

/// 从 `row_has_ink[0..scan_len]` 中按空行分段 (桥接 <= 2px 内部空隙如 `i`/`j` 字母点, 在 >= 3px 行间空白处切分),
/// 选取最匹配原行视觉中心与跨度的主字形带, 防止相邻行边缘墨迹跨空白混入.
fn primary_vertical_ink_run(
    row_has_ink: &[bool],
    scan_y0: usize,
    orig_y: f32,
    orig_h: f32,
) -> Option<(usize, usize)> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut y = 0_usize;
    while y < row_has_ink.len() {
        if !row_has_ink[y] {
            y += 1;
            continue;
        }
        let run_start = y;
        let mut run_end = y;
        let mut blank_gap = 0_usize;
        y += 1;
        while y < row_has_ink.len() {
            if row_has_ink[y] {
                run_end = y;
                blank_gap = 0;
            } else {
                blank_gap += 1;
                if blank_gap >= 3 {
                    break;
                }
            }
            y += 1;
        }
        runs.push((scan_y0 + run_start, scan_y0 + run_end));
    }
    if runs.is_empty() {
        return None;
    }
    let orig_bot = orig_y + orig_h;
    let orig_mid = orig_y + orig_h * 0.5;
    runs.into_iter().max_by(|&(a0, a1), &(b0, b1)| {
        let ah = (a1 - a0 + 1) as f32;
        let bh = (b1 - b0 + 1) as f32;
        let a_ov = (orig_bot.min((a1 + 1) as f32) - orig_y.max(a0 as f32)).max(0.0);
        let b_ov = (orig_bot.min((b1 + 1) as f32) - orig_y.max(b0 as f32)).max(0.0);
        let a_score = a_ov + ah * 0.25 - ((a0 as f32 + ah * 0.5) - orig_mid).abs() * 0.15;
        let b_score = b_ov + bh * 0.25 - ((b0 as f32 + bh * 0.5) - orig_mid).abs() * 0.15;
        a_score.total_cmp(&b_score)
    })
}

/// 基于全分辨率像素精修每行真实字形垂直墨迹包络 `[ink_top..=ink_bot]`, 消除 Vision 下偏的 `mid_y` 与虚高框.
#[cfg(any(target_os = "macos", test))]
fn refine_line_vertical_ink_view(lines: &mut [TextLineBox], view: RgbView<'_>) {
    let w = view.width() as usize;
    let h = view.height() as usize;
    if lines.is_empty() || w < 8 || h < 8 || !view.is_valid() {
        return;
    }
    let mut scratch = MedianScratch::with_capacity(256);
    let mut row_has_ink: Vec<bool> = Vec::new();
    for idx in 0..lines.len() {
        let (scan_y0, scan_y1) = same_column_vertical_limits(lines, idx, h);
        let line = &mut lines[idx];
        let x0 = (line.x.floor().max(0.0) as usize).min(w);
        let x1 = (line.right().ceil().max(0.0) as usize).min(w);
        if x1 <= x0 + 2 || scan_y1 <= scan_y0 + 4 {
            continue;
        }
        let Some(bg) = sample_window_median_view(view, x0, x1, scan_y0, scan_y1, &mut scratch)
        else {
            continue;
        };
        let step_x = ((x1 - x0) / 256).max(1);
        let sampled_cols = (x1 - x0).div_ceil(step_x);
        let min_row_cols = 2_usize.min(sampled_cols);
        row_has_ink.clear();
        row_has_ink.resize(scan_y1 - scan_y0, false);
        for (slot, y) in row_has_ink.iter_mut().zip(scan_y0..scan_y1) {
            let mut ink_cols = 0_usize;
            for x in (x0..x1).step_by(step_x) {
                let rgb = view.rgb_at(x, y);
                let dr = rgb[0].abs_diff(bg[0]);
                let dg = rgb[1].abs_diff(bg[1]);
                let db = rgb[2].abs_diff(bg[2]);
                if dr.max(dg).max(db) >= INK_RGB_DIFF_THRESHOLD {
                    ink_cols += 1;
                    if ink_cols >= min_row_cols {
                        *slot = true;
                        break;
                    }
                }
            }
        }
        if let Some((ink_top, ink_bot)) =
            primary_vertical_ink_run(&row_has_ink, scan_y0, line.y, line.h)
            && ink_bot > ink_top + 4
        {
            let ink_h = (ink_bot - ink_top + 1) as f32;
            if ink_h >= 6.0 && (line.h * 0.35..=line.h * 1.25).contains(&ink_h) {
                line.y = ink_top as f32;
                line.h = ink_h;
            }
        }
    }
}

#[cfg(test)]
fn refine_line_vertical_ink_rgba(lines: &mut [TextLineBox], rgba: &[u8], img_w: u32, img_h: u32) {
    refine_line_vertical_ink_view(
        lines,
        RgbView::Rgba {
            data: rgba,
            width: img_w,
            height: img_h,
        },
    );
}

#[cfg(not(target_os = "macos"))]
fn refine_line_vertical_ink_gray(lines: &mut [TextLineBox], gray: &[u8], img_w: u32, img_h: u32) {
    let w = img_w as usize;
    let h = img_h as usize;
    if lines.is_empty() || w < 8 || h < 8 || gray.len() < w * h {
        return;
    }
    let mut vals = Vec::with_capacity(256);
    let mut row_has_ink: Vec<bool> = Vec::new();
    for idx in 0..lines.len() {
        let (scan_y0, scan_y1) = same_column_vertical_limits(lines, idx, h);
        let line = &mut lines[idx];
        let x0 = (line.x.floor().max(0.0) as usize).min(w);
        let x1 = (line.right().ceil().max(0.0) as usize).min(w);
        if x1 <= x0 + 2 || scan_y1 <= scan_y0 + 4 {
            continue;
        }
        let Some(bg) = sample_window_median_gray(gray, w, x0, x1, scan_y0, scan_y1, &mut vals)
        else {
            continue;
        };
        let step_x = ((x1 - x0) / 256).max(1);
        let sampled_cols = (x1 - x0).div_ceil(step_x);
        let min_row_cols = 2_usize.min(sampled_cols);
        row_has_ink.clear();
        row_has_ink.resize(scan_y1 - scan_y0, false);
        for (slot, y) in row_has_ink.iter_mut().zip(scan_y0..scan_y1) {
            let row = y * w;
            let mut ink_cols = 0_usize;
            for x in (x0..x1).step_by(step_x) {
                if gray[row + x].abs_diff(bg) >= INK_GRAY_DIFF_THRESHOLD {
                    ink_cols += 1;
                    if ink_cols >= min_row_cols {
                        *slot = true;
                        break;
                    }
                }
            }
        }
        if let Some((ink_top, ink_bot)) =
            primary_vertical_ink_run(&row_has_ink, scan_y0, line.y, line.h)
            && ink_bot > ink_top + 4
        {
            let ink_h = (ink_bot - ink_top + 1) as f32;
            if ink_h >= 6.0 && (line.h * 0.35..=line.h * 1.25).contains(&ink_h) {
                line.y = ink_top as f32;
                line.h = ink_h;
            }
        }
    }
}

/// 跨行归一化同字号行高, 消除纯小写/无升降部行与 CJK/带下划线行之间的高度抖动, 忠实保留真实字形高度并按单倍行距中位数防溢出.
fn normalize_line_heights(lines: &mut [TextLineBox], max_y_bound: f32) {
    let n = lines.len();
    if n < 2 {
        return;
    }

    // 1. 计算每行同栏最近上下相邻行距与邻行高度
    let mut above: Vec<Option<(f32, f32)>> = vec![None; n];
    let mut below: Vec<Option<(f32, f32)>> = vec![None; n];
    let mut min_col_pitch: Vec<Option<f32>> = vec![None; n];

    for (i, &li) in lines.iter().enumerate() {
        let mut best_above: Option<(f32, f32)> = None;
        let mut best_below: Option<(f32, f32)> = None;
        for (j, &lj) in lines.iter().enumerate() {
            if i == j {
                continue;
            }
            let horiz_overlap = li.right().min(lj.right()) - li.x.max(lj.x);
            let left_aligned = (li.x - lj.x).abs() <= li.h.max(lj.h) * 1.5;
            if horiz_overlap <= 0.0 && !left_aligned {
                continue;
            }
            let dy = lj.mid_y() - li.mid_y();
            let abs_dy = dy.abs();
            if abs_dy <= li.h.min(lj.h) * 0.45 {
                continue;
            }
            if dy < 0.0 {
                if best_above.is_none_or(|(d, _)| abs_dy < d) {
                    best_above = Some((abs_dy, lj.h));
                }
            } else if best_below.is_none_or(|(d, _)| abs_dy < d) {
                best_below = Some((abs_dy, lj.h));
            }
        }
        above[i] = best_above;
        below[i] = best_below;
        let calc_pitch = |(abs_dy, nb_h): (f32, f32)| -> f32 {
            // 当相邻行显著更矮时 (如 46px 标题下方紧跟 24px 正文), 用边到边可用净空折算等效行距, 避免误压标题高度
            if nb_h < li.h * 0.72 {
                (2.0 * (abs_dy - nb_h * 0.57)).max(8.0)
            } else {
                abs_dy
            }
        };
        min_col_pitch[i] = match (best_above, best_below) {
            (Some(a), Some(b)) => Some(calc_pitch(a).min(calc_pitch(b))),
            (Some(a), None) => Some(calc_pitch(a)),
            (None, Some(b)) => Some(calc_pitch(b)),
            (None, None) => None,
        };
    }

    // 2. 挽救同栏规则行距中的偏矮纯小写/无升降部行 (如 "a = c + x"), 同时避免误拉标题下的独立正文段
    let mut working_h: Vec<f32> = lines.iter().map(|l| l.h).collect();
    for (i, line) in lines.iter().enumerate() {
        let hi = line.h;
        let has_close_peer = lines
            .iter()
            .enumerate()
            .any(|(j, lj)| j != i && lj.h.max(hi) <= lj.h.min(hi) * 1.25);

        if let (Some((da, ha)), Some((db, hb))) = (above[i], below[i]) {
            let ref_min = ha.min(hb);
            let ref_max = ha.max(hb);
            if ref_max <= ref_min * 1.38
                && da <= ref_max * 2.4
                && db <= ref_max * 2.4
                && (ref_min * 0.45..ref_min * 0.78).contains(&hi)
            {
                working_h[i] = (ha + hb) * 0.5;
                continue;
            }
        }

        if !has_close_peer {
            let single_neighbor = match (above[i], below[i]) {
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (Some(a), Some(b)) => {
                    if a.0 <= b.0 {
                        Some(a)
                    } else {
                        Some(b)
                    }
                }
                (None, None) => None,
            };
            if let Some((dn, hn)) = single_neighbor
                && dn <= hn * 2.4
                && (hn * 0.55..hn * 0.78).contains(&hi)
            {
                working_h[i] = hn;
            }
        }
    }

    // 3. 按行高全局聚类为同字号分组 (<= 1.38x 组内中位数且不发生链式漂移)
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| working_h[a].total_cmp(&working_h[b]));

    let mut cohorts: Vec<Vec<usize>> = Vec::new();
    for idx in order {
        let h = working_h[idx];
        let joins_last = if let Some(last) = cohorts.last() {
            let first_h = working_h[last[0]];
            let med_h = working_h[last[last.len() / 2]];
            h <= med_h * 1.38 && h <= first_h * 1.48
        } else {
            false
        };
        if joins_last {
            if let Some(last) = cohorts.last_mut() {
                last.push(idx);
            }
        } else {
            cohorts.push(vec![idx]);
        }
    }

    // 4. 每组统一为 p80 真实字形基准高度, 按单倍行距中位数 (p50) * 0.96 封顶, 绝不将字形框压矮于实际字形墨迹
    for cohort in cohorts {
        let mut hs: Vec<f32> = cohort.iter().map(|&i| working_h[i]).collect();
        hs.sort_by(f32::total_cmp);
        let mut canon_h = percentile_sorted(&hs, 0.80);

        let mut valid_pitches: Vec<f32> = cohort
            .iter()
            .filter_map(|&i| min_col_pitch[i])
            .filter(|&p| p >= canon_h * 0.75 && p >= 8.0)
            .collect();
        if !valid_pitches.is_empty() {
            valid_pitches.sort_by(f32::total_cmp);
            let min_valid = valid_pitches[0];
            let single_spaced: Vec<f32> = valid_pitches
                .iter()
                .copied()
                .filter(|&p| p <= min_valid * 1.8)
                .collect();
            let typical_pitch = if single_spaced.is_empty() {
                percentile_sorted(&valid_pitches, 0.50)
            } else {
                percentile_sorted(&single_spaced, 0.50)
            };
            canon_h = canon_h.min(typical_pitch * 0.96);
        }

        let final_h = canon_h.max(6.0);
        for idx in cohort {
            let mid_y = lines[idx].mid_y();
            let clamped_y = if max_y_bound.is_finite() && max_y_bound > final_h {
                (mid_y - final_h * 0.5).clamp(0.0, max_y_bound - final_h)
            } else {
                (mid_y - final_h * 0.5).max(0.0)
            };
            lines[idx].y = clamped_y;
            lines[idx].h = final_h;
        }
    }
}

#[cfg(any(target_os = "macos", test))]
fn is_single_symbol_or_punct(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(ch) = chars.next() else {
        return true;
    };
    chars.next().is_none() && !ch.is_alphanumeric()
}

#[cfg(any(target_os = "macos", test))]
fn is_cjk_or_fullwidth(ch: char) -> bool {
    let c = ch as u32;
    (0x2e80..=0x9fff).contains(&c)
        || (0x3000..=0x303f).contains(&c)
        || (0x3040..=0x30ff).contains(&c)
        || (0x3400..=0x4dbf).contains(&c)
        || (0xac00..=0xd7af).contains(&c)
        || (0xf900..=0xfaff).contains(&c)
        || (0xff00..=0xffef).contains(&c)
        || (0x20000..=0x2a6df).contains(&c)
}

#[cfg(any(target_os = "macos", test))]
fn join_line_fragments(parts: &[String]) -> String {
    let mut out = String::new();
    for part in parts {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !out.is_empty() {
            let prev_cjk = out.chars().last().is_some_and(is_cjk_or_fullwidth);
            let next_cjk = trimmed.chars().next().is_some_and(is_cjk_or_fullwidth);
            if !prev_cjk && !next_cjk {
                out.push(' ');
            }
        }
        out.push_str(trimmed);
    }
    out
}

#[cfg(not(target_os = "macos"))]
fn detect_text_lines_projection_gray(
    det_w: u32,
    det_h: u32,
    gray: &[u8],
    orig_w: u32,
    orig_h: u32,
) -> Vec<TextLineBox> {
    let w = det_w as usize;
    let h = det_h as usize;
    let sx_scale = (orig_w as f32) / (det_w as f32);
    let sy_scale = (orig_h as f32) / (det_h as f32);

    // 逐行计算高对比横向边缘密度与活跃 X 跨度
    let mut row_bounds: Vec<Option<(usize, usize)>> = vec![None; h];
    for (y, slot) in row_bounds.iter_mut().enumerate() {
        let row = &gray[y * w..(y + 1) * w];
        let mut transitions = 0_u32;
        let mut min_x = w;
        let mut max_x = 0_usize;
        let mut prev_luma = row[0];
        for (x, &luma) in row.iter().enumerate().skip(1) {
            if luma.abs_diff(prev_luma) >= 34 {
                transitions += 1;
                min_x = min_x.min(x);
                max_x = max_x.max(x);
            }
            prev_luma = luma;
        }
        if transitions >= 6 && max_x > min_x + 8 {
            *slot = Some((min_x, max_x));
        }
    }

    let mut out = Vec::new();
    let mut y = 0;
    while y < h {
        let Some((mut lx, mut rx)) = row_bounds[y] else {
            y += 1;
            continue;
        };
        let y0 = y;
        let mut y1 = y;
        y += 1;
        while y < h {
            if let Some((a, b)) = row_bounds[y] {
                lx = lx.min(a);
                rx = rx.max(b);
                y1 = y;
                y += 1;
            } else if y + 1 < h && row_bounds[y + 1].is_some() {
                y += 1;
            } else {
                break;
            }
        }
        let line_h = y1 - y0 + 1;
        if (6..=120).contains(&line_h) && rx > lx + 10 {
            out.push(TextLineBox {
                x: (lx as f32) * sx_scale,
                y: (y0 as f32) * sy_scale,
                w: ((rx - lx + 1) as f32) * sx_scale,
                h: (line_h as f32) * sy_scale,
            });
        }
    }
    out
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

#[cfg(target_os = "macos")]
mod mac_vision {
    use std::ffi::c_void;

    use objc2::msg_send;
    use objc2::rc::{Allocated, Retained, autoreleasepool};
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_core_foundation::CGRect;
    use objc2_core_graphics::CGImage;
    use objc2_foundation::{NSArray, NSDictionary, NSString};
    use rayon::prelude::*;

    use super::{
        DetectedFragment, MAX_DETECT_DIM_PX, MAX_RECOGNIZE_DIM_PX, RgbView, TextLineBox,
        VISION_TILE_TRIGGER_DIM_PX, compute_vision_tile_rects, dedup_overlapping_fragments,
        dedup_overlapping_text_boxes, is_single_symbol_or_punct, join_line_fragments,
        prepare_view_tile_for_vision, recognition_language_tags, validate_vision_rgbx_bounds,
    };
    use crate::i18n::Locale;

    #[link(name = "Vision", kind = "framework")]
    unsafe extern "C" {}

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        static kCGColorSpaceSRGB: *const c_void;
        fn CGColorSpaceCreateWithName(name: *const c_void) -> *const c_void;
        fn CGColorSpaceRelease(space: *const c_void);
        fn CGDataProviderCreateWithData(
            info: *const c_void,
            data: *const c_void,
            size: usize,
            release_data: Option<extern "C" fn(*const c_void, *const c_void, usize)>,
        ) -> *const c_void;
        fn CGDataProviderRelease(provider: *const c_void);
        fn CGImageCreate(
            width: usize,
            height: usize,
            bits_per_component: usize,
            bits_per_pixel: usize,
            bytes_per_row: usize,
            space: *const c_void,
            bitmap_info: u32,
            provider: *const c_void,
            decode: *const f64,
            should_interpolate: bool,
            intent: u32,
        ) -> *const CGImage;
        fn CGImageRelease(image: *const CGImage);
    }

    struct CgGuard<T>(*const T, unsafe extern "C" fn(*const T));
    impl<T> Drop for CgGuard<T> {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` 由对应 CoreGraphics `Create` 函数返回 (+1 引用).
                unsafe { (self.1)(self.0) };
            }
        }
    }

    /// 对已完成不透明拍平与留白预处理的 RGBX8 缓冲执行 `VNRecognizeTextRequest` (`Accurate`).
    pub(super) fn perform_vision_text_observations(
        width: u32,
        height: u32,
        rgbx: &[u8],
        locale: Locale,
        use_language_correction: bool,
    ) -> Result<Retained<NSArray<AnyObject>>, String> {
        let (row_bytes, expected_bytes) = validate_vision_rgbx_bounds(width, height, rgbx.len())?;
        // SAFETY: `validate_vision_rgbx_bounds` 已在边界内独立校验 `width > 0`、`height > 0`、
        // `row_bytes == width * 4` 无溢出且 `rgbx.len() >= expected_bytes == row_bytes * height`;
        // 只读借用 `rgbx` 在本函数内持有且 `_cg_img` / `_dp` 在返回前释放.
        let cg_img_ptr = unsafe {
            let cs_ptr = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
            if cs_ptr.is_null() {
                return Err("CGColorSpaceCreateWithName(kCGColorSpaceSRGB) failed".to_string());
            }
            let _cs = CgGuard(cs_ptr, CGColorSpaceRelease);

            let dp_ptr = CGDataProviderCreateWithData(
                std::ptr::null(),
                rgbx.as_ptr().cast::<c_void>(),
                expected_bytes,
                None,
            );
            if dp_ptr.is_null() {
                return Err("CGDataProviderCreateWithData failed".to_string());
            }
            let _dp = CgGuard(dp_ptr, CGDataProviderRelease);

            // kCGBitmapByteOrderDefault (0) | kCGImageAlphaNoneSkipLast (5) = 不透明 RGBX8
            CGImageCreate(
                width as usize,
                height as usize,
                8,
                32,
                row_bytes,
                cs_ptr,
                5,
                dp_ptr,
                std::ptr::null(),
                false,
                0,
            )
        };
        if cg_img_ptr.is_null() {
            return Err("CGImageCreate failed".to_string());
        }
        let _cg_img = CgGuard(cg_img_ptr, CGImageRelease);

        let req_cls = AnyClass::get(c"VNRecognizeTextRequest")
            .ok_or_else(|| "macOS Vision VNRecognizeTextRequest unavailable".to_string())?;
        let handler_cls = AnyClass::get(c"VNImageRequestHandler")
            .ok_or_else(|| "macOS Vision VNImageRequestHandler unavailable".to_string())?;

        // SAFETY: Objective-C Apple Vision 本地识别 API:
        // - `recognitionLevel = 0` (`VNRequestTextRecognitionLevelAccurate`, CJK 必需)
        // - 显式传入 `recognitionLanguages`, 绝不开启会拖慢 20+ 秒冷启动的 `automaticallyDetectsLanguage`
        // - `minimumTextHeight = 0.0_f32` 确保高分辨率长截屏中的小字不被跳过
        let req: Retained<AnyObject> = unsafe { msg_send![req_cls, new] };
        unsafe {
            let _: () = msg_send![&*req, setRecognitionLevel: 0_isize];
            let _: () = msg_send![&*req, setUsesLanguageCorrection: use_language_correction];
            let _: () = msg_send![&*req, setMinimumTextHeight: 0.0_f32];
        }

        let tags: Vec<Retained<NSString>> = recognition_language_tags(locale)
            .into_iter()
            .map(NSString::from_str)
            .collect();
        let lang_arr: Retained<NSArray<NSString>> = NSArray::from_retained_slice(&tags);
        // SAFETY: `setRecognitionLanguages:` 接收有效 `NSArray<NSString>`.
        unsafe {
            let _: () = msg_send![&*req, setRecognitionLanguages: &*lang_arr];
        }

        let empty_opts: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::new();
        let alloc: Allocated<AnyObject> = unsafe { msg_send![handler_cls, alloc] };
        let handler_opt: Option<Retained<AnyObject>> =
            unsafe { msg_send![alloc, initWithCGImage: cg_img_ptr, options: &*empty_opts] };
        let handler = handler_opt
            .ok_or_else(|| "VNImageRequestHandler initWithCGImage failed".to_string())?;

        let req_arr: Retained<NSArray<AnyObject>> =
            NSArray::from_retained_slice(std::slice::from_ref(&req));
        let mut err_obj: *mut AnyObject = std::ptr::null_mut();
        let performed: bool =
            unsafe { msg_send![&*handler, performRequests: &*req_arr, error: &raw mut err_obj] };
        if !performed {
            let msg = if !err_obj.is_null() {
                let desc: Retained<NSString> = unsafe { msg_send![err_obj, localizedDescription] };
                desc.to_string()
            } else {
                "Vision OCR request failed".to_string()
            };
            return Err(msg);
        }

        let results_opt: Option<Retained<NSArray<AnyObject>>> =
            unsafe { msg_send![&*req, results] };
        Ok(results_opt.unwrap_or_default())
    }

    fn detect_text_lines_vision_view_tile(
        view: RgbView<'_>,
        tx: u32,
        ty: u32,
        tw: u32,
        th: u32,
        locale: Locale,
    ) -> Result<Vec<DetectedFragment>, String> {
        autoreleasepool(|_| {
            let prep = prepare_view_tile_for_vision(view, tx, ty, tw, th, MAX_DETECT_DIM_PX);
            let results = perform_vision_text_observations(
                prep.width,
                prep.height,
                &prep.rgba,
                locale,
                false,
            )?;
            let mut out = Vec::with_capacity(results.count());
            for i in 0..results.count() {
                let obs = results.objectAtIndex(i);
                let cands: Option<Retained<NSArray<AnyObject>>> =
                    unsafe { msg_send![&*obs, topCandidates: 1_usize] };
                let Some(cands) = cands else {
                    continue;
                };
                if cands.is_empty() {
                    continue;
                }
                let cand = cands.objectAtIndex(0);
                let text_ns: Retained<NSString> = unsafe { msg_send![&*cand, string] };
                let text = text_ns.to_string();
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let confidence: f32 = unsafe { msg_send![&*cand, confidence] };
                let bbox: CGRect = unsafe { msg_send![&*obs, boundingBox] };
                let mapped = prep.map_vision_bbox_to_orig(
                    bbox.origin.x,
                    bbox.origin.y,
                    bbox.size.width,
                    bbox.size.height,
                    tw,
                    th,
                );
                let single_sym = is_single_symbol_or_punct(trimmed);
                let strong = if single_sym {
                    confidence >= 0.45
                        && mapped.w >= 4.0
                        && mapped.h >= 6.0
                        && mapped.h <= mapped.w * 3.5
                } else {
                    confidence >= 0.25 && mapped.w >= 4.0 && mapped.h >= 6.0
                };
                let bridgeable = !strong
                    && confidence >= 0.20
                    && mapped.w >= 3.0
                    && mapped.h >= 3.0
                    && mapped.h <= mapped.w * 4.0;
                if strong || bridgeable {
                    out.push(DetectedFragment {
                        rect: mapped,
                        strong,
                    });
                }
            }
            Ok(out)
        })
    }

    pub(super) fn detect_text_lines_macos_vision_view(
        view: RgbView<'_>,
        locale: Locale,
    ) -> Result<Vec<DetectedFragment>, String> {
        let orig_w = view.width();
        let orig_h = view.height();
        if orig_w <= VISION_TILE_TRIGGER_DIM_PX && orig_h <= VISION_TILE_TRIGGER_DIM_PX {
            return detect_text_lines_vision_view_tile(view, 0, 0, orig_w, orig_h, locale);
        }
        // 大尺寸 4K/5K 截图按重叠 2D 网格并行送入 Vision (每块独立 autoreleasepool, 零跨线程 ObjC 共享),
        // 直接从只读视图单次构建留白分块缓冲, 避免 Vision 单帧内部下采样导致 12pt Retina 小字整屏漏检 (obs=0).
        let tiles = compute_vision_tile_rects(orig_w, orig_h);
        let all_frags: Vec<DetectedFragment> = tiles
            .into_par_iter()
            .flat_map(|(tx, ty, tw, th)| {
                let mut frags = detect_text_lines_vision_view_tile(view, tx, ty, tw, th, locale)
                    .unwrap_or_default();
                for f in &mut frags {
                    f.rect.x += tx as f32;
                    f.rect.y += ty as f32;
                }
                frags
            })
            .collect();
        Ok(dedup_overlapping_fragments(all_frags))
    }

    fn recognize_text_boxes_view_tile(
        view: RgbView<'_>,
        tx: u32,
        ty: u32,
        tw: u32,
        th: u32,
        locale: Locale,
    ) -> Result<Vec<(TextLineBox, String)>, String> {
        autoreleasepool(|_| {
            let prep = prepare_view_tile_for_vision(view, tx, ty, tw, th, MAX_RECOGNIZE_DIM_PX);
            let results = perform_vision_text_observations(
                prep.width,
                prep.height,
                &prep.rgba,
                locale,
                true,
            )?;
            let mut boxes: Vec<(TextLineBox, String)> = Vec::with_capacity(results.count());
            for i in 0..results.count() {
                let obs = results.objectAtIndex(i);
                let cands: Option<Retained<NSArray<AnyObject>>> =
                    unsafe { msg_send![&*obs, topCandidates: 1_usize] };
                let Some(cands) = cands else {
                    continue;
                };
                if cands.is_empty() {
                    continue;
                }
                let cand = cands.objectAtIndex(0);
                let confidence: f32 = unsafe { msg_send![&*cand, confidence] };
                if confidence < 0.20 {
                    continue;
                }
                let text_ns: Retained<NSString> = unsafe { msg_send![&*cand, string] };
                let text = text_ns.to_string();
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let bbox: CGRect = unsafe { msg_send![&*obs, boundingBox] };
                let mapped = prep.map_vision_bbox_to_orig(
                    bbox.origin.x,
                    bbox.origin.y,
                    bbox.size.width,
                    bbox.size.height,
                    tw,
                    th,
                );
                boxes.push((mapped, trimmed.to_string()));
            }
            Ok(boxes)
        })
    }

    pub(super) fn recognize_text_macos_vision(
        width: u32,
        height: u32,
        rgba: &[u8],
        locale: Locale,
    ) -> Result<String, String> {
        let view = RgbView::Rgba {
            data: rgba,
            width,
            height,
        };
        // 与 `detect_text_lines_macos_vision_view` 保持一致的尺寸策略:
        // 超过阈值的大尺寸 4K/5K 截图直接走并行 2D 重叠瓦片, 避免先整帧降采样跑一遍 Vision
        // 再回退瓦片造成双倍耗时; 小图仍走单次整帧以保留原有精度.
        let mut boxes = if width <= VISION_TILE_TRIGGER_DIM_PX
            && height <= VISION_TILE_TRIGGER_DIM_PX
        {
            recognize_text_boxes_view_tile(view, 0, 0, width, height, locale)?
        } else {
            let tiles = compute_vision_tile_rects(width, height);
            let tiled: Vec<(TextLineBox, String)> = tiles
                .into_par_iter()
                .flat_map(|(tx, ty, tw, th)| {
                    let mut items = recognize_text_boxes_view_tile(view, tx, ty, tw, th, locale)
                        .unwrap_or_default();
                    for (b, _) in &mut items {
                        b.x += tx as f32;
                        b.y += ty as f32;
                    }
                    items
                })
                .collect();
            dedup_overlapping_text_boxes(tiled)
        };

        if boxes.is_empty() {
            return Ok(String::new());
        }

        // 按阅读顺序聚类: 先按顶部坐标从上到下, 同行按水平 x 从左到右
        boxes.sort_by(|a, b| {
            a.0.mid_y()
                .total_cmp(&b.0.mid_y())
                .then_with(|| a.0.x.total_cmp(&b.0.x))
        });

        struct TextRow {
            items: Vec<(TextLineBox, String)>,
            weighted_mid_y: f32,
            weighted_h: f32,
            total_w: f32,
        }

        let mut rows: Vec<TextRow> = Vec::new();
        for (b, text) in boxes {
            let bh = b.h.max(4.0);
            let bw = b.w.max(1.0);
            let mut matched_idx: Option<(usize, f32)> = None;
            for (idx, row) in rows.iter().enumerate().rev() {
                let r_top = row.weighted_mid_y - row.weighted_h * 0.5;
                let r_bot = row.weighted_mid_y + row.weighted_h * 0.5;
                if b.y > r_bot + row.weighted_h.max(bh) {
                    break;
                }
                let min_h = row.weighted_h.min(bh).max(1.0);
                let overlap_y = (r_bot.min(b.bottom()) - r_top.max(b.y)).max(0.0);
                let diff = (row.weighted_mid_y - b.mid_y()).abs();
                if (overlap_y >= min_h * 0.45 || diff <= min_h * 0.5)
                    && matched_idx.is_none_or(|(_, d)| diff < d)
                {
                    matched_idx = Some((idx, diff));
                }
            }
            if let Some((idx, _)) = matched_idx {
                let row = &mut rows[idx];
                let new_w = row.total_w + bw;
                row.weighted_mid_y = (row.weighted_mid_y * row.total_w + b.mid_y() * bw) / new_w;
                row.weighted_h = (row.weighted_h * row.total_w + bh * bw) / new_w;
                row.total_w = new_w;
                row.items.push((b, text));
            } else {
                rows.push(TextRow {
                    items: vec![(b, text)],
                    weighted_mid_y: b.mid_y(),
                    weighted_h: bh,
                    total_w: bw,
                });
            }
        }

        let joined: Vec<String> = rows
            .into_iter()
            .map(|mut row| {
                row.items.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
                let texts: Vec<String> = row.items.into_iter().map(|(_, t)| t).collect();
                join_line_fragments(&texts)
            })
            .filter(|line| !line.is_empty())
            .collect();
        Ok(joined.join("\n"))
    }
}

#[cfg(target_os = "macos")]
use mac_vision::{detect_text_lines_macos_vision_view, recognize_text_macos_vision};

#[cfg(not(target_os = "macos"))]
fn recognize_text_local_tesseract(
    width: u32,
    height: u32,
    rgba: &[u8],
    locale: Locale,
) -> Result<String, String> {
    use std::io::Write;
    use std::process::{Command, Stdio};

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
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(&png_bytes);
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("tesseract failed: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "macos")]
    use crate::text::TextEngine;

    #[test]
    #[cfg(target_os = "macos")]
    fn local_ocr_recognizes_rendered_english_text_offline() {
        TextEngine::preload_for_locale(Locale::En);
        let (w, h) = (640_u32, 160_u32);
        let mut pm = tiny_skia::Pixmap::new(w, h).expect("pixmap");
        pm.fill(tiny_skia::Color::WHITE);
        TextEngine::global().draw(
            &mut pm.as_mut(),
            "HELLO SNAP 2026",
            48.0,
            52.0,
            44.0,
            [18, 18, 22, 255],
            false,
        );
        let txt = recognize_text_local(w, h, pm.data(), Locale::En).expect("vision ocr ok");
        let upper = txt.to_ascii_uppercase();
        assert!(
            upper.contains("HELLO") && upper.contains("2026"),
            "unexpected Vision OCR output: {txt:?}"
        );
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn detect_text_lines_finds_rendered_text_boxes() {
        TextEngine::preload_for_locale(Locale::En);
        let (w, h) = (720_u32, 220_u32);
        let mut pm = tiny_skia::Pixmap::new(w, h).expect("pixmap");
        pm.fill(tiny_skia::Color::WHITE);
        TextEngine::global().draw(
            &mut pm.as_mut(),
            "FIRST LINE SNAP",
            48.0,
            40.0,
            34.0,
            [18, 18, 22, 255],
            false,
        );
        TextEngine::global().draw(
            &mut pm.as_mut(),
            "SECOND LINE MARKER",
            48.0,
            128.0,
            34.0,
            [18, 18, 22, 255],
            false,
        );
        let lines = detect_text_lines_local(w, h, pm.data(), Locale::En);
        assert!(
            lines.len() >= 2,
            "expected >= 2 detected lines, got {lines:?}"
        );
        assert!(
            lines[0].mid_y() < lines[1].mid_y(),
            "expected top-to-bottom ordering: {lines:?}"
        );
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn detect_text_lines_finds_dark_mode_cjk_and_english_lines() {
        TextEngine::preload_for_locale(Locale::ZhCn);
        let (w, h) = (920_u32, 240_u32);
        let mut pm = tiny_skia::Pixmap::new(w, h).expect("pixmap");
        pm.fill(tiny_skia::Color::from_rgba8(26, 28, 33, 255));
        TextEngine::global().draw(
            &mut pm.as_mut(),
            "智能文字行吸附功能：支持中英文混排",
            44.0,
            40.0,
            32.0,
            [232, 236, 245, 255],
            false,
        );
        TextEngine::global().draw(
            &mut pm.as_mut(),
            "cargo test -p snap --release",
            44.0,
            134.0,
            32.0,
            [140, 210, 250, 255],
            false,
        );
        let lines = detect_text_lines_local(w, h, pm.data(), Locale::ZhCn);
        assert!(
            lines.len() >= 2,
            "expected >= 2 dark-mode CJK+EN lines, got {lines:?}"
        );
        assert!(
            lines[0].mid_y() < lines[1].mid_y(),
            "expected top-to-bottom ordering: {lines:?}"
        );
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn detect_text_lines_normalizes_height_across_mixed_same_size_terminal_lines() {
        TextEngine::preload_for_locale(Locale::ZhCn);
        let (w, h) = (1160_u32, 340_u32);
        let mut pm = tiny_skia::Pixmap::new(w, h).expect("pixmap");
        pm.fill(tiny_skia::Color::from_rgba8(22, 24, 30, 255));

        let rows = [
            ("run = core + sum", [230, 235, 245, 255], false),
            (
                "自动融合成完整行，同时保留侧边栏与正文间距。",
                [235, 238, 246, 255],
                false,
            ),
            (
                "packages/snap/src/plugin/marker.rs",
                [110, 200, 255, 255],
                true,
            ),
            (
                "fn merge_same_line_boxes(lines: Vec<TextLineBox>)",
                [180, 230, 175, 255],
                false,
            ),
            (
                "白边距起笔或后台探测刚完成，一旦划入文字区立即切换",
                [235, 238, 246, 255],
                false,
            ),
        ];

        let mut underline_paint = tiny_skia::Paint::default();
        underline_paint.set_color(tiny_skia::Color::from_rgba8(110, 200, 255, 255));
        for (idx, (text, color, underline)) in rows.iter().enumerate() {
            let y = 26.0 + (idx as f32) * 58.0;
            TextEngine::global().draw(&mut pm.as_mut(), text, 40.0, y, 30.0, *color, true);
            if *underline {
                let (tw, _) = TextEngine::global().measure(text, 30.0, true);
                if let Some(rect) = tiny_skia::Rect::from_xywh(40.0, y + 32.0, tw, 2.0) {
                    pm.fill_rect(
                        rect,
                        &underline_paint,
                        tiny_skia::Transform::identity(),
                        None,
                    );
                }
            }
        }

        let lines = detect_text_lines_local(w, h, pm.data(), Locale::ZhCn);
        assert_eq!(
            lines.len(),
            5,
            "expected all 5 terminal lines without mid-word split: {lines:?}"
        );
        let min_h = lines.iter().map(|l| l.h).fold(f32::INFINITY, f32::min);
        let max_h = lines.iter().map(|l| l.h).fold(0.0_f32, f32::max);
        assert!(
            max_h - min_h <= 0.5,
            "expected consistent normalized heights across same-size lines, got min={min_h}, max={max_h}, lines={lines:?}"
        );
        // Underlined colored path line should cover full path width, not clip mid-word
        assert!(
            lines[2].w > 320.0,
            "expected full underlined path width, got {:?}",
            lines[2]
        );
        // Adjacent lines must not vertically overlap, and every line box must cover rendered glyph tops/bottoms
        for pair in lines.windows(2) {
            assert!(
                pair[0].bottom() < pair[1].y,
                "adjacent lines should not overlap: {:?} vs {:?}",
                pair[0],
                pair[1]
            );
        }
        let pm_data = pm.data();
        for (idx, line) in lines.iter().enumerate() {
            if rows[idx].2 {
                // Skip synthetic underline bar drawn 4px below baseline on Line 2
                continue;
            }
            let y_center = 26.0 + (idx as f32) * 58.0 + 16.0;
            let sy0 = (y_center - 24.0).max(0.0) as usize;
            let sy1 = ((y_center + 28.0) as usize).min(h as usize);
            let mut g_top = sy1;
            let mut g_bot = sy0;
            for y in sy0..sy1 {
                let mut bright = 0_usize;
                for x in 36..(w as usize).min(960) {
                    let off = (y * (w as usize) + x) * 4;
                    if pm_data[off].abs_diff(22) >= 26
                        || pm_data[off + 1].abs_diff(24) >= 26
                        || pm_data[off + 2].abs_diff(30) >= 26
                    {
                        bright += 1;
                    }
                }
                if bright >= 4 {
                    g_top = g_top.min(y);
                    g_bot = g_bot.max(y);
                }
            }
            assert!(
                line.y <= (g_top as f32) + 1.5 && line.bottom() >= (g_bot as f32) - 1.5,
                "line {idx} box [{:.1}..{:.1}] clipped rendered glyph ink [{g_top}..{g_bot}]",
                line.y,
                line.bottom()
            );
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn detect_text_lines_returns_empty_on_blank_and_ui_divider_canvases() {
        let (w, h) = (640_u32, 300_u32);
        let mut dark = tiny_skia::Pixmap::new(w, h).expect("pixmap");
        dark.fill(tiny_skia::Color::from_rgba8(22, 24, 30, 255));
        assert!(
            detect_text_lines_local(w, h, dark.data(), Locale::ZhCn).is_empty(),
            "blank dark canvas must produce 0 lines"
        );

        let mut light = tiny_skia::Pixmap::new(w, h).expect("pixmap");
        light.fill(tiny_skia::Color::WHITE);
        assert!(
            detect_text_lines_local(w, h, light.data(), Locale::En).is_empty(),
            "blank light canvas must produce 0 lines"
        );

        // Subtle horizontal UI divider + solid panel rectangle without any text
        let mut paint = tiny_skia::Paint::default();
        paint.set_color(tiny_skia::Color::from_rgba8(64, 68, 78, 255));
        if let Some(div) = tiny_skia::Rect::from_xywh(40.0, 140.0, 560.0, 2.0) {
            dark.fill_rect(div, &paint, tiny_skia::Transform::identity(), None);
        }
        assert!(
            detect_text_lines_local(w, h, dark.data(), Locale::ZhCn).is_empty(),
            "non-text UI divider canvas must produce 0 lines"
        );
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn local_ocr_recognizes_small_dark_mode_colored_cjk_and_code() {
        TextEngine::preload_for_locale(Locale::ZhCn);
        let (w, h) = (640_u32, 76_u32);
        let mut pm = tiny_skia::Pixmap::new(w, h).expect("pixmap");
        pm.fill(tiny_skia::Color::from_rgba8(24, 26, 32, 255));
        TextEngine::global().draw(
            &mut pm.as_mut(),
            "识别精度 packages/snap/src/ocr.rs",
            8.0,
            22.0,
            22.0,
            [110, 200, 255, 255],
            true,
        );
        let txt = recognize_text_local(w, h, pm.data(), Locale::ZhCn).expect("vision ocr ok");
        assert!(
            txt.contains("识别") && txt.contains("ocr.rs"),
            "expected small dark-mode CJK+code recognition, got {txt:?}"
        );
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn local_ocr_tiles_4k_canvas_directly_for_text_recognition() {
        TextEngine::preload_for_locale(Locale::En);
        let (w, h) = (3840_u32, 2160_u32);
        let mut pm = tiny_skia::Pixmap::new(w, h).expect("pixmap");
        pm.fill(tiny_skia::Color::WHITE);
        TextEngine::global().draw(
            &mut pm.as_mut(),
            "SNAP4K TILE RECOGNITION",
            80.0,
            100.0,
            34.0,
            [18, 18, 22, 255],
            true,
        );
        TextEngine::global().draw(
            &mut pm.as_mut(),
            "BOTTOM SEAM CHECK",
            1400.0,
            1320.0,
            34.0,
            [18, 18, 22, 255],
            true,
        );
        let txt = recognize_text_local(w, h, pm.data(), Locale::En).expect("vision ocr ok");
        let upper = txt.to_ascii_uppercase();
        assert!(
            upper.contains("SNAP4K") && upper.contains("BOTTOM") && upper.contains("SEAM"),
            "expected direct 4K tiled Vision recognition to include both lines, got {txt:?}"
        );
    }

    #[test]
    fn merge_same_line_boxes_fuses_fragments_and_preserves_columns() {
        let raw = vec![
            TextLineBox {
                x: 420.0,
                y: 50.0,
                w: 180.0,
                h: 22.0,
            },
            TextLineBox {
                x: 60.0,
                y: 51.0,
                w: 120.0,
                h: 20.0,
            },
            TextLineBox {
                x: 205.0,
                y: 49.0,
                w: 95.0,
                h: 22.0,
            },
        ];
        let merged = merge_same_line_boxes(raw);
        assert_eq!(merged.len(), 2, "expected 2 columns: {merged:?}");
        assert!((merged[0].x - 60.0).abs() < 0.01);
        assert!((merged[0].right() - 300.0).abs() < 0.01);
        assert!((merged[1].x - 420.0).abs() < 0.01);
    }

    #[test]
    fn merge_same_line_boxes_resists_tall_outlier_and_interleaved_columns() {
        let raw = vec![
            TextLineBox {
                x: 40.0,
                y: 100.0,
                w: 160.0,
                h: 24.0,
            },
            // Right column slightly shifted vertically
            TextLineBox {
                x: 460.0,
                y: 103.0,
                w: 150.0,
                h: 24.0,
            },
            TextLineBox {
                x: 212.0,
                y: 100.0,
                w: 140.0,
                h: 24.0,
            },
            // Narrow tall noisy fragment on left column line
            TextLineBox {
                x: 356.0,
                y: 91.0,
                w: 18.0,
                h: 42.0,
            },
        ];
        let merged = merge_same_line_boxes(raw);
        assert_eq!(merged.len(), 2, "expected 2 column spans: {merged:?}");
        assert!((merged[0].x - 40.0).abs() < 0.01);
        assert!((merged[0].right() - 374.0).abs() < 0.01);
        assert!(
            (merged[0].h - 24.0).abs() < 0.5,
            "narrow tall outlier must not bloat line height: {:?}",
            merged[0]
        );
        assert!((merged[1].x - 460.0).abs() < 0.01);
    }

    #[test]
    fn normalize_line_heights_unifies_same_size_cohort_and_preserves_heading() {
        let mut lines = vec![
            // Large heading (distinct font size)
            TextLineBox {
                x: 40.0,
                y: 20.0,
                w: 280.0,
                h: 46.0,
            },
            // Uniform 30px pitch body lines with noisy tight heights + x-height dip
            TextLineBox {
                x: 40.0,
                y: 96.0,
                w: 320.0,
                h: 22.0,
            },
            TextLineBox {
                x: 40.0,
                y: 129.5,
                w: 120.0,
                h: 15.0,
            },
            TextLineBox {
                x: 40.0,
                y: 154.5,
                w: 360.0,
                h: 25.0,
            },
            TextLineBox {
                x: 40.0,
                y: 185.0,
                w: 340.0,
                h: 24.0,
            },
            TextLineBox {
                x: 40.0,
                y: 211.5,
                w: 310.0,
                h: 31.0,
            },
        ];

        normalize_line_heights(&mut lines, 300.0);

        // Heading stays large and distinct from body lines
        assert!(
            (lines[0].h - 46.0).abs() < 0.5,
            "heading height should be preserved: {:?}",
            lines[0]
        );
        // All 5 body lines share identical normalized height (p80, capped at <= 30 * 0.96 = 28.8)
        let body_h = lines[1].h;
        assert!(
            (22.0..=28.85).contains(&body_h),
            "unexpected normalized body height {body_h}: {lines:?}"
        );
        for l in &lines[1..] {
            assert!(
                (l.h - body_h).abs() < 0.01,
                "body line heights must match exactly: {lines:?}"
            );
        }
    }

    #[test]
    fn prepare_rgba_for_vision_pads_and_maps_coordinates_exact() {
        // 80x40 small dark image with a white pixel in the middle -> triggers 2x upscale + 16px pad
        let (w, h) = (80_u32, 40_u32);
        let mut rgba = vec![0_u8; (w * h * 4) as usize];
        for px in rgba.as_chunks_mut::<4>().0 {
            *px = [20, 24, 30, 255];
        }
        let prep = prepare_rgba_for_vision(w, h, &rgba, MAX_DETECT_DIM_PX);
        assert_eq!(prep.pad_px, VISION_BORDER_PAD_PX);
        assert_eq!(prep.width, w * 2 + VISION_BORDER_PAD_PX * 2);
        assert_eq!(prep.height, h * 2 + VISION_BORDER_PAD_PX * 2);
        assert_eq!(&prep.rgba[0..4], &[20, 24, 30, 255]);

        // Map a known normalized Vision box corresponding to orig [10..50, 8..28]
        let vx0 = (10.0 * prep.scale_x + f64::from(prep.pad_px)) / f64::from(prep.width);
        let vx1 = (50.0 * prep.scale_x + f64::from(prep.pad_px)) / f64::from(prep.width);
        let vy_top = (8.0 * prep.scale_y + f64::from(prep.pad_px)) / f64::from(prep.height);
        let vy_bot = (28.0 * prep.scale_y + f64::from(prep.pad_px)) / f64::from(prep.height);
        let origin_y = 1.0 - vy_bot;
        let size_h = vy_bot - vy_top;

        let mapped = prep.map_vision_bbox_to_orig(vx0, origin_y, vx1 - vx0, size_h, w, h);
        assert!((mapped.x - 10.0).abs() < 0.05);
        assert!((mapped.y - 8.0).abs() < 0.05);
        assert!((mapped.w - 40.0).abs() < 0.05);
        assert!((mapped.h - 20.0).abs() < 0.05);
    }

    #[test]
    fn join_line_fragments_avoids_cjk_spaces_and_keeps_latin_spaces() {
        let cjk = vec!["智能文字行".to_string(), "吸附功能".to_string()];
        assert_eq!(join_line_fragments(&cjk), "智能文字行吸附功能");

        let latin = vec!["cargo".to_string(), "test".to_string(), "-p".to_string()];
        assert_eq!(join_line_fragments(&latin), "cargo test -p");

        let mixed = vec!["支持".to_string(), "Vision".to_string(), "引擎".to_string()];
        assert_eq!(join_line_fragments(&mixed), "支持Vision引擎");

        assert!(is_single_symbol_or_punct(""));
        assert!(is_single_symbol_or_punct("|"));
        assert!(is_single_symbol_or_punct("."));
        assert!(!is_single_symbol_or_punct("A"));
        assert!(!is_single_symbol_or_punct("中"));
        assert!(!is_single_symbol_or_punct("=="));
    }

    #[test]
    fn merge_same_line_fragments_bridges_weak_operators_and_drops_isolated_noise() {
        let frags = vec![
            // Leading "(Accurate" (strong)
            DetectedFragment {
                rect: TextLineBox {
                    x: 40.0,
                    y: 100.0,
                    w: 150.0,
                    h: 24.0,
                },
                strong: true,
            },
            // Thin "=" operator (bridgeable, h=5px)
            DetectedFragment {
                rect: TextLineBox {
                    x: 204.0,
                    y: 110.0,
                    w: 14.0,
                    h: 5.0,
                },
                strong: false,
            },
            // "0" (strong)
            DetectedFragment {
                rect: TextLineBox {
                    x: 230.0,
                    y: 102.0,
                    w: 16.0,
                    h: 20.0,
                },
                strong: true,
            },
            // Thin "+" operator (bridgeable, h=5px)
            DetectedFragment {
                rect: TextLineBox {
                    x: 258.0,
                    y: 109.5,
                    w: 14.0,
                    h: 5.0,
                },
                strong: false,
            },
            // Trailing "显式 recognition_" (strong)
            DetectedFragment {
                rect: TextLineBox {
                    x: 286.0,
                    y: 100.0,
                    w: 220.0,
                    h: 24.0,
                },
                strong: true,
            },
            // Isolated weak noise on a blank row below -> must be discarded
            DetectedFragment {
                rect: TextLineBox {
                    x: 120.0,
                    y: 220.0,
                    w: 10.0,
                    h: 5.0,
                },
                strong: false,
            },
        ];

        let merged = merge_same_line_fragments(frags, None);
        assert_eq!(
            merged.len(),
            1,
            "expected single merged line and discarded isolated weak noise: {merged:?}"
        );
        assert!((merged[0].x - 40.0).abs() < 0.01);
        assert!((merged[0].right() - 506.0).abs() < 0.01);
        assert!(
            (merged[0].h - 24.0).abs() < 0.5,
            "thin bridgeable operators must not shrink line height: {:?}",
            merged[0]
        );
    }

    #[test]
    fn pixel_ink_gap_bridge_merges_dropped_operators_and_preserves_columns() {
        let (w, h) = (640_u32, 120_u32);
        let mut rgba = vec![0_u8; (w * h * 4) as usize];
        for px in rgba.as_chunks_mut::<4>().0 {
            *px = [22, 24, 30, 255];
        }
        // Paint bright foreground "= 0 +" glyphs inside gap x=[180..256], y=[44..64] (~3.2 * h)
        let mut paint_rect = |rx: usize, ry: usize, rw: usize, rh: usize| {
            for y in ry..(ry + rh).min(h as usize) {
                for x in rx..(rx + rw).min(w as usize) {
                    let idx = (y * (w as usize) + x) * 4;
                    rgba[idx] = 235;
                    rgba[idx + 1] = 240;
                    rgba[idx + 2] = 248;
                }
            }
        };
        // "="
        paint_rect(192, 50, 12, 2);
        paint_rect(192, 56, 12, 2);
        // "0"
        paint_rect(214, 46, 10, 16);
        // "+"
        paint_rect(236, 53, 12, 2);
        paint_rect(241, 48, 2, 12);

        // Paint a 2px vertical sidebar column divider at x=470..472 spanning full canvas height
        paint_rect(470, 0, 2, h as usize);

        let frags = vec![
            // Left segment "(Accurate"
            DetectedFragment {
                rect: TextLineBox {
                    x: 40.0,
                    y: 42.0,
                    w: 140.0,
                    h: 24.0,
                },
                strong: true,
            },
            // Right segment "显式 recognition_" (gap = 76px = 3.17 * h, "= 0 +" dropped by OCR)
            DetectedFragment {
                rect: TextLineBox {
                    x: 256.0,
                    y: 42.0,
                    w: 160.0,
                    h: 24.0,
                },
                strong: true,
            },
            // Separate right column past bordered gutter (gap = 108px = 4.5 * h, only 2px vertical border)
            DetectedFragment {
                rect: TextLineBox {
                    x: 524.0,
                    y: 42.0,
                    w: 96.0,
                    h: 24.0,
                },
                strong: true,
            },
        ];

        let probe = |x0: f32, x1: f32, mid_y: f32, ref_h: f32| {
            has_text_ink_in_gap_rgba(&rgba, w, h, x0, x1, mid_y, ref_h)
        };
        let merged = merge_same_line_fragments(frags, Some(&probe));
        assert_eq!(
            merged.len(),
            2,
            "expected ink-filled operator gap bridged and vertical-bordered column preserved: {merged:?}"
        );
        assert!((merged[0].x - 40.0).abs() < 0.01);
        assert!((merged[0].right() - 416.0).abs() < 0.01);
        assert!((merged[1].x - 524.0).abs() < 0.01);

        // Pure blank gutter with no ink at all also stays separate
        assert!(!has_text_ink_in_gap_rgba(
            &rgba, w, h, 420.0, 464.0, 54.0, 24.0
        ));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn detect_text_lines_keeps_mixed_operator_line_unsplit() {
        TextEngine::preload_for_locale(Locale::ZhCn);
        let (w, h) = (1280_u32, 140_u32);
        let mut pm = tiny_skia::Pixmap::new(w, h).expect("pixmap");
        pm.fill(tiny_skia::Color::from_rgba8(22, 24, 30, 255));
        TextEngine::global().draw(
            &mut pm.as_mut(),
            "zeTextRequest (Accurate = 0 + 显式 recognition_language_tags",
            28.0,
            48.0,
            30.0,
            [232, 236, 245, 255],
            true,
        );
        let lines = detect_text_lines_local(w, h, pm.data(), Locale::ZhCn);
        assert_eq!(
            lines.len(),
            1,
            "expected mixed operator + CJK line to remain 1 continuous TextLineBox: {lines:?}"
        );
        assert!(
            lines[0].w > 820.0,
            "expected merged line to span both (Accurate and recognition_language_tags: {:?}",
            lines[0]
        );
    }

    #[test]
    fn extend_boxes_to_adjacent_ink_captures_trailing_and_leading_symbols_without_hardcoding() {
        let (w, h) = (560_u32, 120_u32);
        let mut rgba = vec![0_u8; (w * h * 4) as usize];
        for px in rgba.as_chunks_mut::<4>().0 {
            *px = [22, 24, 30, 255];
        }
        // Paint a tinted inline-code pill background inside the first box (60..240)
        // to verify per-side background sampling still captures trailing "。" on the outer dark bg
        for y in 42..68 {
            for x in 60..240 {
                let idx = (y * (w as usize) + x) * 4;
                rgba[idx] = 70;
                rgba[idx + 1] = 150;
                rgba[idx + 2] = 95;
            }
        }
        let mut paint_rect = |rx: usize, ry: usize, rw: usize, rh: usize| {
            for y in ry..(ry + rh).min(h as usize) {
                for x in rx..(rx + rw).min(w as usize) {
                    let idx = (y * (w as usize) + x) * 4;
                    rgba[idx] = 235;
                    rgba[idx + 1] = 240;
                    rgba[idx + 2] = 248;
                }
            }
        };

        // Leading bullet "•" at x=46..52 (gap 8px left of box x=60)
        paint_rect(46, 51, 6, 6);
        // Trailing "。" hollow circle glyph at x=250..262 (gap 10px right of box right=240)
        paint_rect(250, 56, 12, 2);
        paint_rect(250, 64, 12, 2);
        paint_rect(250, 56, 2, 10);
        paint_rect(260, 56, 2, 10);

        // Vertical 2px column border at x=290..292 spanning full height -> must act as barrier
        paint_rect(290, 0, 2, h as usize);
        // Solid chrome block at x=460..480 (100% filled over band) -> must be rejected
        paint_rect(460, 36, 20, 40);

        let mut lines = vec![
            TextLineBox {
                x: 60.0,
                y: 42.0,
                w: 180.0,
                h: 26.0,
            },
            // Second column to the right of the vertical border, ending near solid block
            TextLineBox {
                x: 320.0,
                y: 42.0,
                w: 130.0,
                h: 26.0,
            },
        ];

        extend_boxes_to_adjacent_ink_rgba(&mut lines, &rgba, w, h);

        // First box extends left to cover leading "•" (x <= 46) and right to cover trailing "。" (right >= 262)
        assert!(
            lines[0].x <= 46.5,
            "expected left extension to cover leading bullet: {:?}",
            lines[0]
        );
        assert!(
            lines[0].right() >= 262.0 && lines[0].right() < 288.0,
            "expected right extension to cover trailing punctuation without hitting divider: {:?}",
            lines[0]
        );
        // Second box must NOT leak into vertical border on left or solid UI block on right
        assert!(
            (lines[1].x - 320.0).abs() < 0.01,
            "second column must not leak left into blank/divider: {:?}",
            lines[1]
        );
        assert!(
            (lines[1].right() - 450.0).abs() < 0.01,
            "second column must reject adjacent solid chrome block: {:?}",
            lines[1]
        );
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn detect_text_lines_covers_general_symbols_and_punctuation_dark_and_light() {
        TextEngine::preload_for_locale(Locale::ZhCn);
        let samples = [
            "clippy -D warnings、cargo test --workspace 全绿)。",
            "标点测试：逗号，分号；冒号：叹号！问号？省略号…破折号—",
            "ASCII: end. comma, semi; colon: paren) brack] brace} angle>",
            "• bullet 'single' \"double\" `backtick` -> => :: != <= >= && ||",
            "prefix $HOME #tag @user _under \\slash /path/to/file.rs ~ ^ %",
        ];

        for dark in [true, false] {
            let (w, h) = (1280_u32, 360_u32);
            let mut pm = tiny_skia::Pixmap::new(w, h).expect("pixmap");
            if dark {
                pm.fill(tiny_skia::Color::from_rgba8(22, 24, 30, 255));
            } else {
                pm.fill(tiny_skia::Color::WHITE);
            }
            let fg = if dark {
                [232, 236, 245, 255]
            } else {
                [20, 22, 26, 255]
            };

            let mut expected_spans = Vec::with_capacity(samples.len());
            for (idx, text) in samples.iter().enumerate() {
                let y = 24.0 + (idx as f32) * 62.0;
                let (tw, _) = TextEngine::global().measure(text, 26.0, true);
                TextEngine::global().draw(&mut pm.as_mut(), text, 40.0, y, 26.0, fg, true);
                expected_spans.push((40.0_f32, 40.0 + tw));
            }

            let lines = detect_text_lines_local(w, h, pm.data(), Locale::ZhCn);
            assert_eq!(
                lines.len(),
                samples.len(),
                "dark={dark}: expected {} unsplit symbol lines, got {lines:?}",
                samples.len()
            );

            // Height consistency across all 5 general-symbol lines
            let min_h = lines.iter().map(|l| l.h).fold(f32::INFINITY, f32::min);
            let max_h = lines.iter().map(|l| l.h).fold(0.0_f32, f32::max);
            assert!(
                max_h - min_h <= 0.5,
                "dark={dark}: expected uniform line heights across symbol lines, min={min_h}, max={max_h}"
            );

            // Every line must cover leading and trailing symbols (within generous 10px glyph bearing slack)
            for (idx, (line, &(exp_x, exp_r))) in lines.iter().zip(&expected_spans).enumerate() {
                assert!(
                    line.x <= exp_x + 10.0 && line.right() >= exp_r - 14.0,
                    "dark={dark} line {idx} ({:?}) clipped leading/trailing symbols: got [{:.1}..{:.1}], expected [{:.1}..{:.1}]",
                    samples[idx],
                    line.x,
                    line.right(),
                    exp_x,
                    exp_r
                );
            }

            // 确定性模拟 macOS 26 Vision 把第 3 行包围盒截短到 954.1 的情况:
            // 横向扩展必须能恢复尾部 "&& ||" 的高窄竖笔画覆盖 (right >= 981).
            let mut truncated = lines.clone();
            truncated[3].w = (954.1 - truncated[3].x).max(1.0);
            extend_boxes_to_adjacent_ink_rgba(&mut truncated, pm.data(), w, h);
            assert!(
                truncated[3].right() >= 981.0,
                "dark={dark}: expected truncated Vision box (right=954.1) to recover trailing symbols, got {:?}",
                truncated[3]
            );
        }
    }

    #[test]
    fn vision_tile_grid_and_overlap_dedup_cover_4k_without_duplicates() {
        let tiles = compute_vision_tile_rects(3840, 2160);
        assert_eq!(tiles.len(), 6, "expected 3x2 tile grid for 4K: {tiles:?}");
        // Every tile stays <= VISION_TILE_MAX_DIM_PX and tiles fully cover 0..3840 x 0..2160
        let mut max_x = 0_u32;
        let mut max_y = 0_u32;
        for &(tx, ty, tw, th) in &tiles {
            assert!(tw <= VISION_TILE_MAX_DIM_PX && th <= VISION_TILE_MAX_DIM_PX);
            max_x = max_x.max(tx + tw);
            max_y = max_y.max(ty + th);
        }
        assert_eq!(max_x, 3840);
        assert_eq!(max_y, 2160);

        // Verify crop_rgba_tile extracts exact pixel coordinates (x=10,y=5 -> tile local 2,1)
        let mut img = vec![0_u8; 32 * 16 * 4];
        img[(5 * 32 + 10) * 4] = 123;
        let tile = crop_rgba_tile(&img, 32, 8, 4, 10, 8);
        assert_eq!(tile[12 * 4], 123);

        // Dedup removes high-IoU duplicate & contained seam sliver while keeping adjacent seam segments
        let frags = vec![
            DetectedFragment {
                rect: TextLineBox {
                    x: 100.0,
                    y: 40.0,
                    w: 1200.0,
                    h: 24.0,
                },
                strong: true,
            },
            // Near-duplicate from overlapping tile
            DetectedFragment {
                rect: TextLineBox {
                    x: 102.0,
                    y: 40.0,
                    w: 1196.0,
                    h: 24.0,
                },
                strong: true,
            },
            // Contained tiny seam fragment
            DetectedFragment {
                rect: TextLineBox {
                    x: 1250.0,
                    y: 41.0,
                    w: 44.0,
                    h: 22.0,
                },
                strong: true,
            },
            // Continuation in next horizontal tile (only 96px overlap -> kept for seam stitching!)
            DetectedFragment {
                rect: TextLineBox {
                    x: 1248.0,
                    y: 40.0,
                    w: 700.0,
                    h: 24.0,
                },
                strong: true,
            },
        ];
        let deduped = dedup_overlapping_fragments(frags);
        assert_eq!(
            deduped.len(),
            2,
            "expected duplicate & contained sliver dropped while keeping seam continuation: {deduped:?}"
        );
    }

    #[test]
    fn extend_boxes_captures_tall_vertical_glyph_strokes_not_like_solid_blocks() {
        // 模拟 Vision 在 macOS 26 上把包围盒截短在操作符 "&&" 之后:
        // 尾部 "||" 是两条高窄竖笔画, 在文字带内填充率接近 100%, 不能被误判成实心 UI 色块.
        let (w, h) = (320_u32, 200_u32);
        let mut rgba = vec![0_u8; (w * h * 4) as usize];
        for px in rgba.as_chunks_mut::<4>().0 {
            *px = [22, 24, 30, 255];
        }
        let mut paint_rect = |rx: usize, ry: usize, rw: usize, rh: usize| {
            for y in ry..(ry + rh).min(h as usize) {
                for x in rx..(rx + rw).min(w as usize) {
                    let idx = (y * (w as usize) + x) * 4;
                    rgba[idx] = 232;
                    rgba[idx + 1] = 236;
                    rgba[idx + 2] = 245;
                }
            }
        };
        // Row 0: 截短包围盒右边界 114, 紧邻空白后是两条 4px 宽、26px 高的竖线 "||"
        paint_rect(120, 37, 4, 26);
        paint_rect(132, 37, 4, 26);
        // Row 1: 20px 宽实心 UI 色块, 必须继续被拒绝
        paint_rect(200, 110, 20, 60);

        let mut lines = vec![
            TextLineBox {
                x: 40.0,
                y: 36.0,
                w: 74.0,
                h: 28.0,
            },
            TextLineBox {
                x: 40.0,
                y: 130.0,
                w: 150.0,
                h: 28.0,
            },
        ];
        extend_boxes_to_adjacent_ink_rgba(&mut lines, &rgba, w, h);

        assert!(
            (lines[0].right() - 136.0).abs() < 0.01,
            "expected tall vertical bars (||) captured to right=136, got {:?}",
            lines[0]
        );
        assert!(
            (lines[1].right() - 190.0).abs() < 0.01,
            "expected wide solid UI block still rejected, got {:?}",
            lines[1]
        );
    }

    #[test]
    fn extend_boxes_captures_trailing_punct_but_stops_before_dashed_and_solid_rules() {
        let (w, h) = (560_u32, 260_u32);
        let mut rgba = vec![0_u8; (w * h * 4) as usize];
        for px in rgba.as_chunks_mut::<4>().0 {
            *px = [22, 24, 30, 255];
        }
        let mut paint_rect = |rx: usize, ry: usize, rw: usize, rh: usize| {
            for y in ry..(ry + rh).min(h as usize) {
                for x in rx..(rx + rw).min(w as usize) {
                    let idx = (y * (w as usize) + x) * 4;
                    rgba[idx] = 230;
                    rgba[idx + 1] = 235;
                    rgba[idx + 2] = 245;
                }
            }
        };

        // Row 1 (y=30..56): trailing "。" at x=206..218, then repeating dashes "---------" starting at x=224
        paint_rect(206, 44, 12, 2);
        paint_rect(206, 52, 12, 2);
        paint_rect(206, 44, 2, 10);
        paint_rect(216, 44, 2, 10);
        for d in 0..8 {
            paint_rect(224 + d * 12, 43, 8, 2);
        }

        // Row 2 (y=110..136): compact ellipsis "..." at x=204..220 followed by blank
        paint_rect(204, 130, 3, 3);
        paint_rect(210, 130, 3, 3);
        paint_rect(216, 130, 3, 3);

        // Row 3 (y=190..216): solid 2px horizontal <hr> rule immediately right at x=204..320
        paint_rect(204, 203, 116, 2);

        let mut lines = vec![
            TextLineBox {
                x: 40.0,
                y: 30.0,
                w: 160.0,
                h: 26.0,
            },
            TextLineBox {
                x: 40.0,
                y: 110.0,
                w: 160.0,
                h: 26.0,
            },
            TextLineBox {
                x: 40.0,
                y: 190.0,
                w: 160.0,
                h: 26.0,
            },
        ];

        extend_boxes_to_adjacent_ink_rgba(&mut lines, &rgba, w, h);

        // Row 1 captures "。" (right >= 218) and stops BEFORE the repeating dashes (right < 224)
        assert!(
            lines[0].right() >= 218.0 && lines[0].right() <= 222.0,
            "expected trailing 。 captured without bleeding into dashed rule: {:?}",
            lines[0]
        );
        // Row 2 captures compact "..." ellipsis (right >= 219)
        assert!(
            lines[1].right() >= 219.0 && lines[1].right() <= 224.0,
            "expected compact ellipsis ... captured: {:?}",
            lines[1]
        );
        // Row 3 does NOT bleed into the solid <hr> rule
        assert!(
            (lines[2].right() - 200.0).abs() < 0.01,
            "expected solid horizontal rule rejected: {:?}",
            lines[2]
        );
    }

    #[test]
    fn normalize_line_heights_preserves_large_heading_closely_above_body_line() {
        let mut lines = vec![
            // 46px heading (y=20..66, mid_y=43) with clean 8px margin above 24px body (dy=43)
            TextLineBox {
                x: 40.0,
                y: 20.0,
                w: 320.0,
                h: 46.0,
            },
            TextLineBox {
                x: 40.0,
                y: 74.0,
                w: 360.0,
                h: 24.0,
            },
            TextLineBox {
                x: 40.0,
                y: 104.0,
                w: 350.0,
                h: 24.0,
            },
        ];
        normalize_line_heights(&mut lines, 300.0);
        assert!(
            (lines[0].h - 46.0).abs() < 0.1,
            "46px heading above 24px body must not be shrunk: {:?}",
            lines[0]
        );
        assert!((lines[1].h - 24.0).abs() < 0.1);
        assert!((lines[2].h - 24.0).abs() < 0.1);
    }

    #[test]
    fn muted_low_contrast_comment_punctuation_bridges_and_extends() {
        // One Dark comment bg [40,44,52] with anti-aliased muted punctuation [70,74,82] (diff=30)
        let (w, h) = (460_u32, 100_u32);
        let mut rgba = vec![0_u8; (w * h * 4) as usize];
        for px in rgba.as_chunks_mut::<4>().0 {
            *px = [40, 44, 52, 255];
        }
        let mut paint_dim = |rx: usize, ry: usize, rw: usize, rh: usize| {
            for y in ry..(ry + rh).min(h as usize) {
                for x in rx..(rx + rw).min(w as usize) {
                    let idx = (y * (w as usize) + x) * 4;
                    rgba[idx] = 70;
                    rgba[idx + 1] = 74;
                    rgba[idx + 2] = 82;
                }
            }
        };
        // Dimmed "= 0" in gap [180..256]
        paint_dim(196, 48, 12, 2);
        paint_dim(196, 54, 12, 2);
        paint_dim(220, 44, 10, 14);
        // Dimmed trailing ";" at [394..398]
        paint_dim(394, 48, 3, 12);

        assert!(has_text_ink_in_gap_rgba(
            &rgba, w, h, 180.0, 256.0, 50.0, 24.0
        ));

        let mut lines = vec![TextLineBox {
            x: 40.0,
            y: 38.0,
            w: 348.0,
            h: 24.0,
        }];
        extend_boxes_to_adjacent_ink_rgba(&mut lines, &rgba, w, h);
        assert!(
            lines[0].right() >= 397.0,
            "expected dimmed comment semicolon captured: {:?}",
            lines[0]
        );
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn detect_text_lines_recalls_small_retina_text_on_4k_tiled_canvas() {
        TextEngine::preload_for_locale(Locale::ZhCn);
        let (w, h) = (3840_u32, 2160_u32);
        let mut pm = tiny_skia::Pixmap::new(w, h).expect("pixmap");
        pm.fill(tiny_skia::Color::from_rgba8(24, 26, 32, 255));

        // 6 lines of 24px (12pt @ 2x Retina) spanning across vertical tile seam x=1344 and bottom tile y>1128
        let ys = [80.0_f32, 124.0, 168.0, 1260.0, 1304.0, 1348.0];
        let long_text = "packages/snap/src/ocr.rs: VNRecognizeTextRequest (Accurate = 0 + 显式标点) — 4K Retina 2D 分块跨缝无缝拼接测试验证。";
        let (expected_w, _) = TextEngine::global().measure(long_text, 24.0, true);
        for &y in &ys {
            TextEngine::global().draw(
                &mut pm.as_mut(),
                long_text,
                60.0,
                y,
                24.0,
                [230, 235, 245, 255],
                true,
            );
        }

        let lines = detect_text_lines_local(w, h, pm.data(), Locale::ZhCn);
        assert_eq!(
            lines.len(),
            ys.len(),
            "expected all {} 12pt Retina lines detected on 4K canvas (single-pass Vision returns 0!): {lines:?}",
            ys.len()
        );
        let min_h = lines.iter().map(|l| l.h).fold(f32::INFINITY, f32::min);
        let max_h = lines.iter().map(|l| l.h).fold(0.0_f32, f32::max);
        assert!(
            max_h - min_h <= 0.5,
            "expected uniform normalized height across 4K tiled lines: min={min_h}, max={max_h}"
        );
        // Every long line crossing tile seam at x=1344 must stitch into 1 continuous span
        for line in &lines {
            assert!(
                line.w >= expected_w * 0.85,
                "expected seam-stitched full line width (>= {:.1}), got {:?}",
                expected_w * 0.85,
                line
            );
        }
    }

    #[test]
    fn refine_vertical_ink_fixes_vision_downward_bias_without_bleeding_neighbors() {
        let (w, h) = (400_u32, 120_u32);
        let mut rgba = vec![0_u8; (w * h * 4) as usize];
        for px in rgba.as_chunks_mut::<4>().0 {
            *px = [22, 24, 30, 255];
        }
        let mut paint_glyph_strokes = |x0: usize, x1: usize, y0: usize, y1: usize| {
            for y in y0..y1 {
                for x in x0..x1 {
                    if (x - x0) % 6 < 2 {
                        let off = (y * (w as usize) + x) * 4;
                        rgba[off] = 232;
                        rgba[off + 1] = 236;
                        rgba[off + 2] = 245;
                    }
                }
            }
        };
        // Two closely stacked lines: Line 0 true ink y=20..38 (h=18), Line 1 true ink y=42..60 (h=18)
        paint_glyph_strokes(40, 300, 20, 38);
        paint_glyph_strokes(40, 300, 42, 60);

        // Simulate Vision bloated & 3.5px downward-shifted boxes (y=19..46, h=27; y=41..68, h=27)
        let mut lines = vec![
            TextLineBox {
                x: 40.0,
                y: 19.0,
                w: 260.0,
                h: 27.0,
            },
            TextLineBox {
                x: 40.0,
                y: 41.0,
                w: 260.0,
                h: 27.0,
            },
        ];

        refine_line_vertical_ink_rgba(&mut lines, &rgba, w, h);

        assert!(
            (lines[0].y - 20.0).abs() <= 0.5 && (lines[0].h - 18.0).abs() <= 0.5,
            "expected Line 0 snapped to true glyph ink [20..38]: {:?}",
            lines[0]
        );
        assert!(
            (lines[1].y - 42.0).abs() <= 0.5 && (lines[1].h - 18.0).abs() <= 0.5,
            "expected Line 1 snapped to true glyph ink [42..60]: {:?}",
            lines[1]
        );
    }

    #[test]
    fn normalize_line_heights_preserves_full_glyph_height_on_tight_terminal_with_micro_pitch_outlier()
     {
        // Tight terminal: glyph_h = 18px, pitch = 21.5px across 7 lines, plus 1 jittered micro-pitch line
        let mut lines = vec![
            TextLineBox {
                x: 40.0,
                y: 20.0,
                w: 300.0,
                h: 18.0,
            },
            TextLineBox {
                x: 40.0,
                y: 41.5,
                w: 300.0,
                h: 18.0,
            },
            TextLineBox {
                x: 40.0,
                y: 63.0,
                w: 300.0,
                h: 17.5,
            },
            // Jittered micro-pitch (15.5px below line 2) simulating noisy Vision box
            TextLineBox {
                x: 40.0,
                y: 78.5,
                w: 300.0,
                h: 18.0,
            },
            TextLineBox {
                x: 40.0,
                y: 100.0,
                w: 300.0,
                h: 18.0,
            },
            TextLineBox {
                x: 40.0,
                y: 121.5,
                w: 300.0,
                h: 18.0,
            },
            TextLineBox {
                x: 40.0,
                y: 143.0,
                w: 300.0,
                h: 18.0,
            },
        ];

        normalize_line_heights(&mut lines, 240.0);

        for l in &lines {
            assert!(
                (17.8..=18.5).contains(&l.h),
                "tight terminal glyph height must not be squashed below 18px: {lines:?}"
            );
        }
    }

    #[test]
    fn validate_vision_rgbx_bounds_rejects_zero_overflow_and_short_buffers() {
        assert!(validate_vision_rgbx_bounds(0, 16, 1024).is_err());
        assert!(validate_vision_rgbx_bounds(16, 0, 1024).is_err());
        assert!(validate_vision_rgbx_bounds(u32::MAX, u32::MAX, usize::MAX).is_err());
        assert!(validate_vision_rgbx_bounds(16, 16, 16 * 16 * 4 - 1).is_err());

        let exact = validate_vision_rgbx_bounds(16, 8, 16 * 8 * 4).expect("exact buffer valid");
        assert_eq!(exact, (64, 512));

        let oversized =
            validate_vision_rgbx_bounds(16, 8, 16 * 8 * 4 + 32).expect("oversized buffer valid");
        assert_eq!(oversized, (64, 512));

        #[cfg(target_os = "macos")]
        {
            assert!(
                mac_vision::perform_vision_text_observations(0, 16, &[], Locale::En, false)
                    .is_err()
            );
            assert!(
                mac_vision::perform_vision_text_observations(
                    16,
                    16,
                    &[0_u8; 64],
                    Locale::En,
                    false
                )
                .is_err()
            );
            assert!(
                mac_vision::perform_vision_text_observations(
                    u32::MAX,
                    u32::MAX,
                    &[0_u8; 16],
                    Locale::En,
                    false
                )
                .is_err()
            );
        }
    }

    #[test]
    fn argb_crop_view_prep_and_ink_helpers_match_rgba_bit_for_bit() {
        let full_w = 220_usize;
        let full_h = 180_usize;
        let crop_x0 = 17_usize;
        let crop_y0 = 13_usize;
        let cw = 160_u32;
        let ch = 140_u32;
        let mut argb = vec![0xFF18_1C24_u32; full_w * full_h];

        // Paint glyph strokes across two lines, an operator in a gap, and trailing punctuation
        let mut paint_rect = |rx0: usize, rx1: usize, ry0: usize, ry1: usize, color: u32| {
            for y in ry0..ry1 {
                for x in rx0..rx1 {
                    argb[(crop_y0 + y) * full_w + (crop_x0 + x)] = color;
                }
            }
        };
        for x in (20..120).step_by(4) {
            paint_rect(x, x + 2, 24, 42, 0xFFE8_ECF5);
            paint_rect(x, x + 2, 52, 70, 0xFFD4_E0F2);
        }
        // Ink inside gap [56..96] on line 0 and trailing glyph at [124..132]
        for x in (62..90).step_by(3) {
            paint_rect(x, x + 2, 27, 39, 0xFF9E_C2FF);
        }
        paint_rect(124, 130, 26, 40, 0xFFE8_ECF5);

        let argb_view = RgbView::ArgbCrop {
            data: &argb,
            stride: full_w,
            x0: crop_x0,
            y0: crop_y0,
            width: cw,
            height: ch,
        };
        let rgba = argb_view.extract_tile_rgba(0, 0, cw, ch);
        let rgba_view = RgbView::Rgba {
            data: &rgba,
            width: cw,
            height: ch,
        };

        // 1. Unscaled opaque tile prep (fast path) must match prepare_rgba_for_vision bit-for-bit
        let prep_argb = prepare_view_tile_for_vision(argb_view, 0, 0, cw, ch, MAX_DETECT_DIM_PX);
        let prep_rgba = prepare_rgba_for_vision(cw, ch, &rgba, MAX_DETECT_DIM_PX);
        let prep_view_rgba =
            prepare_view_tile_for_vision(rgba_view, 0, 0, cw, ch, MAX_DETECT_DIM_PX);
        assert_eq!(prep_argb.width, prep_rgba.width);
        assert_eq!(prep_argb.height, prep_rgba.height);
        assert_eq!(prep_argb.rgba, prep_rgba.rgba);
        assert_eq!(prep_view_rgba.rgba, prep_rgba.rgba);

        // 2. Sub-tile upscale fallback & downscale fallback must also match bit-for-bit
        let sub_tile = crop_rgba_tile(&rgba, cw, 12, 10, 64, 48);
        let prep_sub_argb =
            prepare_view_tile_for_vision(argb_view, 12, 10, 64, 48, MAX_DETECT_DIM_PX);
        let prep_sub_rgba = prepare_rgba_for_vision(64, 48, &sub_tile, MAX_DETECT_DIM_PX);
        assert_eq!(prep_sub_argb.width, prep_sub_rgba.width);
        assert_eq!(prep_sub_argb.height, prep_sub_rgba.height);
        assert_eq!(prep_sub_argb.rgba, prep_sub_rgba.rgba);

        let prep_down_argb = prepare_view_tile_for_vision(argb_view, 0, 0, cw, ch, 80);
        let prep_down_rgba = prepare_rgba_for_vision(cw, ch, &rgba, 80);
        assert_eq!(prep_down_argb.width, prep_down_rgba.width);
        assert_eq!(prep_down_argb.height, prep_down_rgba.height);
        assert_eq!(prep_down_argb.rgba, prep_down_rgba.rgba);

        // 3. Transparent RGBA tile falls back cleanly and matches prepare_rgba_for_vision
        let mut alpha_rgba = rgba.clone();
        alpha_rgba[3] = 128;
        let alpha_view = RgbView::Rgba {
            data: &alpha_rgba,
            width: cw,
            height: ch,
        };
        let prep_alpha_view =
            prepare_view_tile_for_vision(alpha_view, 0, 0, cw, ch, MAX_DETECT_DIM_PX);
        let prep_alpha_ref = prepare_rgba_for_vision(cw, ch, &alpha_rgba, MAX_DETECT_DIM_PX);
        assert_eq!(prep_alpha_view.rgba, prep_alpha_ref.rgba);

        // 4. Gap ink probe, vertical refinement, and horizontal edge extension match bit-for-bit
        assert_eq!(
            has_text_ink_in_gap_view(argb_view, 56.0, 96.0, 33.0, 18.0),
            has_text_ink_in_gap_rgba(&rgba, cw, ch, 56.0, 96.0, 33.0, 18.0)
        );
        assert!(has_text_ink_in_gap_view(argb_view, 56.0, 96.0, 33.0, 18.0));

        let init_lines = vec![
            TextLineBox {
                x: 20.0,
                y: 22.0,
                w: 100.0,
                h: 24.0,
            },
            TextLineBox {
                x: 20.0,
                y: 50.0,
                w: 100.0,
                h: 24.0,
            },
        ];
        let mut lines_argb = init_lines.clone();
        let mut lines_rgba = init_lines;
        refine_line_vertical_ink_view(&mut lines_argb, argb_view);
        refine_line_vertical_ink_rgba(&mut lines_rgba, &rgba, cw, ch);
        assert_eq!(lines_argb, lines_rgba);

        extend_boxes_to_adjacent_ink_view(&mut lines_argb, argb_view);
        extend_boxes_to_adjacent_ink_rgba(&mut lines_rgba, &rgba, cw, ch);
        assert_eq!(lines_argb, lines_rgba);
        assert!(lines_argb[0].right() >= 129.0);
    }
}
