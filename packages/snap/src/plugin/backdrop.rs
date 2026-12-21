use rayon::prelude::*;

use crate::coords::PhysicalRect;
use crate::plugin::{ToolGroup, ToolMeta};

#[must_use]
pub const fn meta() -> ToolMeta {
    ToolMeta {
        id: crate::config::BUILTIN_BACKDROP,
        shortcut: 'W',
        group: ToolGroup::Draw,
    }
}

/// 截图背景美化样式 (`builtin.backdrop`, 快捷键 `W`):
/// 支持无背景、自适应高斯虚化原图背衬 (SelfBlur)、六款 macOS 渐变壁纸与三款纯色画布.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackdropStyle {
    #[default]
    None,
    SelfBlur,
    OceanBlue,
    SunsetPeach,
    TwilightPurple,
    MintEmerald,
    SlateMesh,
    RoseAmber,
    SolidWhite,
    SolidDark,
    SolidBlack,
}

impl BackdropStyle {
    pub const ALL: [Self; 11] = [
        Self::None,
        Self::SelfBlur,
        Self::OceanBlue,
        Self::SunsetPeach,
        Self::TwilightPurple,
        Self::MintEmerald,
        Self::SlateMesh,
        Self::RoseAmber,
        Self::SolidWhite,
        Self::SolidDark,
        Self::SolidBlack,
    ];

