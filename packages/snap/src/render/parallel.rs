use rayon::prelude::*;

use crate::coords::PhysicalRect;
use crate::plugin::DrawPrimitive;
use crate::scene::AnnotationItem;

/// 实时透视模式外部暗幕像素 (预乘 Alpha ≈ 45% 黑色, 让未吸附区域柔和压暗).
pub const LIVE_DIM_PIXEL: u32 = 0x7300_0000;
/// 实时透视模式镂空透传像素 (预乘 Alpha = 1/255 ≈ 0.39%, 肉眼完全透明且保证 macOS WindowServer 拦截鼠标点击而不穿透暂停底层视频).
pub const LIVE_HOLE_PIXEL: u32 = 0x0100_0000;

#[inline]
#[must_use]
pub const fn pack_rgb(r: u8, g: u8, b: u8) -> u32 {
    0xFF00_0000 | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

#[inline]
#[must_use]
pub const fn div255(x: u32) -> u32 {
    let t = x + 128;
    (t + (t >> 8)) >> 8
}

/// 预乘 Alpha Porter-Duff SrcOver 合成 (用于实时透视透明叠加层, 保证抗锯齿阴影与文字边缘无黑边且 Alpha 数学精确).
#[inline]
#[must_use]
pub const fn blend_pixel_premul_alpha(bg: u32, sa: u32, sr_pm: u32, sg_pm: u32, sb_pm: u32) -> u32 {
    if sa == 0 {
        return bg;
    }
    if sa >= 255 {
        return 0xFF00_0000 | (sr_pm << 16) | (sg_pm << 8) | sb_pm;
    }
    let inv = 255 - sa;
    let ba = (bg >> 24) & 0xff;
    let br = (bg >> 16) & 0xff;
    let bg_c = (bg >> 8) & 0xff;
    let bb = bg & 0xff;
    let na = sa + div255(ba * inv);
    let nr = sr_pm + div255(br * inv);
    let ng = sg_pm + div255(bg_c * inv);
    let nb = sb_pm + div255(bb * inv);
    let na = if na > 255 { 255 } else { na };
    let nr = if nr > na { na } else { nr };
    let ng = if ng > na { na } else { ng };
    let nb = if nb > na { na } else { nb };
    (na << 24) | (nr << 16) | (ng << 8) | nb
}

/// 实时透视模式局部脏矩形填充 (外部 45% 透明暗幕, 选区/吸附窗内部透明透传视频).
pub fn blit_live_mask_with_reveal_subrect(
    dst: &mut [u32],
    mon_w: u32,
    mon_h: u32,
    clip: PhysicalRect,
    reveal: Option<PhysicalRect>,
) {
    let stride = mon_w as usize;
    if stride == 0 || mon_h == 0 {
        return;
    }
    let clamped = clip.clamp_to_bounds(mon_w, mon_h);
    if clamped.w == 0 || clamped.h == 0 {
        return;
    }
    let cx1 = clamped.x as usize;
    let cx2 = (cx1 + clamped.w as usize).min(stride);
    let cy1 = clamped.y as usize;
    let cy2 = (cy1 + clamped.h as usize).min(dst.len() / stride);
    if cx2 <= cx1 || cy2 <= cy1 {
        return;
    }
    let process_row = |y: usize, d_full: &mut [u32]| {
        let in_rect = reveal.filter(|r| {
            let y1 = r.y.max(0) as usize;
            let y2 = y1 + (r.h as usize);
            y >= y1 && y < y2
        });
        let Some(c) = in_rect else {
            d_full[cx1..cx2].fill(LIVE_DIM_PIXEL);
            return;
        };
        let rx1 = (c.x.max(0) as usize).clamp(cx1, cx2);
        let rx2 = (c.x.max(0) as usize + c.w as usize).clamp(rx1, cx2);
        if rx1 > cx1 {
            d_full[cx1..rx1].fill(LIVE_DIM_PIXEL);
        }
        if rx2 > rx1 {
            d_full[rx1..rx2].fill(LIVE_HOLE_PIXEL);
        }
        if rx2 < cx2 {
            d_full[rx2..cx2].fill(LIVE_DIM_PIXEL);
        }
    };
    let sub_area = (cx2 - cx1).saturating_mul(cy2 - cy1);
    let row_start = cy1 * stride;
    let row_end = cy2 * stride;
    if sub_area >= 65_536 {
        dst[row_start..row_end]
            .par_chunks_mut(stride)
            .enumerate()
            .for_each(|(off, d_row)| process_row(cy1 + off, d_row));
    } else {
        for y in cy1..cy2 {
            let off = y * stride;
            process_row(y, &mut dst[off..off + stride]);
        }
    }
}

/// 实时透视模式全屏并行填充 (外部 45% 透明暗幕, 选区/吸附窗内部透明透传视频).
pub fn blit_live_mask_with_reveal_parallel(
    dst: &mut [u32],
    mon_w: u32,
    reveal: Option<PhysicalRect>,
) {
    let stride = mon_w as usize;
    if stride == 0 {
        return;
    }
    dst.par_chunks_mut(stride)
        .enumerate()
        .for_each(|(y, d_row)| {
            let in_rect = reveal.filter(|r| {
                let y1 = r.y.max(0) as usize;
                let y2 = y1 + (r.h as usize);
                y >= y1 && y < y2
            });
            let Some(c) = in_rect else {
                d_row.fill(LIVE_DIM_PIXEL);
                return;
            };
            let x1 = (c.x.max(0) as usize).min(stride);
            let x2 = (x1 + (c.w as usize)).min(stride);
            if x1 > 0 {
                d_row[..x1].fill(LIVE_DIM_PIXEL);
            }
            if x2 > x1 {
                d_row[x1..x2].fill(LIVE_HOLE_PIXEL);
            }
            if x2 < d_row.len() {
                d_row[x2..].fill(LIVE_DIM_PIXEL);
            }
        });
}

#[inline]
#[must_use]
pub const fn dim_pixel_argb(px: u32, factor_256: u32) -> u32 {
    let rb = ((px & 0x00ff_00ff) * factor_256) >> 8;
    let g = (((px >> 8) & 0xff) * factor_256) >> 8;
    0xFF00_0000 | (rb & 0x00ff_00ff) | (g << 8)
}

/// 多核并行将 RGBA8 抓屏帧转换为 Metal `BGRA8Unorm` / `softbuffer` 共用的 `0xFFRRGGBB` 缓冲 (零中间分配直写目标切片).
pub fn rgba_to_argb_into_parallel(rgba: &[u8], dst: &mut [u32]) {
    let src_chunks = rgba.as_chunks::<4>().0;
    let take = dst.len().min(src_chunks.len());
    dst[..take]
        .par_iter_mut()
        .zip(src_chunks[..take].par_iter())
        .with_min_len(16_384)
        .for_each(|(d, s)| *d = pack_rgb(s[0], s[1], s[2]));
    if take < dst.len() {
        dst[take..].fill(0xFF00_0000);
    }
}

/// 仅对给定局部脏矩形 `clip` 写入纯中性黑色暗幕 (50% 亮度) + 选区/异形蒙版原图揭示 (120Hz 增量渲染热路径, 与全屏 `blit_dimmed_with_reveal_parallel` 逐比特等价).
pub fn blit_dimmed_with_reveal_subrect(
    dst: &mut [u32],
    orig_argb: &[u32],
    mon_w: u32,
    mon_h: u32,
    clip: PhysicalRect,
    reveal: Option<PhysicalRect>,
    shape_mask: Option<&[u8]>,
) {
    let stride = mon_w as usize;
    if stride == 0 || mon_h == 0 {
        return;
    }
    let clamped = clip.clamp_to_bounds(mon_w, mon_h);
    if clamped.w == 0 || clamped.h == 0 {
        return;
    }
    let len = dst.len().min(orig_argb.len());
    let cx1 = clamped.x as usize;
    let cx2 = (cx1 + clamped.w as usize).min(stride);
    let cy1 = clamped.y as usize;
    let cy2 = (cy1 + clamped.h as usize).min(len / stride);
    if cx2 <= cx1 || cy2 <= cy1 {
        return;
    }

    let process_row = |y: usize, d_full: &mut [u32], s_full: &[u32]| {
        let in_rect = reveal.filter(|r| {
            let y1 = r.y.max(0) as usize;
            let y2 = y1 + (r.h as usize);
            y >= y1 && y < y2
        });
        let Some(c) = in_rect else {
            dim_slice(&mut d_full[cx1..cx2], &s_full[cx1..cx2], 128);
            return;
        };
        let rx1 = (c.x.max(0) as usize).clamp(cx1, cx2);
        let rx2 = (c.x.max(0) as usize + c.w as usize).clamp(rx1, cx2);
        if rx1 > cx1 {
            dim_slice(&mut d_full[cx1..rx1], &s_full[cx1..rx1], 128);
        }
        if rx2 > rx1 {
            if let Some(mask) = shape_mask {
                let ry = y - (c.y.max(0) as usize);
                let c_x0 = c.x.max(0) as usize;
                let mask_row_start = ry * (c.w as usize);
                for x in rx1..rx2 {
                    let dx = x - c_x0;
                    let s_px = s_full[x];
                    let cov = mask.get(mask_row_start + dx).copied().unwrap_or(255);
                    d_full[x] = if cov == 255 {
                        s_px | 0xFF00_0000
                    } else if cov == 0 {
                        dim_pixel_argb(s_px, 128)
                    } else {
                        let factor = 128 + ((u32::from(cov) * 128) >> 8);
                        dim_pixel_argb(s_px, factor)
                    };
                }
            } else {
                d_full[rx1..rx2].copy_from_slice(&s_full[rx1..rx2]);
            }
        }
        if rx2 < cx2 {
            dim_slice(&mut d_full[rx2..cx2], &s_full[rx2..cx2], 128);
        }
    };

    let sub_area = (cx2 - cx1).saturating_mul(cy2 - cy1);
    let row_start = cy1 * stride;
    let row_end = cy2 * stride;
    if sub_area >= 65_536 {
        dst[row_start..row_end]
            .par_chunks_mut(stride)
            .zip(orig_argb[row_start..row_end].par_chunks(stride))
            .enumerate()
            .for_each(|(off, (d_row, s_row))| process_row(cy1 + off, d_row, s_row));
    } else {
        for y in cy1..cy2 {
            let off = y * stride;
            process_row(
                y,
                &mut dst[off..off + stride],
                &orig_argb[off..off + stride],
            );
        }
    }
}

/// 多核并行写入纯中性黑色暗幕 (50% 亮度, 零蓝偏) + 选区/异形透明度蒙版原图揭示.
pub fn blit_dimmed_with_reveal_parallel(
    dst: &mut [u32],
    orig_argb: &[u32],
    mon_w: u32,
    reveal: Option<PhysicalRect>,
    shape_mask: Option<&[u8]>,
) {
    let stride = mon_w as usize;
    if stride == 0 {
        return;
    }
    let len = dst.len().min(orig_argb.len());
    dst[..len]
        .par_chunks_mut(stride)
        .zip(orig_argb[..len].par_chunks(stride))
        .enumerate()
        .for_each(|(y, (d_row, s_row))| {
            let in_rect = reveal.filter(|r| {
                let y1 = r.y.max(0) as usize;
                let y2 = y1 + (r.h as usize);
                y >= y1 && y < y2
            });
            let Some(c) = in_rect else {
                dim_slice(d_row, s_row, 128);
                return;
            };
            let x1 = (c.x.max(0) as usize).min(stride);
            let x2 = (x1 + (c.w as usize)).min(stride);
            if x1 > 0 {
                dim_slice(&mut d_row[..x1], &s_row[..x1], 128);
            }
            if let Some(mask) = shape_mask {
                let ry = y - (c.y.max(0) as usize);
                let mask_row_start = ry * (c.w as usize);
                for (dx, (d_px, &s_px)) in d_row[x1..x2]
                    .iter_mut()
                    .zip(s_row[x1..x2].iter())
                    .enumerate()
                {
                    let cov = mask.get(mask_row_start + dx).copied().unwrap_or(255);
                    if cov == 255 {
                        *d_px = s_px | 0xFF00_0000;
                    } else if cov == 0 {
                        *d_px = dim_pixel_argb(s_px, 128);
                    } else {
                        // 从 50% 亮度平滑过渡至 100% 亮度
                        let factor = 128 + ((u32::from(cov) * 128) >> 8);
                        *d_px = dim_pixel_argb(s_px, factor);
                    }
                }
            } else {
                d_row[x1..x2].copy_from_slice(&s_row[x1..x2]);
            }
            if x2 < d_row.len() {
                dim_slice(&mut d_row[x2..], &s_row[x2..], 128);
            }
        });
}

#[inline]
fn dim_slice(dst: &mut [u32], src: &[u32], factor_256: u32) {
    let (dc, dr) = dst.as_chunks_mut::<4>();
    let (sc, sr) = src.as_chunks::<4>();
    if factor_256 == 128 {
        // 50% 暗幕特化: `(ch * 128) >> 8 == ch >> 1`, 与 `dim_pixel_argb(px, 128)` 逐比特等价且易于 NEON 向量化.
        for (d4, s4) in dc.iter_mut().zip(sc.iter()) {
            d4[0] = ((s4[0] >> 1) & 0x007f_7f7f) | 0xff00_0000;
            d4[1] = ((s4[1] >> 1) & 0x007f_7f7f) | 0xff00_0000;
            d4[2] = ((s4[2] >> 1) & 0x007f_7f7f) | 0xff00_0000;
            d4[3] = ((s4[3] >> 1) & 0x007f_7f7f) | 0xff00_0000;
        }
        for (d, &s) in dr.iter_mut().zip(sr.iter()) {
            *d = ((s >> 1) & 0x007f_7f7f) | 0xff00_0000;
        }
        return;
    }
    for (d4, s4) in dc.iter_mut().zip(sc.iter()) {
        d4[0] = dim_pixel_argb(s4[0], factor_256);
        d4[1] = dim_pixel_argb(s4[1], factor_256);
        d4[2] = dim_pixel_argb(s4[2], factor_256);
        d4[3] = dim_pixel_argb(s4[3], factor_256);
    }
    for (d, &s) in dr.iter_mut().zip(sr.iter()) {
        *d = dim_pixel_argb(s, factor_256);
    }
}

#[inline]
fn in_rounded_box_dist(lx: f32, ly: f32, rx: f32, ry: f32, rw: f32, rh: f32, rad: f32) -> f32 {
    let half_w = rw * 0.5;
    let half_h = rh * 0.5;
    let cx = rx + half_w;
    let cy = ry + half_h;
    let r = rad.min(half_w).min(half_h).max(0.0);
    let qx = (lx - cx).abs() - (half_w - r);
    let qy = (ly - cy).abs() - (half_h - r);
    if qx > 0.0 && qy > 0.0 {
        (qx * qx + qy * qy).sqrt() - r
    } else {
        qx.max(qy) - r
    }
}

fn highlights_outer_bbox(highlights: &[HighlightBox], pad: f32) -> Option<(f32, f32, f32, f32)> {
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    let mut any = false;
    for h in highlights {
        if h.w >= 2.0 && h.h >= 2.0 {
            any = true;
            min_x = min_x.min(h.x - pad);
            min_y = min_y.min(h.y - pad);
            max_x = max_x.max(h.x + h.w + pad);
            max_y = max_y.max(h.y + h.h + pad);
        }
    }
    any.then_some((min_x, min_y, max_x, max_y))
}

/// 聚光高亮盒参数 (供多核像素滤镜与导出复用).
#[derive(Debug, Clone, Copy)]
pub struct HighlightBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radius: f32,
    pub dim_alpha: u8,
    pub show_outline: bool,
    pub outline_color: [u8; 4],
    pub outline_width_px: f32,
}

