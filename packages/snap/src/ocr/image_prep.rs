#[cfg(any(target_os = "macos", test))]
use super::*;

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy)]
pub(super) enum RgbView<'a> {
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
    pub(super) fn width(&self) -> u32 {
        match *self {
            Self::Rgba { width, .. } | Self::ArgbCrop { width, .. } => width,
        }
    }

    #[inline]
    pub(super) fn height(&self) -> u32 {
        match *self {
            Self::Rgba { height, .. } | Self::ArgbCrop { height, .. } => height,
        }
    }

    #[inline]
    pub(super) fn is_known_opaque(&self) -> bool {
        matches!(self, Self::ArgbCrop { .. })
    }

    pub(super) fn is_valid(&self) -> bool {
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
    pub(super) fn rgba_at(&self, x: usize, y: usize) -> [u8; 4] {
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
    pub(super) fn rgb_at(&self, x: usize, y: usize) -> [u8; 3] {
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

    pub(super) fn copy_row_rgba_into(&self, y: usize, x0: usize, count: usize, dst: &mut [u8]) {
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

    pub(super) fn extract_tile_rgba(&self, tx: u32, ty: u32, tw: u32, th: u32) -> Vec<u8> {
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

    pub(super) fn tile_has_transparency(&self, tx: u32, ty: u32, tw: u32, th: u32) -> bool {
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
pub(super) struct MedianScratch {
    pub(super) rs: Vec<u8>,
    pub(super) gs: Vec<u8>,
    pub(super) bs: Vec<u8>,
}

#[cfg(any(target_os = "macos", test))]
impl MedianScratch {
    pub(super) fn with_capacity(cap: usize) -> Self {
        Self {
            rs: Vec::with_capacity(cap),
            gs: Vec::with_capacity(cap),
            bs: Vec::with_capacity(cap),
        }
    }

    pub(super) fn clear(&mut self) {
        self.rs.clear();
        self.gs.clear();
        self.bs.clear();
    }

    pub(super) fn finish_median(&mut self) -> Option<[u8; 3]> {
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
pub(super) fn validate_vision_rgbx_bounds(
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

#[cfg(any(target_os = "macos", test))]
pub(super) struct PreparedRgba {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) pad_px: u32,
    pub(super) scale_x: f64,
    pub(super) scale_y: f64,
    /// 不透明 RGBX8 缓冲 (`alpha == 255`), 供 CoreGraphics `kCGImageAlphaNoneSkipLast` 零歧义消费.
    pub(super) rgba: Vec<u8>,
}

#[cfg(any(target_os = "macos", test))]
impl PreparedRgba {
    /// 将 Vision 归一化包围盒 (左下原点, 基于填充后尺寸) 反向映射回原裁切图物理像素坐标 (左上原点).
    pub(super) fn map_vision_bbox_to_orig(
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
pub(super) fn sample_edge_median_rgb_tile(
    view: RgbView<'_>,
    tx: u32,
    ty: u32,
    tw: u32,
    th: u32,
) -> [u8; 3] {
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
pub(super) fn build_pad_row(pw_usize: usize, bg: [u8; 3]) -> Vec<u8> {
    let fill_px = [bg[0], bg[1], bg[2], 255];
    let mut row = vec![0_u8; pw_usize * 4];
    for dst_px in row.as_chunks_mut::<4>().0 {
        *dst_px = fill_px;
    }
    row
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn flatten_rgba_to_opaque<'a>(rgba: &'a [u8], bg: [u8; 3]) -> Cow<'a, [u8]> {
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
pub(super) fn downscale_rgba_area(
    src_w: u32,
    src_h: u32,
    rgba: &[u8],
    dst_w: u32,
    dst_h: u32,
) -> Vec<u8> {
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
pub(super) fn upscale_rgba_2x_bilinear(src_w: u32, src_h: u32, rgba: &[u8]) -> (u32, u32, Vec<u8>) {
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
pub(super) fn prepare_rgba_for_vision(
    width: u32,
    height: u32,
    rgba: &[u8],
    max_dim: u32,
) -> PreparedRgba {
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
pub(super) fn prepare_view_tile_for_vision(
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
pub(super) fn downscale_gray_area(
    src_w: u32,
    src_h: u32,
    gray: &[u8],
    dst_w: u32,
    dst_h: u32,
) -> Vec<u8> {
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

pub(super) fn weighted_median(mut pairs: Vec<(f32, f32)>) -> f32 {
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

pub(super) fn percentile_sorted(sorted: &[f32], q: f32) -> f32 {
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
pub(super) fn compute_axis_tiles(len: u32, max_tile: u32, overlap: u32) -> Vec<(u32, u32)> {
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
pub(super) fn compute_vision_tile_rects(width: u32, height: u32) -> Vec<(u32, u32, u32, u32)> {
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
pub(super) fn crop_rgba_tile(
    rgba: &[u8],
    img_w: u32,
    tx: u32,
    ty: u32,
    tw: u32,
    th: u32,
) -> Vec<u8> {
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