    /// 返回缩略色卡的起始与结束展示颜色 `(top_left_rgb, bottom_right_rgb)`.
    #[must_use]
    pub const fn preview_colors(self) -> ([u8; 3], [u8; 3]) {
        match self {
            Self::None => ([230, 232, 238], [210, 214, 222]),
            Self::SelfBlur => ([120, 148, 198], [76, 98, 142]),
            Self::OceanBlue => ([42, 134, 245], [34, 206, 235]),
            Self::SunsetPeach => ([255, 92, 114], [255, 196, 108]),
            Self::TwilightPurple => ([108, 114, 236], [148, 76, 186]),
            Self::MintEmerald => ([20, 168, 152], [68, 228, 138]),
            Self::SlateMesh => ([52, 68, 88], [92, 152, 168]),
            Self::RoseAmber => ([238, 72, 168], [248, 148, 76]),
            Self::SolidWhite => ([246, 247, 250], [246, 247, 250]),
            Self::SolidDark => ([36, 38, 44], [36, 38, 44]),
            Self::SolidBlack => ([14, 14, 18], [14, 14, 18]),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdropConfig {
    pub style: BackdropStyle,
    pub padding_pt: f32,
    pub corner_radius_pt: f32,
    pub scale: f32,
}

impl Default for BackdropConfig {
    fn default() -> Self {
        Self {
            style: BackdropStyle::None,
            padding_pt: 36.0,
            corner_radius_pt: 14.0,
            scale: 1.0,
        }
    }
}

impl BackdropConfig {
    #[must_use]
    pub fn padding_px(&self) -> u32 {
        (self.padding_pt * self.scale.max(1.0))
            .round()
            .clamp(8.0, 240.0) as u32
    }

    #[must_use]
    pub fn corner_radius_px(&self) -> f32 {
        (self.corner_radius_pt * self.scale.max(1.0)).clamp(0.0, 48.0)
    }
}

/// 在前景 RGBA 图像外围渲染环境背衬 (SelfBlur 高斯模糊底层 / 渐变 / 纯色) 并叠加柔暗投影与圆角裁切.
#[must_use]
pub fn apply_backdrop_rgba(
    fg_rgba: &[u8],
    fg_w: u32,
    fg_h: u32,
    cfg: &BackdropConfig,
) -> (Vec<u8>, u32, u32) {
    if cfg.style == BackdropStyle::None
        || fg_w == 0
        || fg_h == 0
        || fg_rgba.len() < (fg_w as usize) * (fg_h as usize) * 4
    {
        return (fg_rgba.to_vec(), fg_w, fg_h);
    }

    let pad = cfg.padding_px();
    let out_w = fg_w.saturating_add(pad.saturating_mul(2));
    let out_h = fg_h.saturating_add(pad.saturating_mul(2));
    let mut canvas = vec![0_u8; (out_w as usize) * (out_h as usize) * 4];

    match cfg.style {
        BackdropStyle::SelfBlur => {
            fill_self_blur_background(&mut canvas, out_w, out_h, fg_rgba, fg_w, fg_h);
        }
        other => {
            let (c0, c1) = other.preview_colors();
            fill_gradient_background(&mut canvas, out_w, out_h, c0, c1);
        }
    }

    let radius = cfg.corner_radius_px().min((fg_w.min(fg_h) as f32) * 0.45);
    let shadow_dy = ((pad as f32) * 0.24).clamp(4.0, 22.0);
    let shadow_spread = ((pad as f32) * 0.55).clamp(8.0, 38.0);
    draw_soft_card_shadow(
        &mut canvas,
        out_w,
        out_h,
        pad as f32,
        pad as f32 + shadow_dy,
        fg_w as f32,
        fg_h as f32,
        radius,
        shadow_spread,
    );

    composite_rounded_foreground(
        &mut canvas,
        out_w,
        out_h,
        fg_rgba,
        fg_w,
        fg_h,
        pad,
        pad,
        radius,
    );

    (canvas, out_w, out_h)
}

fn fill_gradient_background(canvas: &mut [u8], out_w: u32, out_h: u32, c0: [u8; 3], c1: [u8; 3]) {
    let w_denom = (out_w.saturating_sub(1)).max(1) as f32;
    let h_denom = (out_h.saturating_sub(1)).max(1) as f32;
    let row_bytes = (out_w as usize) * 4;
    let dr = f32::from(c1[0]) - f32::from(c0[0]);
    let dg = f32::from(c1[1]) - f32::from(c0[1]);
    let db = f32::from(c1[2]) - f32::from(c0[2]);
    let r0 = f32::from(c0[0]);
    let g0 = f32::from(c0[1]);
    let b0 = f32::from(c0[2]);
    let x_t: Vec<f32> = (0..out_w).map(|x| ((x as f32) / w_denom) * 0.58).collect();
    canvas
        .par_chunks_mut(row_bytes)
        .enumerate()
        .for_each(|(y, row)| {
            let vy = ((y as f32) / h_denom) * 0.42;
            for (px, &xt) in row.as_chunks_mut::<4>().0.iter_mut().zip(x_t.iter()) {
                let t = (xt + vy).clamp(0.0, 1.0);
                px[0] = (r0 + dr * t).round().clamp(0.0, 255.0) as u8;
                px[1] = (g0 + dg * t).round().clamp(0.0, 255.0) as u8;
                px[2] = (b0 + db * t).round().clamp(0.0, 255.0) as u8;
                px[3] = 255;
            }
        });
}

fn fill_self_blur_background(
    canvas: &mut [u8],
    out_w: u32,
    out_h: u32,
    fg_rgba: &[u8],
    fg_w: u32,
    fg_h: u32,
) {
    // 降采样到 ~96px 宽幅小图, 执行 3 趟可分离盒式滤波逼近高质量高斯虚化, 兼顾极快耗时与丝滑散景
    let small_w = fg_w.clamp(16, 96);
    let small_h =
        ((u64::from(fg_h) * u64::from(small_w)) / u64::from(fg_w.max(1))).clamp(16, 96) as u32;
    let mut small = vec![[0.0_f32; 4]; (small_w as usize) * (small_h as usize)];
    for sy in 0..small_h {
        let fy = (((sy as f32) + 0.5) * (fg_h as f32) / (small_h as f32))
            .clamp(0.0, (fg_h - 1) as f32) as usize;
        for sx in 0..small_w {
            let fx = (((sx as f32) + 0.5) * (fg_w as f32) / (small_w as f32))
                .clamp(0.0, (fg_w - 1) as f32) as usize;
            let src_i = (fy * (fg_w as usize) + fx) * 4;
            let a = f32::from(fg_rgba[src_i + 3]) / 255.0;
            // 若原图为透明抠图区域, 使用柔和深灰蓝环境底补齐背景均值
            let dst_i = (sy as usize) * (small_w as usize) + (sx as usize);
            small[dst_i] = [
                f32::from(fg_rgba[src_i]) * a + 44.0 * (1.0 - a),
                f32::from(fg_rgba[src_i + 1]) * a + 50.0 * (1.0 - a),
                f32::from(fg_rgba[src_i + 2]) * a + 64.0 * (1.0 - a),
                255.0,
            ];
        }
    }

    let radius = 5_i32;
    let mut tmp = vec![[0.0_f32; 4]; small.len()];
    let sw_i = small_w as i32;
    let sh_i = small_h as i32;
    for _pass in 0..3 {
        // 水平模糊
        for y in 0..sh_i {
            let row = (y as usize) * (small_w as usize);
            for x in 0..sw_i {
                let mut acc = [0.0_f32; 3];
                let mut cnt = 0.0_f32;
                for k in -radius..=radius {
                    let nx = (x + k).clamp(0, sw_i - 1) as usize;
                    acc[0] += small[row + nx][0];
                    acc[1] += small[row + nx][1];
                    acc[2] += small[row + nx][2];
                    cnt += 1.0;
                }
                tmp[row + (x as usize)] = [acc[0] / cnt, acc[1] / cnt, acc[2] / cnt, 255.0];
            }
        }
        // 垂直模糊
        for y in 0..sh_i {
            for x in 0..sw_i {
                let mut acc = [0.0_f32; 3];
                let mut cnt = 0.0_f32;
                for k in -radius..=radius {
                    let ny = (y + k).clamp(0, sh_i - 1) as usize;
                    let idx = ny * (small_w as usize) + (x as usize);
                    acc[0] += tmp[idx][0];
                    acc[1] += tmp[idx][1];
                    acc[2] += tmp[idx][2];
                    cnt += 1.0;
                }
                small[(y as usize) * (small_w as usize) + (x as usize)] =
                    [acc[0] / cnt, acc[1] / cnt, acc[2] / cnt, 255.0];
            }
        }
    }

    // 并行双线性上采样铺满背景画布 (预计算 X 查表消除内层除法与索引)
    let x_lut: Vec<(usize, usize, f32)> = (0..out_w)
        .map(|x| {
            let u = ((x as f32) / (out_w.max(1) as f32)) * ((small_w - 1) as f32);
            let x0 = (u.floor() as usize).min((small_w - 1) as usize);
            let x1 = (x0 + 1).min((small_w - 1) as usize);
            (x0, x1, u - (x0 as f32))
        })
        .collect();
    let row_bytes = (out_w as usize) * 4;
    let sw_u = small_w as usize;
    canvas
        .par_chunks_mut(row_bytes)
        .enumerate()
        .for_each(|(y, row)| {
            let v = ((y as f32) / (out_h.max(1) as f32)) * ((small_h - 1) as f32);
            let y0 = (v.floor() as usize).min((small_h - 1) as usize);
            let y1 = (y0 + 1).min((small_h - 1) as usize);
            let wy = v - (y0 as f32);
            let r0 = &small[y0 * sw_u..(y0 + 1) * sw_u];
            let r1 = &small[y1 * sw_u..(y1 + 1) * sw_u];
            for (px, &(x0, x1, wx)) in row.as_chunks_mut::<4>().0.iter_mut().zip(x_lut.iter()) {
                let p00 = r0[x0];
                let p10 = r0[x1];
                let p01 = r1[x0];
                let p11 = r1[x1];
                for ch in 0..3 {
                    let top = p00[ch] + (p10[ch] - p00[ch]) * wx;
                    let bot = p01[ch] + (p11[ch] - p01[ch]) * wx;
                    let val = (top + (bot - top) * wy) * 0.90 + 10.0;
                    px[ch] = val.round().clamp(0.0, 255.0) as u8;
                }
                px[3] = 255;
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn draw_soft_card_shadow(
    canvas: &mut [u8],
    out_w: u32,
    out_h: u32,
    rx: f32,
    ry: f32,
    rw: f32,
    rh: f32,
    radius: f32,
    spread: f32,
) {
    let x1 = ((rx - spread).floor().max(0.0) as usize).min(out_w as usize);
    let y1 = ((ry - spread).floor().max(0.0) as usize).min(out_h as usize);
    let x2 = ((rx + rw + spread).ceil().max(0.0) as usize).min(out_w as usize);
    let y2 = ((ry + rh + spread).ceil().max(0.0) as usize).min(out_h as usize);
    if y2 <= y1 || x2 <= x1 {
        return;
    }
    let half_w = rw * 0.5;
    let half_h = rh * 0.5;
    let cx = rx + half_w;
    let cy = ry + half_h;
    let row_bytes = (out_w as usize) * 4;

    canvas[y1 * row_bytes..y2 * row_bytes]
        .par_chunks_mut(row_bytes)
        .enumerate()
        .for_each(|(off_y, row)| {
            let py = ((y1 + off_y) as f32) + 0.5;
            for (dx, px_slice) in row[x1 * 4..x2 * 4]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .enumerate()
            {
                let px = ((x1 + dx) as f32) + 0.5;
                let dist = rounded_box_sdf(px - cx, py - cy, half_w, half_h, radius);
                if dist >= spread {
                    continue;
                }
                let norm = (dist.max(0.0) / spread).clamp(0.0, 1.0);
                let falloff = (1.0 - norm) * (1.0 - norm);
                let shadow_a = falloff * 0.32;
                let inv = 1.0 - shadow_a;
                px_slice[0] = (f32::from(px_slice[0]) * inv).round() as u8;
                px_slice[1] = (f32::from(px_slice[1]) * inv).round() as u8;
                px_slice[2] = (f32::from(px_slice[2]) * inv).round() as u8;
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn composite_rounded_foreground(
    canvas: &mut [u8],
    out_w: u32,
    _out_h: u32,
    fg_rgba: &[u8],
    fg_w: u32,
    fg_h: u32,
    ox: u32,
    oy: u32,
    radius: f32,
) {
    let half_w = (fg_w as f32) * 0.5;
    let half_h = (fg_h as f32) * 0.5;
    let row_bytes = (out_w as usize) * 4;
    let ox_u = ox as usize;
    let oy_u = oy as usize;
    let fg_w_u = fg_w as usize;
    let fg_h_u = fg_h as usize;
    let r_ceil = (radius.ceil() as usize + 1).min(fg_w_u / 2).min(fg_h_u / 2);

    canvas[oy_u * row_bytes..(oy_u + fg_h_u) * row_bytes]
        .par_chunks_mut(row_bytes)
        .enumerate()
        .for_each(|(fy, row)| {
            let src_row = &fg_rgba[fy * fg_w_u * 4..(fy + 1) * fg_w_u * 4];
            let py = (fy as f32) + 0.5 - half_h;
            let in_vert_band = radius > 0.5 && (fy < r_ceil || fy >= fg_h_u - r_ceil);
            for (fx, (dst_px, src_px)) in row[ox_u * 4..(ox_u + fg_w_u) * 4]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(src_row.as_chunks::<4>().0.iter())
                .enumerate()
            {
                let corner_cov = if in_vert_band && (fx < r_ceil || fx >= fg_w_u - r_ceil) {
                    let px = (fx as f32) + 0.5 - half_w;
                    let d = rounded_box_sdf(px, py, half_w, half_h, radius);
                    (0.5 - d).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                if corner_cov <= 0.0 {
                    continue;
                }
                if src_px[3] == 255 && corner_cov >= 1.0 {
                    dst_px[0] = src_px[0];
                    dst_px[1] = src_px[1];
                    dst_px[2] = src_px[2];
                    continue;
                }
                let a = (f32::from(src_px[3]) / 255.0) * corner_cov;
                if a <= 0.001 {
                    continue;
                }
                let inv = 1.0 - a;
                dst_px[0] = (f32::from(src_px[0]) * a + f32::from(dst_px[0]) * inv)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                dst_px[1] = (f32::from(src_px[1]) * a + f32::from(dst_px[1]) * inv)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                dst_px[2] = (f32::from(src_px[2]) * a + f32::from(dst_px[2]) * inv)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
        });
}

#[inline]
fn rounded_box_sdf(dx: f32, dy: f32, half_w: f32, half_h: f32, radius: f32) -> f32 {
    let qx = dx.abs() - half_w + radius;
    let qy = dy.abs() - half_h + radius;
    if qx > 0.0 && qy > 0.0 {
        (qx * qx + qy * qy).sqrt() - radius
    } else {
        qx.max(qy) - radius
    }
}

/// 在交互叠加层的 `0xFFRRGGBB` 缓冲中实时所见即所得预览背景美化 (`Backdrop`):
/// 复刻导出链 `apply_backdrop_rgba` 的渐变 / 自模糊背衬、柔和卡片投影与前景圆角/异形蒙版合成,
/// 仅修改选区外扩 `padding_px` 范围内的可见像素, 返回受影响的屏幕区域供增量脏区追踪.
#[must_use]
pub fn render_backdrop_preview_argb(
    buf: &mut [u32],
    mon_w: u32,
    mon_h: u32,
    sel: PhysicalRect,
    cfg: &BackdropConfig,
    shape_mask: Option<&[u8]>,
    fg_scratch: &mut [u32],
) -> Option<PhysicalRect> {
    if cfg.style == BackdropStyle::None || sel.w == 0 || sel.h == 0 || mon_w == 0 || mon_h == 0 {
        return None;
    }
    let stride = mon_w as usize;
    let total_needed = stride.saturating_mul(mon_h as usize);
    if buf.len() < total_needed {
        return None;
    }
    let sx0 = sel.x.max(0) as usize;
    let sy0 = sel.y.max(0) as usize;
    let fg_w = sel.w as usize;
    let fg_h = sel.h as usize;
    let fg_len = fg_w.saturating_mul(fg_h);
    if sx0 + fg_w > stride || sy0 + fg_h > mon_h as usize || fg_scratch.len() < fg_len {
        return None;
    }

    let pad = i32::try_from(cfg.padding_px()).unwrap_or(0);
    let out_x = sel.x.saturating_sub(pad);
    let out_y = sel.y.saturating_sub(pad);
    let out_w = sel.w.saturating_add(cfg.padding_px().saturating_mul(2));
    let out_h = sel.h.saturating_add(cfg.padding_px().saturating_mul(2));
    if out_w == 0 || out_h == 0 {
        return None;
    }

    let vis_x0 = out_x.clamp(0, i32::try_from(mon_w).unwrap_or(i32::MAX)) as usize;
    let vis_y0 = out_y.clamp(0, i32::try_from(mon_h).unwrap_or(i32::MAX)) as usize;
    let vis_x1 = out_x
        .saturating_add(i32::try_from(out_w).unwrap_or(0))
        .clamp(0, i32::try_from(mon_w).unwrap_or(i32::MAX)) as usize;
    let vis_y1 = out_y
        .saturating_add(i32::try_from(out_h).unwrap_or(0))
        .clamp(0, i32::try_from(mon_h).unwrap_or(i32::MAX)) as usize;
    if vis_x1 <= vis_x0 || vis_y1 <= vis_y0 {
        return None;
    }

    // 复用调用方 `ScratchU32` 暂存当前选区前景 (稳态 0 B 堆分配, macOS 匿名 mmap 零 xzone 残留)
    let fg_argb = &mut fg_scratch[..fg_len];
    for ry in 0..fg_h {
        let src_start = (sy0 + ry) * stride + sx0;
        fg_argb[ry * fg_w..(ry + 1) * fg_w].copy_from_slice(&buf[src_start..src_start + fg_w]);
    }

    // 若为 SelfBlur, 构建与导出一致的 <=96px 3 趟盒式模糊背景小图 (<0.3ms)
    let blur_grid: Option<(Vec<[f32; 3]>, usize, usize)> = if cfg.style == BackdropStyle::SelfBlur {
        let small_w = sel.w.clamp(16, 96) as usize;
        let small_h = ((u64::from(sel.h) * (small_w as u64)) / u64::from(sel.w.max(1)))
            .clamp(16, 96) as usize;
        let mut small = vec![[0.0_f32; 3]; small_w * small_h];
        for sy in 0..small_h {
            let fy = ((((sy as f32) + 0.5) * (fg_h as f32) / (small_h as f32))
                .clamp(0.0, (fg_h - 1) as f32)) as usize;
            for sx in 0..small_w {
                let fx = ((((sx as f32) + 0.5) * (fg_w as f32) / (small_w as f32))
                    .clamp(0.0, (fg_w - 1) as f32)) as usize;
                let idx = fy * fg_w + fx;
                let px = fg_argb[idx];
                let a = shape_mask
                    .and_then(|m| m.get(idx).copied())
                    .map_or(1.0_f32, |v| f32::from(v) / 255.0);
                let r = f32::from(((px >> 16) & 0xff) as u8);
                let g = f32::from(((px >> 8) & 0xff) as u8);
                let b = f32::from((px & 0xff) as u8);
                small[sy * small_w + sx] = [
                    r * a + 44.0 * (1.0 - a),
                    g * a + 50.0 * (1.0 - a),
                    b * a + 64.0 * (1.0 - a),
                ];
            }
        }
        let br = 5_i32;
        let mut tmp = vec![[0.0_f32; 3]; small.len()];
        let sw_i = small_w as i32;
        let sh_i = small_h as i32;
        for _ in 0..3 {
            for y in 0..sh_i {
                let row = (y as usize) * small_w;
                for x in 0..sw_i {
                    let mut acc = [0.0_f32; 3];
                    let mut cnt = 0.0_f32;
                    for k in -br..=br {
                        let nx = (x + k).clamp(0, sw_i - 1) as usize;
                        let p = small[row + nx];
                        acc[0] += p[0];
                        acc[1] += p[1];
                        acc[2] += p[2];
                        cnt += 1.0;
                    }
                    tmp[row + (x as usize)] = [acc[0] / cnt, acc[1] / cnt, acc[2] / cnt];
                }
            }
            for y in 0..sh_i {
                for x in 0..sw_i {
                    let mut acc = [0.0_f32; 3];
                    let mut cnt = 0.0_f32;
                    for k in -br..=br {
                        let ny = (y + k).clamp(0, sh_i - 1) as usize;
                        let p = tmp[ny * small_w + (x as usize)];
                        acc[0] += p[0];
                        acc[1] += p[1];
                        acc[2] += p[2];
                        cnt += 1.0;
                    }
                    small[(y as usize) * small_w + (x as usize)] =
                        [acc[0] / cnt, acc[1] / cnt, acc[2] / cnt];
                }
            }
        }
        Some((small, small_w, small_h))
    } else {
        None
    };

    let (c0, c1) = cfg.style.preview_colors();
    let r0 = f32::from(c0[0]);
    let g0 = f32::from(c0[1]);
    let b0 = f32::from(c0[2]);
    let dr = f32::from(c1[0]) - r0;
    let dg = f32::from(c1[1]) - g0;
    let db = f32::from(c1[2]) - b0;
    let w_denom = (out_w.saturating_sub(1)).max(1) as f32;
    let h_denom = (out_h.saturating_sub(1)).max(1) as f32;

    let pad_f = cfg.padding_px() as f32;
    let radius = cfg.corner_radius_px().min((sel.w.min(sel.h) as f32) * 0.45);
    let half_w = (sel.w as f32) * 0.5;
    let half_h = (sel.h as f32) * 0.5;
    let card_cx = (sel.x as f32) + half_w;
    let card_cy = (sel.y as f32) + half_h;
    let shadow_dy = (pad_f * 0.24).clamp(4.0, 22.0);
    let shadow_spread = (pad_f * 0.55).clamp(8.0, 38.0);
    let shadow_cy = card_cy + shadow_dy;

    let sx1 = sx0 + fg_w;
    let sy1 = sy0 + fg_h;
    let r_ceil = (radius.ceil() as usize + 1).min(fg_w / 2).min(fg_h / 2);
    let opaque_fast_x0 = if shape_mask.is_none() {
        (sx0 + r_ceil).max(vis_x0)
    } else {
        vis_x1
    };
    let opaque_fast_x1 = if shape_mask.is_none() {
        sx1.saturating_sub(r_ceil).min(vis_x1)
    } else {
        vis_x0
    };

    buf[vis_y0 * stride..vis_y1 * stride]
        .par_chunks_mut(stride)
        .enumerate()
        .for_each(|(off_y, row)| {
            let vy = vis_y0 + off_y;
            let oy = (vy as i32) - out_y;
            let vy_t = ((oy as f32) / h_denom) * 0.42;
            let py_f = (vy as f32) + 0.5;
            let in_sel_y = vy >= sy0 && vy < sy1;
            let fy = vy.saturating_sub(sy0);
            let in_corner_y = in_sel_y && radius > 0.5 && (fy < r_ceil || fy >= fg_h - r_ceil);
            let has_opaque_interior =
                shape_mask.is_none() && in_sel_y && !in_corner_y && opaque_fast_x0 < opaque_fast_x1;

            let paint_px = |vx: usize, dst: &mut u32| {
                let ox = (vx as i32) - out_x;

                // 1. 背景色 (SelfBlur 双线性采样 或 对角渐变)
                let (mut br, mut bg, mut bb) = if let Some((ref small, sw, sh)) = blur_grid {
                    let u = ((ox.max(0) as f32) / (out_w.max(1) as f32)) * ((sw - 1) as f32);
                    let v = ((oy.max(0) as f32) / (out_h.max(1) as f32)) * ((sh - 1) as f32);
                    let x0 = (u.floor() as usize).min(sw - 1);
                    let x1 = (x0 + 1).min(sw - 1);
                    let y0 = (v.floor() as usize).min(sh - 1);
                    let y1 = (y0 + 1).min(sh - 1);
                    let wx = u - (x0 as f32);
                    let wy = v - (y0 as f32);
                    let p00 = small[y0 * sw + x0];
                    let p10 = small[y0 * sw + x1];
                    let p01 = small[y1 * sw + x0];
                    let p11 = small[y1 * sw + x1];
                    let ch = |i: usize| {
                        let top = p00[i] + (p10[i] - p00[i]) * wx;
                        let bot = p01[i] + (p11[i] - p01[i]) * wx;
                        (top + (bot - top) * wy) * 0.90 + 10.0
                    };
                    (ch(0), ch(1), ch(2))
                } else {
                    let xt = ((ox as f32) / w_denom) * 0.58;
                    let t = (xt + vy_t).clamp(0.0, 1.0);
                    (r0 + dr * t, g0 + dg * t, b0 + db * t)
                };

                // 2. 柔和卡片投影 (与 draw_soft_card_shadow 数学等价)
                let px_f = (vx as f32) + 0.5;
                let sdist =
                    rounded_box_sdf(px_f - card_cx, py_f - shadow_cy, half_w, half_h, radius);
                if sdist < shadow_spread {
                    let norm = (sdist.max(0.0) / shadow_spread).clamp(0.0, 1.0);
                    let falloff = (1.0 - norm) * (1.0 - norm);
                    let inv = 1.0 - falloff * 0.32;
                    br *= inv;
                    bg *= inv;
                    bb *= inv;
                }

                // 3. 前景合成 (圆角裁切 + 可选异形蒙版)
                if in_sel_y && vx >= sx0 && vx < sx1 {
                    let fx = vx - sx0;
                    let corner_cov = if in_corner_y && (fx < r_ceil || fx >= fg_w - r_ceil) {
                        let d =
                            rounded_box_sdf(px_f - card_cx, py_f - card_cy, half_w, half_h, radius);
                        (0.5 - d).clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    let mask_cov = shape_mask
                        .and_then(|m| m.get(fy * fg_w + fx).copied())
                        .map_or(1.0_f32, |v| f32::from(v) / 255.0);
                    let cov = corner_cov * mask_cov;
                    if cov > 0.001 {
                        let fg_px = fg_argb[fy * fg_w + fx];
                        if cov >= 0.999 {
                            *dst = 0xFF00_0000 | (fg_px & 0x00FF_FFFF);
                            return;
                        }
                        let fr = f32::from(((fg_px >> 16) & 0xff) as u8);
                        let fg_g = f32::from(((fg_px >> 8) & 0xff) as u8);
                        let fb = f32::from((fg_px & 0xff) as u8);
                        let inv = 1.0 - cov;
                        br = fr * cov + br * inv;
                        bg = fg_g * cov + bg * inv;
                        bb = fb * cov + bb * inv;
                    }
                }

                let rr = br.round().clamp(0.0, 255.0) as u32;
                let gg = bg.round().clamp(0.0, 255.0) as u32;
                let bb_u = bb.round().clamp(0.0, 255.0) as u32;
                *dst = 0xFF00_0000 | (rr << 16) | (gg << 8) | bb_u;
            };

            if has_opaque_interior {
                // 跳过不透明前景核心矩形区 (~85% 像素): 仅对左右边距与圆角带计算背景和投影, 核心区直拷原前景
                for (i, dst) in row[vis_x0..opaque_fast_x0].iter_mut().enumerate() {
                    paint_px(vis_x0 + i, dst);
                }
                let src_row = &fg_argb
                    [fy * fg_w + (opaque_fast_x0 - sx0)..fy * fg_w + (opaque_fast_x1 - sx0)];
                for (dst, &fg_px) in row[opaque_fast_x0..opaque_fast_x1]
                    .iter_mut()
                    .zip(src_row.iter())
                {
                    *dst = 0xFF00_0000 | (fg_px & 0x00FF_FFFF);
                }
                for (i, dst) in row[opaque_fast_x1..vis_x1].iter_mut().enumerate() {
                    paint_px(opaque_fast_x1 + i, dst);
                }
            } else {
                for (i, dst) in row[vis_x0..vis_x1].iter_mut().enumerate() {
                    paint_px(vis_x0 + i, dst);
                }
            }
        });

    Some(PhysicalRect {
        x: i32::try_from(vis_x0).unwrap_or(0),
        y: i32::try_from(vis_y0).unwrap_or(0),
        w: u32::try_from(vis_x1 - vis_x0).unwrap_or(1),
        h: u32::try_from(vis_y1 - vis_y0).unwrap_or(1),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backdrop_pads_dimensions_and_leaves_none_unchanged() {
        let fg = vec![180_u8; 40 * 30 * 4];
        let (same, w0, h0) = apply_backdrop_rgba(&fg, 40, 30, &BackdropConfig::default());
        assert_eq!((w0, h0), (40, 30));
        assert_eq!(same.len(), fg.len());

        let cfg = BackdropConfig {
            style: BackdropStyle::SelfBlur,
            padding_pt: 20.0,
            corner_radius_pt: 8.0,
            scale: 1.0,
        };
        let (padded, w1, h1) = apply_backdrop_rgba(&fg, 40, 30, &cfg);
        assert_eq!((w1, h1), (80, 70));
        assert_eq!(padded.len(), 80 * 70 * 4);
    }

    #[test]
    fn live_backdrop_preview_paints_padding_and_respects_corner_radius() {
        let mon_w = 160_u32;
        let mon_h = 120_u32;
        let sel = PhysicalRect {
            x: 40,
            y: 30,
            w: 80,
            h: 60,
        };
        let mut buf_sharp = vec![0xFF10_1010_u32; (mon_w * mon_h) as usize];
        for y in sel.y..sel.y + sel.h as i32 {
            for x in sel.x..sel.x + sel.w as i32 {
                buf_sharp[(y as usize) * (mon_w as usize) + (x as usize)] = 0xFF20_2020;
            }
        }
        let mut buf_round = buf_sharp.clone();

        let sharp_cfg = BackdropConfig {
            style: BackdropStyle::SunsetPeach,
            padding_pt: 16.0,
            corner_radius_pt: 0.0,
            scale: 1.0,
        };
        let round_cfg = BackdropConfig {
            corner_radius_pt: 18.0,
            ..sharp_cfg
        };
        let mut scratch = vec![0_u32; (sel.w * sel.h) as usize];
        let vis = render_backdrop_preview_argb(
            &mut buf_sharp,
            mon_w,
            mon_h,
            sel,
            &sharp_cfg,
            None,
            &mut scratch,
        )
        .expect("visible backdrop rect");
        assert_eq!(
            vis,
            PhysicalRect {
                x: 24,
                y: 14,
                w: 112,
                h: 92,
            }
        );
        render_backdrop_preview_argb(
            &mut buf_round,
            mon_w,
            mon_h,
            sel,
            &round_cfg,
            None,
            &mut scratch,
        )
        .expect("visible rounded backdrop rect");

        // 外扩边距区已着上暖色渐变, 而外围暗幕区未被破坏
        let pad_px = buf_sharp[18 * (mon_w as usize) + 30];
        assert_ne!(
            pad_px, 0xFF10_1010,
            "padding ring should show backdrop gradient"
        );
        assert_eq!(
            buf_sharp[2 * (mon_w as usize) + 2],
            0xFF10_1010,
            "outside backdrop bounds must stay untouched"
        );
        // 选区左上角极点: 直角下保留前景深灰, 圆角下露出渐变底色
        let corner_idx = (sel.y as usize) * (mon_w as usize) + (sel.x as usize);
        assert_eq!(buf_sharp[corner_idx], 0xFF20_2020);
        assert_ne!(
            buf_round[corner_idx], 0xFF20_2020,
            "rounded corner should reveal backdrop gradient at corner vertex"
        );
    }
}