#[inline]
fn blend_outline_rgb(base_r: u8, base_g: u8, base_b: u8, color: [u8; 4], cov: f32) -> (u8, u8, u8) {
    let a = (f32::from(color[3]) / 255.0 * cov).clamp(0.0, 1.0);
    let inv = 1.0 - a;
    let nr = (f32::from(base_r) * inv + f32::from(color[0]) * a)
        .round()
        .clamp(0.0, 255.0) as u8;
    let ng = (f32::from(base_g) * inv + f32::from(color[1]) * a)
        .round()
        .clamp(0.0, 255.0) as u8;
    let nb = (f32::from(base_b) * inv + f32::from(color[2]) * a)
        .round()
        .clamp(0.0, 255.0) as u8;
    (nr, ng, nb)
}

#[inline]
fn evaluate_highlight_pixel(
    base_rgb: [u8; 3],
    dim_factor: u32,
    best_dist: f32,
    best_outline: bool,
    outline_color: [u8; 4],
    outline_width_px: f32,
) -> (u8, u8, u8) {
    let [base_r, base_g, base_b] = base_rgb;
    let dim_rgb = |r: u8, g: u8, b: u8, mul: u32| -> (u8, u8, u8) {
        (
            ((u32::from(r) * mul) >> 8) as u8,
            ((u32::from(g) * mul) >> 8) as u8,
            ((u32::from(b) * mul) >> 8) as u8,
        )
    };
    if !best_outline {
        if best_dist <= -0.75 {
            return (base_r, base_g, base_b);
        }
        if best_dist < 0.75 {
            let t = ((best_dist + 0.75) / 1.5).clamp(0.0, 1.0);
            let mul = (256.0 - t * (256.0 - (dim_factor as f32))).round() as u32;
            return dim_rgb(base_r, base_g, base_b, mul);
        }
        return dim_rgb(base_r, base_g, base_b, dim_factor);
    }

    let half_w = (outline_width_px.max(2.0)) * 0.5;
    let shadow_end = half_w + 4.5;
    let (bg_r, bg_g, bg_b) = if best_dist <= -0.75 {
        (base_r, base_g, base_b)
    } else if best_dist < 0.75 {
        let t = ((best_dist + 0.75) / 1.5).clamp(0.0, 1.0);
        let mul = (256.0 - t * (256.0 - (dim_factor as f32))).round() as u32;
        dim_rgb(base_r, base_g, base_b, mul)
    } else if best_dist < shadow_end {
        let t = 1.0 - ((best_dist - half_w).max(0.0) / 4.5).clamp(0.0, 1.0);
        let mul = ((dim_factor as f32) * (1.0 - t * t * 0.28)).round() as u32;
        dim_rgb(base_r, base_g, base_b, mul)
    } else {
        dim_rgb(base_r, base_g, base_b, dim_factor)
    };

    let band_dist = best_dist.abs() - half_w;
    if band_dist >= 0.5 {
        return (bg_r, bg_g, bg_b);
    }
    let cov = if band_dist <= -0.5 {
        1.0
    } else {
        (0.5 - band_dist).clamp(0.0, 1.0)
    };
    blend_outline_rgb(bg_r, bg_g, bg_b, outline_color, cov)
}

#[inline]
fn highlight_search_pad(highlights: &[HighlightBox]) -> f32 {
    let max_outline_w = highlights
        .iter()
        .filter(|h| h.show_outline)
        .map(|h| h.outline_width_px.max(2.0))
        .fold(0.0_f32, f32::max);
    max_outline_w * 0.5 + 6.0
}

/// 局部聚光高亮 (`SpotlightHighlight`): 当选区内存在 >= 1 个高亮框时, 多核并行将非高亮区压暗, 高亮框内部保持 100% 清晰原色 (可选可控颜色/粗细抗锯齿描边).
pub fn apply_spotlight_highlights_argb_parallel(
    buf: &mut [u32],
    mon_w: u32,
    sel: PhysicalRect,
    highlights: &[HighlightBox],
    shape_mask: Option<&[u8]>,
) {
    if highlights.is_empty() || sel.w == 0 || sel.h == 0 {
        return;
    }
    let stride = mon_w as usize;
    let max_dim = highlights.iter().map(|h| h.dim_alpha).max().unwrap_or(132);
    let dim_factor = u32::from(255_u8.saturating_sub(max_dim)).clamp(48, 220);

    let y0 = sel.y.max(0) as usize;
    let x0 = sel.x.max(0) as usize;
    let sw = sel.w as usize;
    let sh = sel.h as usize;
    let end_row = (y0 + sh) * stride;
    if end_row > buf.len() || x0 + sw > stride {
        return;
    }

    let pad = highlight_search_pad(highlights);
    let bbox = highlights_outer_bbox(highlights, pad);
    let (bx1, min_y, bx2, max_y) = match bbox {
        Some((x_min, y_min, x_max, y_max)) => (
            (x_min.floor().max(0.0) as usize).min(sw),
            y_min,
            (x_max.ceil().max(0.0) as usize).min(sw),
            y_max,
        ),
        None => (0, 0.0, 0, -1.0),
    };

    buf[y0 * stride..end_row]
        .par_chunks_mut(stride)
        .enumerate()
        .for_each(|(ry, row)| {
            let fy = ry as f32 + 0.5;
            let mask_row_start = ry * sw;
            let sel_slice = &mut row[x0..x0 + sw];
            if fy < min_y || fy > max_y || bx1 >= bx2 {
                if shape_mask.is_none() {
                    for px in sel_slice.iter_mut() {
                        *px = dim_pixel_argb(*px, dim_factor);
                    }
                } else {
                    for (rx, px) in sel_slice.iter_mut().enumerate() {
                        if shape_mask.is_some_and(|m| {
                            m.get(mask_row_start + rx).copied().unwrap_or(255) == 0
                        }) {
                            continue;
                        }
                        *px = dim_pixel_argb(*px, dim_factor);
                    }
                }
                return;
            }
            for (rx, px) in sel_slice.iter_mut().enumerate() {
                if shape_mask
                    .is_some_and(|m| m.get(mask_row_start + rx).copied().unwrap_or(255) == 0)
                {
                    continue;
                }
                if rx < bx1 || rx >= bx2 {
                    *px = dim_pixel_argb(*px, dim_factor);
                    continue;
                }
                let fx = rx as f32 + 0.5;
                let mut best_dist = f32::MAX;
                let mut best_outline = false;
                let mut best_color = [255, 255, 255, 255];
                let mut best_width = 3.0_f32;
                for h in highlights {
                    if h.w < 2.0
                        || h.h < 2.0
                        || fx < h.x - pad
                        || fx > h.x + h.w + pad
                        || fy < h.y - pad
                        || fy > h.y + h.h + pad
                    {
                        continue;
                    }
                    let d = in_rounded_box_dist(fx, fy, h.x, h.y, h.w, h.h, h.radius);
                    if d < best_dist {
                        best_dist = d;
                        best_outline = h.show_outline;
                        best_color = h.outline_color;
                        best_width = h.outline_width_px;
                    }
                }
                let v = *px;
                let (nr, ng, nb) = evaluate_highlight_pixel(
                    [
                        ((v >> 16) & 0xff) as u8,
                        ((v >> 8) & 0xff) as u8,
                        (v & 0xff) as u8,
                    ],
                    dim_factor,
                    best_dist,
                    best_outline,
                    best_color,
                    best_width,
                );
                *px = 0xFF00_0000 | (u32::from(nr) << 16) | (u32::from(ng) << 8) | u32::from(nb);
            }
        });
}

/// 导出 PNG 时同步执行相同的局部聚光高亮滤镜 (确保预览与导出 100% 所见即所得).
pub fn apply_spotlight_highlights_rgba_parallel(
    out_rgba: &mut [u8],
    out_w: u32,
    out_h: u32,
    items: &[AnnotationItem],
) {
    let highlights: Vec<HighlightBox> = items
        .iter()
        .filter_map(|it| match it.primitive {
            DrawPrimitive::SpotlightHighlight {
                x,
                y,
                w,
                h,
                corner_radius_px,
                dim_alpha,
                show_outline,
                outline_color,
                outline_width_px,
            } => Some(HighlightBox {
                x,
                y,
                w,
                h,
                radius: corner_radius_px,
                dim_alpha,
                show_outline,
                outline_color,
                outline_width_px,
            }),
            _ => None,
        })
        .collect();
    if highlights.is_empty() || out_w == 0 || out_h == 0 {
        return;
    }

    let max_dim = highlights.iter().map(|h| h.dim_alpha).max().unwrap_or(132);
    let dim_factor = u32::from(255_u8.saturating_sub(max_dim)).clamp(48, 220);
    let row_bytes = (out_w as usize) * 4;
    let pad = highlight_search_pad(&highlights);
    let ow_u = out_w as usize;
    let (bx1, min_y, bx2, max_y) = match highlights_outer_bbox(&highlights, pad) {
        Some((x_min, y_min, x_max, y_max)) => (
            (x_min.floor().max(0.0) as usize).min(ow_u),
            y_min,
            (x_max.ceil().max(0.0) as usize).min(ow_u),
            y_max,
        ),
        None => (0, 0.0, 0, -1.0),
    };

    out_rgba
        .par_chunks_mut(row_bytes)
        .enumerate()
        .for_each(|(ry, row)| {
            let fy = ry as f32 + 0.5;
            if fy < min_y || fy > max_y || bx1 >= bx2 {
                for px in row.as_chunks_mut::<4>().0 {
                    px[0] = ((u32::from(px[0]) * dim_factor) >> 8) as u8;
                    px[1] = ((u32::from(px[1]) * dim_factor) >> 8) as u8;
                    px[2] = ((u32::from(px[2]) * dim_factor) >> 8) as u8;
                }
                return;
            }
            for (rx, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                if rx < bx1 || rx >= bx2 {
                    px[0] = ((u32::from(px[0]) * dim_factor) >> 8) as u8;
                    px[1] = ((u32::from(px[1]) * dim_factor) >> 8) as u8;
                    px[2] = ((u32::from(px[2]) * dim_factor) >> 8) as u8;
                    continue;
                }
                let fx = rx as f32 + 0.5;
                let mut best_dist = f32::MAX;
                let mut best_outline = false;
                let mut best_color = [255, 255, 255, 255];
                let mut best_width = 3.0_f32;
                for h in &highlights {
                    if h.w < 2.0
                        || h.h < 2.0
                        || fx < h.x - pad
                        || fx > h.x + h.w + pad
                        || fy < h.y - pad
                        || fy > h.y + h.h + pad
                    {
                        continue;
                    }
                    let d = in_rounded_box_dist(fx, fy, h.x, h.y, h.w, h.h, h.radius);
                    if d < best_dist {
                        best_dist = d;
                        best_outline = h.show_outline;
                        best_color = h.outline_color;
                        best_width = h.outline_width_px;
                    }
                }
                let (nr, ng, nb) = evaluate_highlight_pixel(
                    [px[0], px[1], px[2]],
                    dim_factor,
                    best_dist,
                    best_outline,
                    best_color,
                    best_width,
                );
                px[0] = nr;
                px[1] = ng;
                px[2] = nb;
            }
        });
}

/// 多核并行双线性重采样图像到 `0xFFRRGGBB` 显示缓冲 (供非 macOS `pin` 置顶浮窗缩放; 透明边缘自动落微暗中性棋盘背景).
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn bilinear_resize_argb_parallel(
    src_rgba: &[u8],
    orig_w: u32,
    orig_h: u32,
    dst_buf: &mut [u32],
    dst_w: u32,
    dst_h: u32,
) {
    let ow = orig_w as usize;
    let oh = orig_h as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;
    if ow == 0 || oh == 0 || dw == 0 || dh == 0 {
        return;
    }
    let max_sx = ow as f32 - 1.001;
    let max_sy = oh as f32 - 1.001;

    dst_buf[..dw * dh]
        .par_chunks_mut(dw)
        .enumerate()
        .for_each(|(y, row)| {
            let sy = ((y as f32 + 0.5) * (oh as f32) / (dh as f32) - 0.5).clamp(0.0, max_sy);
            let y0 = (sy.floor() as usize).min(oh.saturating_sub(1));
            let y1 = (y0 + 1).min(oh.saturating_sub(1));
            let fy = sy - y0 as f32;

            for (x, dst_px) in row.iter_mut().enumerate() {
                let sx = ((x as f32 + 0.5) * (ow as f32) / (dw as f32) - 0.5).clamp(0.0, max_sx);
                let x0 = (sx.floor() as usize).min(ow.saturating_sub(1));
                let x1 = (x0 + 1).min(ow.saturating_sub(1));
                let fx = sx - x0 as f32;

                let i00 = (y0 * ow + x0) * 4;
                let i10 = (y0 * ow + x1) * 4;
                let i01 = (y1 * ow + x0) * 4;
                let i11 = (y1 * ow + x1) * 4;

                let sample = |k: usize| -> f32 {
                    let c00 = f32::from(src_rgba[i00 + k]);
                    let c10 = f32::from(src_rgba[i10 + k]);
                    let c01 = f32::from(src_rgba[i01 + k]);
                    let c11 = f32::from(src_rgba[i11 + k]);
                    let top = c00 + (c10 - c00) * fx;
                    let bot = c01 + (c11 - c01) * fx;
                    top + (bot - top) * fy
                };

                let alpha = sample(3) / 255.0;
                let mut r = sample(0);
                let mut g = sample(1);
                let mut b = sample(2);
                if alpha < 0.995 {
                    let checker = if ((x / 16) + (y / 16)) % 2 == 0 {
                        34.0
                    } else {
                        42.0
                    };
                    let inv = 1.0 - alpha;
                    r = r * alpha + checker * inv;
                    g = g * alpha + checker * inv;
                    b = b * alpha + checker * inv;
                }

                let mut ri = r.round().clamp(0.0, 255.0) as u32;
                let mut gi = g.round().clamp(0.0, 255.0) as u32;
                let mut bi = b.round().clamp(0.0, 255.0) as u32;

                let edge = x == 0 || y == 0 || x + 1 == dw || y + 1 == dh;
                let inner_rim = !edge && (x == 1 || y == 1 || x + 2 == dw || y + 2 == dh);
                if edge {
                    ri = (ri * 165) >> 8;
                    gi = (gi * 165) >> 8;
                    bi = (bi * 165) >> 8;
                } else if inner_rim {
                    ri = (ri * 204 + 255 * 52) >> 8;
                    gi = (gi * 204 + 255 * 52) >> 8;
                    bi = (bi * 204 + 255 * 52) >> 8;
                }

                *dst_px = 0xFF00_0000 | (ri << 16) | (gi << 8) | bi;
            }
        });
}
