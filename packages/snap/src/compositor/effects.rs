use super::*;

#[inline]
pub(super) fn bilinear_argb(src: &[u32], w: usize, h: usize, sx: f32, sy: f32) -> (f32, f32, f32) {
    let x0 = (sx.floor() as usize).min(w.saturating_sub(1));
    let y0 = (sy.floor() as usize).min(h.saturating_sub(1));
    let x1 = (x0 + 1).min(w.saturating_sub(1));
    let y1 = (y0 + 1).min(h.saturating_sub(1));
    let fx = (sx - x0 as f32).clamp(0.0, 1.0);
    let fy = (sy - y0 as f32).clamp(0.0, 1.0);
    let p00 = src[y0 * w + x0];
    let p10 = src[y0 * w + x1];
    let p01 = src[y1 * w + x0];
    let p11 = src[y1 * w + x1];
    let ch = |shift: u32| -> f32 {
        let c00 = ((p00 >> shift) & 0xff) as f32;
        let c10 = ((p10 >> shift) & 0xff) as f32;
        let c01 = ((p01 >> shift) & 0xff) as f32;
        let c11 = ((p11 >> shift) & 0xff) as f32;
        let top = c00 + (c10 - c00) * fx;
        let bot = c01 + (c11 - c01) * fx;
        top + (bot - top) * fy
    };
    (ch(16), ch(8), ch(0))
}

#[inline]
pub(super) fn bilinear_rgba(src: &[u8], w: usize, h: usize, sx: f32, sy: f32) -> (f32, f32, f32) {
    let x0 = (sx.floor() as usize).min(w.saturating_sub(1));
    let y0 = (sy.floor() as usize).min(h.saturating_sub(1));
    let x1 = (x0 + 1).min(w.saturating_sub(1));
    let y1 = (y0 + 1).min(h.saturating_sub(1));
    let fx = (sx - x0 as f32).clamp(0.0, 1.0);
    let fy = (sy - y0 as f32).clamp(0.0, 1.0);
    let i00 = (y0 * w + x0) * 4;
    let i10 = (y0 * w + x1) * 4;
    let i01 = (y1 * w + x0) * 4;
    let i11 = (y1 * w + x1) * 4;
    let ch = |k: usize| -> f32 {
        let c00 = f32::from(src[i00 + k]);
        let c10 = f32::from(src[i10 + k]);
        let c01 = f32::from(src[i01 + k]);
        let c11 = f32::from(src[i11 + k]);
        let top = c00 + (c10 - c00) * fx;
        let bot = c01 + (c11 - c01) * fx;
        top + (bot - top) * fy
    };
    (ch(0), ch(1), ch(2))
}

#[inline]
pub(super) fn loupe_pixel_composite(
    dx: f32,
    dy: f32,
    r: f32,
    ring_w: f32,
    shadow_spread: f32,
    bg_rgb: (f32, f32, f32),
    sample_rgb: impl FnOnce() -> (f32, f32, f32),
) -> Option<(u8, u8, u8)> {
    let dist = dx.hypot(dy);
    if dist > r + 0.8 {
        let sdist = dx.hypot(dy - shadow_spread * 0.22);
        if sdist < r + shadow_spread {
            let t = ((sdist - r.max(1.0)) / shadow_spread).clamp(0.0, 1.0);
            let s_alpha = (1.0 - t) * (1.0 - t) * 0.44;
            let inv = 1.0 - s_alpha;
            return Some((
                (bg_rgb.0 * inv).round().clamp(0.0, 255.0) as u8,
                (bg_rgb.1 * inv).round().clamp(0.0, 255.0) as u8,
                (bg_rgb.2 * inv).round().clamp(0.0, 255.0) as u8,
            ));
        }
        return None;
    }

    let (zr, zg, zb) = sample_rgb();
    let r_in = (r - ring_w).max(2.0);
    if dist <= r_in - 0.6 {
        return Some((
            zr.round().clamp(0.0, 255.0) as u8,
            zg.round().clamp(0.0, 255.0) as u8,
            zb.round().clamp(0.0, 255.0) as u8,
        ));
    }

    // 环内侧抗锯齿 + 外侧微妙深灰发丝边 (让白环在纯白底上也清透分明)
    let inner_blend = ((dist - (r_in - 0.6)) / 1.2).clamp(0.0, 1.0);
    let ir = zr + (255.0 - zr) * inner_blend;
    let ig = zg + (255.0 - zg) * inner_blend;
    let ib = zb + (255.0 - zb) * inner_blend;

    let outer_edge_cov = ((r + 0.6 - dist) / 1.2).clamp(0.0, 1.0);
    let is_rim = dist > r - 0.9;
    let (rr, rg, rb) = if is_rim {
        let rim_mix = ((dist - (r - 0.9)) / 0.9).clamp(0.0, 1.0) * 0.35;
        (
            ir * (1.0 - rim_mix),
            ig * (1.0 - rim_mix),
            ib * (1.0 - rim_mix),
        )
    } else {
        (ir, ig, ib)
    };
    let fr = bg_rgb.0 + (rr - bg_rgb.0) * outer_edge_cov;
    let fg = bg_rgb.1 + (rg - bg_rgb.1) * outer_edge_cov;
    let fb = bg_rgb.2 + (rb - bg_rgb.2) * outer_edge_cov;
    Some((
        fr.round().clamp(0.0, 255.0) as u8,
        fg.round().clamp(0.0, 255.0) as u8,
        fb.round().clamp(0.0, 255.0) as u8,
    ))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_spotlight_loupes_argb(
    buf: &mut [u32],
    mon_w: u32,
    sel: PhysicalRect,
    items: &[AnnotationItem],
    preview: &[DrawPrimitive],
    _scale: f32,
    loupe_src: &mut ScratchU32,
    shape_mask: Option<&[u8]>,
) {
    let sw = sel.w as usize;
    let sh = sel.h as usize;
    let need = sw * sh;
    if need == 0 {
        return;
    }
    loupe_src.ensure_len(need);
    let loupe_slice = &mut loupe_src.as_mut_slice()[..need];
    let stride = mon_w as usize;
    for ry in 0..sh {
        let row_off = ((sel.y as usize) + ry) * stride + (sel.x as usize);
        if row_off + sw > buf.len() {
            break;
        }
        loupe_slice[ry * sw..(ry + 1) * sw].copy_from_slice(&buf[row_off..row_off + sw]);
        let mask_row_start = ry * sw;
        // 选区非放大镜基底压暗至 ~72% (184 / 256), 与外部 50% 形成清晰的三级光影梯度
        for (rx, px) in buf[row_off..row_off + sw].iter_mut().enumerate() {
            if shape_mask.is_some_and(|m| m.get(mask_row_start + rx).copied().unwrap_or(255) == 0) {
                continue;
            }
            *px = dim_pixel_argb(*px, 184);
        }
    }
    let loupe_src: &[u32] = loupe_slice;

    let max_x = sw as f32 - 1.001;
    let max_y = sh as f32 - 1.001;
    for prim in items.iter().map(|it| &it.primitive).chain(preview.iter()) {
        let DrawPrimitive::MagnifierLoupe {
            center,
            sample_center,
            radius_px,
            zoom,
            border_px,
        } = prim
        else {
            continue;
        };
        let r = radius_px.clamp(16.0, 420.0);
        let z = zoom.clamp(1.2, 6.0);
        let ring_w = border_px.clamp(1.0, 24.0);
        let shadow_spread = (r * 0.14).clamp(6.0, 18.0);
        let bound = r + ring_w + shadow_spread + 2.0;

        let x1 = (center.x - bound).floor().max(0.0) as i32;
        let x2 = (center.x + bound).ceil().min(sw as f32) as i32;
        let y1 = (center.y - bound).floor().max(0.0) as i32;
        let y2 = (center.y + bound).ceil().min(sh as f32) as i32;

        for ly in y1..y2 {
            let row_off = ((sel.y + ly) as usize) * stride + (sel.x as usize);
            let dy = ly as f32 + 0.5 - center.y;
            let mask_row = (ly as usize) * sw;
            for lx in x1..x2 {
                if shape_mask
                    .is_some_and(|m| m.get(mask_row + (lx as usize)).copied().unwrap_or(255) == 0)
                {
                    continue;
                }
                let idx = row_off + (lx as usize);
                if idx >= buf.len() {
                    continue;
                }
                let bg = buf[idx];
                let bg_rgb = (
                    ((bg >> 16) & 0xff) as f32,
                    ((bg >> 8) & 0xff) as f32,
                    (bg & 0xff) as f32,
                );
                let dx = lx as f32 + 0.5 - center.x;
                if let Some((nr, ng, nb)) =
                    loupe_pixel_composite(dx, dy, r, ring_w, shadow_spread, bg_rgb, || {
                        let sx = (sample_center.x + dx / z).clamp(0.0, max_x);
                        let sy = (sample_center.y + dy / z).clamp(0.0, max_y);
                        bilinear_argb(loupe_src, sw, sh, sx, sy)
                    })
                {
                    buf[idx] = pack_rgb(nr, ng, nb);
                }
            }
        }
    }
}

pub(super) fn apply_spotlight_loupes_rgba(
    out_rgba: &mut [u8],
    out_w: u32,
    out_h: u32,
    items: &[AnnotationItem],
) {
    let w = out_w as usize;
    let h = out_h as usize;
    if w == 0 || h == 0 {
        return;
    }
    let orig_crop = ScratchBytes::from_slice_for_export(out_rgba);
    for px in out_rgba.as_chunks_mut::<4>().0.iter_mut() {
        px[0] = ((u16::from(px[0]) * 184) >> 8) as u8;
        px[1] = ((u16::from(px[1]) * 184) >> 8) as u8;
        px[2] = ((u16::from(px[2]) * 184) >> 8) as u8;
    }

    let max_x = w as f32 - 1.001;
    let max_y = h as f32 - 1.001;
    for item in items {
        let DrawPrimitive::MagnifierLoupe {
            center,
            sample_center,
            radius_px,
            zoom,
            border_px,
        } = &item.primitive
        else {
            continue;
        };
        let r = radius_px.clamp(16.0, 420.0);
        let z = zoom.clamp(1.2, 6.0);
        let ring_w = border_px.clamp(1.0, 24.0);
        let shadow_spread = (r * 0.14).clamp(6.0, 18.0);
        let bound = r + ring_w + shadow_spread + 2.0;

        let x1 = (center.x - bound).floor().max(0.0) as i32;
        let x2 = (center.x + bound).ceil().min(w as f32) as i32;
        let y1 = (center.y - bound).floor().max(0.0) as i32;
        let y2 = (center.y + bound).ceil().min(h as f32) as i32;

        for ly in y1..y2 {
            let dy = ly as f32 + 0.5 - center.y;
            for lx in x1..x2 {
                let off = ((ly as usize) * w + (lx as usize)) * 4;
                if off + 3 >= out_rgba.len() {
                    continue;
                }
                let bg_rgb = (
                    f32::from(out_rgba[off]),
                    f32::from(out_rgba[off + 1]),
                    f32::from(out_rgba[off + 2]),
                );
                let dx = lx as f32 + 0.5 - center.x;
                if let Some((nr, ng, nb)) =
                    loupe_pixel_composite(dx, dy, r, ring_w, shadow_spread, bg_rgb, || {
                        let sx = (sample_center.x + dx / z).clamp(0.0, max_x);
                        let sy = (sample_center.y + dy / z).clamp(0.0, max_y);
                        bilinear_rgba(&orig_crop, w, h, sx, sy)
                    })
                {
                    out_rgba[off] = nr;
                    out_rgba[off + 1] = ng;
                    out_rgba[off + 2] = nb;
                    out_rgba[off + 3] = 255;
                }
            }
        }
    }
}

/// 窗口吸附圆角柔光描边几何:
/// - `x1..x2, y1..y2` 与 `corner_radii`: 真实高亮透出区 (四边 0px 内缩、无暗条、点击选区零跳变);
/// - `stroke_*` 与 `stroke_corner_radii`: 可见柔光描边路径 (仅对触屏物理边界微内缩 `3pt` 并采用同心圆角半径, 避免 MBP 圆角玻璃裁断白色描边).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SnapHighlightGeometry {
    pub x1: i32,
    pub y1: i32,
    pub x2: i32,
    pub y2: i32,
    /// 四角独立透出圆角半径 (物理像素): `[左上, 右上, 右下, 左下]`.
    pub corner_radii: [i32; 4],
    pub stroke_x1: i32,
    pub stroke_y1: i32,
    pub stroke_x2: i32,
    pub stroke_y2: i32,
    /// 四角独立描边圆角半径 (物理像素): `[左上, 右上, 右下, 左下]`.
    pub stroke_corner_radii: [i32; 4],
}

/// 依显示器物理形状(如 MacBook Pro 连续圆角 vs 外接直角屏)与吸附模式(窗口 vs UI 元素)计算高亮框几何:
/// 透出区四边严格与真实窗口边界 1:1 齐平 (零内缩、无暗幕遮边、点击选区零跳变);
/// 仅绘制的高亮描边在触屏物理边缘内缩 `3pt` 并配同心圆角 `max(physical_corner_radius_pt - 3.0, base_rad_pt)`, 保证圆角屏四边与弯角 100% 完整不断裂.
#[allow(clippy::too_many_lines)]
pub(crate) fn compute_snap_highlight_geometry(
    mon_w: u32,
    mon_h: u32,
    win: PhysicalRect,
    s: f32,
    base_rad_pt: f32,
    display_corner_radius_pt: f32,
    is_element_snap: bool,
) -> Option<SnapHighlightGeometry> {
    if win.w < 4 || win.h < 4 {
        return None;
    }
    let mw = i32::try_from(mon_w).unwrap_or(0);
    let mh = i32::try_from(mon_h).unwrap_or(0);
    let x1 = win.x.clamp(0, mw);
    let y1 = win.y.clamp(0, mh);
    let x2 = (win.x + i32::try_from(win.w).unwrap_or(0)).clamp(x1, mw);
    let y2 = (win.y + i32::try_from(win.h).unwrap_or(0)).clamp(y1, mh);
    if x2 - x1 < 4 || y2 - y1 < 4 {
        return None;
    }

    let eff_w = (x2 - x1) as f32;
    let eff_h = (y2 - y1) as f32;
    let max_rad = (eff_w * 0.44).min(eff_h * 0.44);

    if is_element_snap {
        let r = (base_rad_pt * s).min(max_rad).round() as i32;
        return Some(SnapHighlightGeometry {
            x1,
            y1,
            x2,
            y2,
            corner_radii: [r, r, r, r],
            stroke_x1: x1,
            stroke_y1: y1,
            stroke_x2: x2,
            stroke_y2: y2,
            stroke_corner_radii: [r, r, r, r],
        });
    }

    let edge_tol = (3.0 * s).round() as i32;
    let touch_l = x1 <= edge_tol;
    let touch_t = y1 <= edge_tol;
    let touch_r = x2 >= (mw - edge_tol);
    let touch_b = y2 >= (mh - edge_tol);

    let min_dim_pt = (eff_w.min(eff_h)) / s.max(1.0);
    let adaptive_base_pt = if min_dim_pt < 260.0 {
        base_rad_pt.min((min_dim_pt * 0.08).clamp(8.0, 14.0))
    } else {
        base_rad_pt
    };
    let base_rad = adaptive_base_pt * s;

    let is_rounded_display = display_corner_radius_pt > 0.5;
    let corner_screen_rad = if is_rounded_display {
        (display_corner_radius_pt * s).max(base_rad)
    } else {
        0.0
    };
    let r_tl = if touch_l && touch_t {
        corner_screen_rad
    } else {
        base_rad
    }
    .min(max_rad)
    .round() as i32;
    let r_tr = if touch_r && touch_t {
        corner_screen_rad
    } else {
        base_rad
    }
    .min(max_rad)
    .round() as i32;
    let r_br = if touch_r && touch_b {
        corner_screen_rad
    } else {
        base_rad
    }
    .min(max_rad)
    .round() as i32;
    let r_bl = if touch_l && touch_b {
        corner_screen_rad
    } else {
        base_rad
    }
    .min(max_rad)
    .round() as i32;

    // 仅对可见描边在触屏物理边做 3pt 安全内缩并采用同心圆角半径, 避免 MBP 玻璃圆角与屏幕边框吃掉白边/外阴影
    let stroke_inset_pt = 3.0_f32;
    let stroke_inset = (stroke_inset_pt * s).round() as i32;
    let cand_sx1 = if touch_l { x1 + stroke_inset } else { x1 };
    let cand_sy1 = if touch_t { y1 + stroke_inset } else { y1 };
    let cand_sx2 = if touch_r { x2 - stroke_inset } else { x2 };
    let cand_sy2 = if touch_b { y2 - stroke_inset } else { y2 };
    let (stroke_x1, stroke_y1, stroke_x2, stroke_y2) =
        if cand_sx2 - cand_sx1 >= 4 && cand_sy2 - cand_sy1 >= 4 {
            (cand_sx1, cand_sy1, cand_sx2, cand_sy2)
        } else {
            (x1, y1, x2, y2)
        };
    let stroke_max_rad =
        (((stroke_x2 - stroke_x1) as f32) * 0.44).min(((stroke_y2 - stroke_y1) as f32) * 0.44);
    let stroke_corner_screen_rad = if is_rounded_display {
        (display_corner_radius_pt - stroke_inset_pt).max(adaptive_base_pt) * s
    } else {
        0.0
    };
    let sr_tl = if touch_l && touch_t {
        stroke_corner_screen_rad
    } else {
        base_rad
    }
    .min(stroke_max_rad)
    .round() as i32;
    let sr_tr = if touch_r && touch_t {
        stroke_corner_screen_rad
    } else {
        base_rad
    }
    .min(stroke_max_rad)
    .round() as i32;
    let sr_br = if touch_r && touch_b {
        stroke_corner_screen_rad
    } else {
        base_rad
    }
    .min(stroke_max_rad)
    .round() as i32;
    let sr_bl = if touch_l && touch_b {
        stroke_corner_screen_rad
    } else {
        base_rad
    }
    .min(stroke_max_rad)
    .round() as i32;

    Some(SnapHighlightGeometry {
        x1,
        y1,
        x2,
        y2,
        corner_radii: [r_tl, r_tr, r_br, r_bl],
        stroke_x1,
        stroke_y1,
        stroke_x2,
        stroke_y2,
        stroke_corner_radii: [sr_tl, sr_tr, sr_br, sr_bl],
    })
}

/// Simultaneously dim areas outside rounded corners, draw direct straight border edges, and render 4 independent corner subrects without whole-screen allocation.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn draw_window_snap_highlight(
    buf: &mut [u32],
    orig_argb: &[u32],
    scratch: &mut OverlayScratch,
    mon_w: u32,
    mon_h: u32,
    win: PhysicalRect,
    s: f32,
    display_corner_radius_pt: f32,
    is_element_snap: bool,
    theme: &PlatformTheme,
) {
    let mw = i32::try_from(mon_w).unwrap_or(0);
    let mh = i32::try_from(mon_h).unwrap_or(0);
    let base_rad_pt = if is_element_snap {
        theme.element_snap_radius_pt
    } else {
        theme.window_snap_radius_pt
    };

    let Some(geom) = compute_snap_highlight_geometry(
        mon_w,
        mon_h,
        win,
        s,
        base_rad_pt,
        display_corner_radius_pt,
        is_element_snap,
    ) else {
        return;
    };
    let SnapHighlightGeometry {
        x1,
        y1,
        x2,
        y2,
        corner_radii: [r_tl, r_tr, r_br, r_bl],
        stroke_x1,
        stroke_y1,
        stroke_x2,
        stroke_y2,
        stroke_corner_radii: [sr_tl, sr_tr, sr_br, sr_bl],
    } = geom;

    let stride = mon_w as usize;

    // 将方形 reveal_rect 在四角各自独立圆弧外露出的像素恢复为暗幕, 保持四边 0px 零暗条
    let corner_centers = [
        (r_tl, x1, y1, x1 + r_tl, y1 + r_tl),
        (r_tr, x2 - r_tr, y1, x2 - r_tr, y1 + r_tr),
        (r_bl, x1, y2 - r_bl, x1 + r_bl, y2 - r_bl),
        (r_br, x2 - r_br, y2 - r_br, x2 - r_br, y2 - r_br),
    ];
    for (r_c, bx, by, cx, cy) in corner_centers {
        if r_c < 2 {
            continue;
        }
        let fr = r_c as f32;
        let fr2 = fr * fr;
        for dy in 0..r_c {
            let py = by + dy;
            if py < 0 || py >= mh {
                continue;
            }
            let fdy = (py as f32 + 0.5) - (cy as f32);
            let fdy2 = fdy * fdy;
            let row = (py as usize) * stride;
            for dx in 0..r_c {
                let px = bx + dx;
                if px < 0 || px >= mw {
                    continue;
                }
                let fdx = (px as f32 + 0.5) - (cx as f32);
                if fdx * fdx + fdy2 > fr2 {
                    let idx = row + (px as usize);
                    if scratch.live_alpha_mode {
                        if idx < buf.len() {
                            buf[idx] = LIVE_DIM_PIXEL;
                        }
                    } else if idx < buf.len() && idx < orig_argb.len() {
                        buf[idx] = dim_pixel_argb(orig_argb[idx], 128);
                    }
                }
            }
        }
    }

    let glow_w = (2.0 * s).round().max(1.0) as i32;
    let core_w = (1.5 * s).round().max(1.0) as i32;
    let glow_c = theme.window_snap_shadow;
    let core_c = theme.window_snap_border;

    let live_alpha = scratch.live_alpha_mode;

    // 1. 纯中性黑白双层窗口边框直线段 (触屏边已做 3pt 同心内缩, 各角半径各自独立衔接)
    if stroke_x2 - stroke_x1 > sr_tl + sr_tr {
        let sx = stroke_x1 + sr_tl;
        let ex = stroke_x2 - sr_tr;
        fill_argb_rect_blend_mode(
            buf,
            mon_w,
            mon_h,
            sx,
            stroke_y1 - glow_w,
            ex,
            stroke_y1,
            glow_c,
            live_alpha,
        );
        fill_argb_rect_blend_mode(
            buf,
            mon_w,
            mon_h,
            sx,
            stroke_y1,
            ex,
            stroke_y1 + core_w,
            core_c,
            live_alpha,
        );
    }
    if stroke_x2 - stroke_x1 > sr_bl + sr_br {
        let sx = stroke_x1 + sr_bl;
        let ex = stroke_x2 - sr_br;
        fill_argb_rect_blend_mode(
            buf,
            mon_w,
            mon_h,
            sx,
            stroke_y2,
            ex,
            stroke_y2 + glow_w,
            glow_c,
            live_alpha,
        );
        fill_argb_rect_blend_mode(
            buf,
            mon_w,
            mon_h,
            sx,
            stroke_y2 - core_w,
            ex,
            stroke_y2,
            core_c,
            live_alpha,
        );
    }
    if stroke_y2 - stroke_y1 > sr_tl + sr_bl {
        let sy = stroke_y1 + sr_tl;
        let ey = stroke_y2 - sr_bl;
        fill_argb_rect_blend_mode(
            buf,
            mon_w,
            mon_h,
            stroke_x1 - glow_w,
            sy,
            stroke_x1,
            ey,
            glow_c,
            live_alpha,
        );
        fill_argb_rect_blend_mode(
            buf,
            mon_w,
            mon_h,
            stroke_x1,
            sy,
            stroke_x1 + core_w,
            ey,
            core_c,
            live_alpha,
        );
    }
    if stroke_y2 - stroke_y1 > sr_tr + sr_br {
        let sy = stroke_y1 + sr_tr;
        let ey = stroke_y2 - sr_br;
        fill_argb_rect_blend_mode(
            buf,
            mon_w,
            mon_h,
            stroke_x2,
            sy,
            stroke_x2 + glow_w,
            ey,
            glow_c,
            live_alpha,
        );
        fill_argb_rect_blend_mode(
            buf,
            mon_w,
            mon_h,
            stroke_x2 - core_w,
            sy,
            stroke_x2,
            ey,
            core_c,
            live_alpha,
        );
    }

    // 2. 四角微 subrect 圆弧 (各角依 `sr_c` 独立绘制, 与物理圆角同心贴合)
    let pad = glow_w + 2;
    let corner_rects = [
        (0_u8, sr_tl, stroke_x1, stroke_y1),
        (1_u8, sr_tr, stroke_x2 - sr_tr, stroke_y1),
        (2_u8, sr_br, stroke_x2 - sr_br, stroke_y2 - sr_br),
        (3_u8, sr_bl, stroke_x1, stroke_y2 - sr_bl),
    ];
    let k = 0.552_284_8_f32;
    let arc_layers = [
        (-(glow_w as f32 * 0.5), glow_w as f32, glow_c),
        (core_w as f32 * 0.5, core_w as f32, core_c),
    ];

    for (corner_id, r_c, rx, ry) in corner_rects {
        if r_c < 2 {
            continue;
        }
        let cw = u32::try_from(r_c).unwrap_or(1);
        let c_rect = PhysicalRect {
            x: rx,
            y: ry,
            w: cw,
            h: cw,
        };
        scratch.render_subrect(buf, mon_w, mon_h, c_rect, pad, |pm, lc| {
            let fx = lc.x as f32;
            let fy = lc.y as f32;
            let fr = r_c as f32;
            for (inset, stroke_w, color) in arc_layers {
                let ar = (fr - inset).max(1.0);
                let ck = ar * k;
                let mut pb = PathBuilder::new();
                match corner_id {
                    0 => {
                        pb.move_to(fx + inset, fy + fr);
                        pb.cubic_to(
                            fx + inset,
                            fy + fr - ck,
                            fx + fr - ck,
                            fy + inset,
                            fx + fr,
                            fy + inset,
                        );
                    }
                    1 => {
                        pb.move_to(fx, fy + inset);
                        pb.cubic_to(
                            fx + ck,
                            fy + inset,
                            fx + fr - inset,
                            fy + fr - ck,
                            fx + fr - inset,
                            fy + fr,
                        );
                    }
                    2 => {
                        pb.move_to(fx + fr - inset, fy);
                        pb.cubic_to(
                            fx + fr - inset,
                            fy + ck,
                            fx + ck,
                            fy + fr - inset,
                            fx,
                            fy + fr - inset,
                        );
                    }
                    _ => {
                        pb.move_to(fx + fr, fy + fr - inset);
                        pb.cubic_to(
                            fx + fr - ck,
                            fy + fr - inset,
                            fx + inset,
                            fy + ck,
                            fx + inset,
                            fy,
                        );
                    }
                }
                if let Some(path) = pb.finish() {
                    let st = Stroke {
                        width: stroke_w,
                        line_cap: LineCap::Butt,
                        ..Stroke::default()
                    };
                    stroke_solid_path(pm, &path, color, &st);
                }
            }
        });
    }
}

/// 计算背板区域下层全量像素 64-bit 指纹 (按双像素 `u64` 步进, 600×40 面板 <8µs), 任意单像素变化均精确失效毛玻璃缓存.
#[inline]
pub(super) fn fingerprint_frosted_bg(
    buf: &[u32],
    stride: usize,
    x0: usize,
    y0: usize,
    rw: usize,
    rh: usize,
) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for y in 0..rh {
        let row_start = (y0 + y) * stride + x0;
        let row = &buf[row_start..row_start + rw];
        let (pairs, rem) = row.as_chunks::<2>();
        for &[a, b] in pairs {
            let word = u64::from(a) | (u64::from(b) << 32);
            h = (h ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
        if let Some(&last) = rem.first() {
            h = (h ^ u64::from(last)).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
    h ^ (h >> 33)
}

/// 对浮动面板圆角区域执行毛玻璃模糊 + 玻璃着色 (支持静态背板指纹缓存 0 模糊复用; 未命中时 macOS 优先走 `Accelerate/vImageBoxConvolve_ARGB8888` 3 遍 NEON+AMX 硬件近似高斯模糊, 非 macOS 无缝回退 CPU 双遍滑动窗口均值模糊).
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn apply_frosted_backdrop(
    buf: &mut [u32],
    mon_w: u32,
    mon_h: u32,
    rect: PhysicalRect,
    radius: f32,
    blur_radius: i32,
    tint: [u8; 4],
    scratch: &mut OverlayScratch,
) {
    let clamped = rect.clamp_to_bounds(mon_w, mon_h);
    if clamped.w < 2 || clamped.h < 2 {
        return;
    }
    scratch.record_overlay_rect(clamped);
    let rw = clamped.w as usize;
    let rh = clamped.h as usize;
    let x0 = clamped.x as usize;
    let y0 = clamped.y as usize;
    let stride = mon_w as usize;
    if scratch.live_alpha_mode {
        // 实时透视模式下缓冲中无底层视频像素, 跳过无意义模糊直接绘制抗锯齿高对比度半透明圆角背板
        let rad = radius.min(rw as f32 * 0.5).min(rh as f32 * 0.5);
        let ta = u32::from(tint[3].max(216));
        let sr_pm = div255(u32::from(tint[0]) * ta);
        let sg_pm = div255(u32::from(tint[1]) * ta);
        let sb_pm = div255(u32::from(tint[2]) * ta);
        let rw_f = rw as f32;
        let rh_f = rh as f32;
        for ry in 0..rh {
            let dst_row = &mut buf[(y0 + ry) * stride + x0..(y0 + ry) * stride + x0 + rw];
            let fy = ry as f32 + 0.5;
            let dy = if fy < rad {
                rad - fy
            } else if fy > rh_f - rad {
                fy - (rh_f - rad)
            } else {
                0.0
            };
            if dy == 0.0 || rad <= 0.5 {
                for dst in dst_row.iter_mut() {
                    *dst = blend_pixel_premul_alpha(*dst, ta, sr_pm, sg_pm, sb_pm);
                }
            } else {
                let dy2 = dy * dy;
                for (rx, dst) in dst_row.iter_mut().enumerate() {
                    let fx = rx as f32 + 0.5;
                    let dx = if fx < rad {
                        rad - fx
                    } else if fx > rw_f - rad {
                        fx - (rw_f - rad)
                    } else {
                        0.0
                    };
                    if dx == 0.0 {
                        *dst = blend_pixel_premul_alpha(*dst, ta, sr_pm, sg_pm, sb_pm);
                        continue;
                    }
                    let dist = (dx * dx + dy2).sqrt() - rad;
                    if dist <= -0.5 {
                        *dst = blend_pixel_premul_alpha(*dst, ta, sr_pm, sg_pm, sb_pm);
                    } else if dist < 0.5 {
                        let cov = ((0.5 - dist).clamp(0.0, 1.0) * 255.0).round() as u32;
                        let ea = div255(ta * cov);
                        let er = div255(sr_pm * cov);
                        let eg = div255(sg_pm * cov);
                        let eb = div255(sb_pm * cov);
                        *dst = blend_pixel_premul_alpha(*dst, ea, er, eg, eb);
                    }
                }
            }
        }
        return;
    }
    let need = rw * rh;
    let r = blur_radius.clamp(1, 16) as usize;

    let bg_fingerprint = fingerprint_frosted_bg(buf, stride, x0, y0, rw, rh);
    let cache_key = FrostedCacheKey {
        cache_ptr: scratch.active_cache_ptr,
        rect: clamped,
        rad_bits: radius.to_bits(),
        blur_radius: r as i32,
        tint,
        bg_fingerprint,
    };
    if let Some(cached) = scratch.frosted_cache.lookup(cache_key)
        && cached.len() == need
    {
        for ry in 0..rh {
            let dst_row = &mut buf[(y0 + ry) * stride + x0..(y0 + ry) * stride + x0 + rw];
            dst_row.copy_from_slice(&cached[ry * rw..(ry + 1) * rw]);
        }
        return;
    }

    let rad = radius.min(rw as f32 * 0.5).min(rh as f32 * 0.5);
    let ta = u32::from(tint[3]);
    let inv = 255 - ta;
    let tr = u32::from(tint[0]) * ta;
    let tg = u32::from(tint[1]) * ta;
    let tb = u32::from(tint[2]) * ta;
    let rw_f = rw as f32;
    let rh_f = rh as f32;

    // 优先尝试硬件加速 `vImage` 模糊 (macOS NEON+AMX; 非 macOS 返回 false 回退下方 CPU 滑动窗口路径)
    let rgba_need = need * 4;
    scratch.blur_rgba.ensure_len(rgba_need);
    let rgba = &mut scratch.blur_rgba.as_mut_slice()[..rgba_need];
    for ry in 0..rh {
        let src_row = &buf[(y0 + ry) * stride + x0..(y0 + ry) * stride + x0 + rw];
        let dst_row = &mut rgba[ry * rw * 4..(ry + 1) * rw * 4];
        for (px, dst) in src_row
            .iter()
            .zip(dst_row.as_chunks_mut::<4>().0.iter_mut())
        {
            dst[0] = ((px >> 16) & 0xff) as u8;
            dst[1] = ((px >> 8) & 0xff) as u8;
            dst[2] = (px & 0xff) as u8;
            dst[3] = 255;
        }
    }
    if crate::pal::box_blur_rgba_in_place(rgba, clamped.w, clamped.h, r as u32) {
        for ry in 0..rh {
            let src_row = &rgba[ry * rw * 4..(ry + 1) * rw * 4];
            let dst_row = &mut buf[(y0 + ry) * stride + x0..(y0 + ry) * stride + x0 + rw];
            let fy = ry as f32 + 0.5;
            let dy = if fy < rad {
                rad - fy
            } else if fy > rh_f - rad {
                fy - (rh_f - rad)
            } else {
                0.0
            };
            if dy == 0.0 || rad <= 0.5 {
                for (dst, src) in dst_row.iter_mut().zip(src_row.as_chunks::<4>().0.iter()) {
                    let nr = (u32::from(src[0]) * inv + tr) >> 8;
                    let ng = (u32::from(src[1]) * inv + tg) >> 8;
                    let nb = (u32::from(src[2]) * inv + tb) >> 8;
                    *dst = 0xFF00_0000 | (nr << 16) | (ng << 8) | nb;
                }
            } else {
                let dy2 = dy * dy;
                for (rx, (dst, src)) in dst_row
                    .iter_mut()
                    .zip(src_row.as_chunks::<4>().0.iter())
                    .enumerate()
                {
                    let fx = rx as f32 + 0.5;
                    let dx = if fx < rad {
                        rad - fx
                    } else if fx > rw_f - rad {
                        fx - (rw_f - rad)
                    } else {
                        0.0
                    };
                    if dx == 0.0 {
                        let nr = (u32::from(src[0]) * inv + tr) >> 8;
                        let ng = (u32::from(src[1]) * inv + tg) >> 8;
                        let nb = (u32::from(src[2]) * inv + tb) >> 8;
                        *dst = 0xFF00_0000 | (nr << 16) | (ng << 8) | nb;
                        continue;
                    }
                    let dist = (dx * dx + dy2).sqrt() - rad;
                    if dist <= -0.5 {
                        let nr = (u32::from(src[0]) * inv + tr) >> 8;
                        let ng = (u32::from(src[1]) * inv + tg) >> 8;
                        let nb = (u32::from(src[2]) * inv + tb) >> 8;
                        *dst = 0xFF00_0000 | (nr << 16) | (ng << 8) | nb;
                    } else if dist < 0.5 {
                        let cov = ((0.5 - dist).clamp(0.0, 1.0) * 256.0).round() as u32;
                        let icov = 256 - cov;
                        let nr = (u32::from(src[0]) * inv + tr) >> 8;
                        let ng = (u32::from(src[1]) * inv + tg) >> 8;
                        let nb = (u32::from(src[2]) * inv + tb) >> 8;
                        let bg = *dst;
                        let fr = (nr * cov + ((bg >> 16) & 0xff) * icov) >> 8;
                        let fg = (ng * cov + ((bg >> 8) & 0xff) * icov) >> 8;
                        let fb = (nb * cov + (bg & 0xff) * icov) >> 8;
                        *dst = 0xFF00_0000 | (fr << 16) | (fg << 8) | fb;
                    }
                }
            }
        }
        if need <= 524_288 {
            let mut snapshot = ScratchU32::default();
            snapshot.ensure_len(need);
            let dst = &mut snapshot.as_mut_slice()[..need];
            for ry in 0..rh {
                let src_row = &buf[(y0 + ry) * stride + x0..(y0 + ry) * stride + x0 + rw];
                dst[ry * rw..(ry + 1) * rw].copy_from_slice(src_row);
            }
            scratch.frosted_cache.insert(cache_key, snapshot, need);
        }
        return;
    }

    scratch.blur_temp.ensure_len(need);
    let temp = &mut scratch.blur_temp.as_mut_slice()[..need];

    let mut recips = [0_u64; 34];
    for (c, slot) in recips.iter_mut().enumerate().skip(1) {
        *slot = (1_u64 << 32).div_ceil(c as u64);
    }
    let div = |sum: u32, c: usize| -> u32 { ((u64::from(sum) * recips[c.min(33)]) >> 32) as u32 };
    let full_span = 2 * r + 1;
    for ry in 0..rh {
        let row_start = (y0 + ry) * stride + x0;
        let row = &buf[row_start..row_start + rw];
        let out_row = &mut temp[ry * rw..(ry + 1) * rw];
        let init_hi = r.min(rw - 1);
        let (mut sr, mut sg, mut sb) = (0_u32, 0_u32, 0_u32);
        for &px in &row[..=init_hi] {
            sr += (px >> 16) & 0xff;
            sg += (px >> 8) & 0xff;
            sb += px & 0xff;
        }
        let left_end = r.min(rw - 1);
        for rx in 0..=left_end {
            if rx > 0 && rx + r < rw {
                let enter = row[rx + r];
                sr += (enter >> 16) & 0xff;
                sg += (enter >> 8) & 0xff;
                sb += enter & 0xff;
            }
            let x_hi = (rx + r).min(rw - 1);
            let c = x_hi + 1;
            out_row[rx] = (div(sr, c) << 16) | (div(sg, c) << 8) | div(sb, c);
        }
        let right_start = rw.saturating_sub(r);
        if left_end + 1 < right_start {
            for rx in (left_end + 1)..right_start {
                let leave = row[rx - r - 1];
                let enter = row[rx + r];
                sr = sr - ((leave >> 16) & 0xff) + ((enter >> 16) & 0xff);
                sg = sg - ((leave >> 8) & 0xff) + ((enter >> 8) & 0xff);
                sb = sb - (leave & 0xff) + (enter & 0xff);
                out_row[rx] =
                    (div(sr, full_span) << 16) | (div(sg, full_span) << 8) | div(sb, full_span);
            }
        }
        for rx in (left_end + 1).max(right_start)..rw {
            if rx > r {
                let leave = row[rx - r - 1];
                sr -= (leave >> 16) & 0xff;
                sg -= (leave >> 8) & 0xff;
                sb -= leave & 0xff;
            }
            if rx + r < rw {
                let enter = row[rx + r];
                sr += (enter >> 16) & 0xff;
                sg += (enter >> 8) & 0xff;
                sb += enter & 0xff;
            }
            let x_lo = rx.saturating_sub(r);
            let x_hi = (rx + r).min(rw - 1);
            let c = x_hi - x_lo + 1;
            out_row[rx] = (div(sr, c) << 16) | (div(sg, c) << 8) | div(sb, c);
        }
    }

    if scratch.blur_col_sums.len() < rw {
        scratch.blur_col_sums.resize(rw, [0; 3]);
    }
    let col_sums = &mut scratch.blur_col_sums[..rw];
    col_sums.fill([0; 3]);
    let init_hi = r.min(rh - 1);
    for sy in 0..=init_hi {
        let row = &temp[sy * rw..(sy + 1) * rw];
        for (sum, &px) in col_sums.iter_mut().zip(row.iter()) {
            sum[0] += (px >> 16) & 0xff;
            sum[1] += (px >> 8) & 0xff;
            sum[2] += px & 0xff;
        }
    }

    for ry in 0..rh {
        if ry > r {
            let leave_row = &temp[(ry - r - 1) * rw..(ry - r) * rw];
            for (sum, &px) in col_sums.iter_mut().zip(leave_row.iter()) {
                sum[0] -= (px >> 16) & 0xff;
                sum[1] -= (px >> 8) & 0xff;
                sum[2] -= px & 0xff;
            }
        }
        if ry > 0 && ry + r < rh {
            let enter_row = &temp[(ry + r) * rw..(ry + r + 1) * rw];
            for (sum, &px) in col_sums.iter_mut().zip(enter_row.iter()) {
                sum[0] += (px >> 16) & 0xff;
                sum[1] += (px >> 8) & 0xff;
                sum[2] += px & 0xff;
            }
        }
        let y_lo = ry.saturating_sub(r);
        let y_hi = (ry + r).min(rh - 1);
        let vc = y_hi - y_lo + 1;
        let dst_row = &mut buf[(y0 + ry) * stride + x0..(y0 + ry) * stride + x0 + rw];

        let fy = ry as f32 + 0.5;
        let dy = if fy < rad {
            rad - fy
        } else if fy > rh_f - rad {
            fy - (rh_f - rad)
        } else {
            0.0
        };
        if dy == 0.0 || rad <= 0.5 {
            for (dst, sum) in dst_row.iter_mut().zip(col_sums.iter()) {
                let nr = (div(sum[0], vc) * inv + tr) >> 8;
                let ng = (div(sum[1], vc) * inv + tg) >> 8;
                let nb = (div(sum[2], vc) * inv + tb) >> 8;
                *dst = 0xFF00_0000 | (nr << 16) | (ng << 8) | nb;
            }
        } else {
            let dy2 = dy * dy;
            for (rx, (dst, sum)) in dst_row.iter_mut().zip(col_sums.iter()).enumerate() {
                let fx = rx as f32 + 0.5;
                let dx = if fx < rad {
                    rad - fx
                } else if fx > rw_f - rad {
                    fx - (rw_f - rad)
                } else {
                    0.0
                };
                if dx == 0.0 {
                    let nr = (div(sum[0], vc) * inv + tr) >> 8;
                    let ng = (div(sum[1], vc) * inv + tg) >> 8;
                    let nb = (div(sum[2], vc) * inv + tb) >> 8;
                    *dst = 0xFF00_0000 | (nr << 16) | (ng << 8) | nb;
                    continue;
                }
                let dist = (dx * dx + dy2).sqrt() - rad;
                if dist <= -0.5 {
                    let nr = (div(sum[0], vc) * inv + tr) >> 8;
                    let ng = (div(sum[1], vc) * inv + tg) >> 8;
                    let nb = (div(sum[2], vc) * inv + tb) >> 8;
                    *dst = 0xFF00_0000 | (nr << 16) | (ng << 8) | nb;
                } else if dist < 0.5 {
                    let cov = ((0.5 - dist).clamp(0.0, 1.0) * 256.0).round() as u32;
                    let icov = 256 - cov;
                    let nr = (div(sum[0], vc) * inv + tr) >> 8;
                    let ng = (div(sum[1], vc) * inv + tg) >> 8;
                    let nb = (div(sum[2], vc) * inv + tb) >> 8;
                    let bg = *dst;
                    let fr = (nr * cov + ((bg >> 16) & 0xff) * icov) >> 8;
                    let fg = (ng * cov + ((bg >> 8) & 0xff) * icov) >> 8;
                    let fb = (nb * cov + (bg & 0xff) * icov) >> 8;
                    *dst = 0xFF00_0000 | (fr << 16) | (fg << 8) | fb;
                }
            }
        }
    }
    if need <= 524_288 {
        let mut snapshot = ScratchU32::default();
        snapshot.ensure_len(need);
        let dst = &mut snapshot.as_mut_slice()[..need];
        for ry in 0..rh {
            let src_row = &buf[(y0 + ry) * stride + x0..(y0 + ry) * stride + x0 + rw];
            dst[ry * rw..(ry + 1) * rw].copy_from_slice(src_row);
        }
        scratch.frosted_cache.insert(cache_key, snapshot, need);
    }
}

pub(super) fn apply_mosaic_to_argb(
    buf: &mut [u32],
    orig_argb: &[u32],
    mon_w: u32,
    mon_h: u32,
    sel: PhysicalRect,
    prim: &DrawPrimitive,
) {
    match prim {
        DrawPrimitive::PixelateRect {
            x,
            y,
            w,
            h,
            block_px,
        } => {
            let block = (*block_px).max(4) as i32;
            let x1 = (sel.x + x.floor() as i32).max(sel.x);
            let y1 = (sel.y + y.floor() as i32).max(sel.y);
            let x2 = (sel.x + (x + w).ceil() as i32).min(sel.x + i32::try_from(sel.w).unwrap_or(0));
            let y2 = (sel.y + (y + h).ceil() as i32).min(sel.y + i32::try_from(sel.h).unwrap_or(0));
            pixelate_grid_argb(
                buf, orig_argb, mon_w, mon_h, sel, x1, y1, x2, y2, block, None,
            );
        }
        DrawPrimitive::PixelateStroke {
            points,
            radius_px,
            block_px,
        } => {
            if points.is_empty() {
                return;
            }
            let block = (*block_px).max(4) as i32;
            let r = radius_px.max(4.0);
            let (mut min_x, mut min_y, mut max_x, mut max_y) =
                (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for p in points {
                min_x = min_x.min(p.x - r);
                min_y = min_y.min(p.y - r);
                max_x = max_x.max(p.x + r);
                max_y = max_y.max(p.y + r);
            }
            let x1 = (sel.x + min_x.floor() as i32).max(sel.x);
            let y1 = (sel.y + min_y.floor() as i32).max(sel.y);
            let x2 = (sel.x + max_x.ceil() as i32).min(sel.x + i32::try_from(sel.w).unwrap_or(0));
            let y2 = (sel.y + max_y.ceil() as i32).min(sel.y + i32::try_from(sel.h).unwrap_or(0));
            pixelate_grid_argb(
                buf,
                orig_argb,
                mon_w,
                mon_h,
                sel,
                x1,
                y1,
                x2,
                y2,
                block,
                Some((points.as_slice(), r * r)),
            );
        }
        DrawPrimitive::Arrow { .. }
        | DrawPrimitive::ShapeAnnotate { .. }
        | DrawPrimitive::MarkerStroke { .. }
        | DrawPrimitive::StepCounter { .. }
        | DrawPrimitive::TextSticker { .. }
        | DrawPrimitive::CalloutSticker { .. }
        | DrawPrimitive::EmojiSticker { .. }
        | DrawPrimitive::MagnifierLoupe { .. }
        | DrawPrimitive::SpotlightHighlight { .. } => {}
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn pixelate_grid_argb(
    buf: &mut [u32],
    orig_argb: &[u32],
    mon_w: u32,
    mon_h: u32,
    sel: PhysicalRect,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    block: i32,
    stroke: Option<(&[CanvasLocalPt], f32)>,
) {
    if x2 <= x1 || y2 <= y1 || block <= 0 {
        return;
    }
    let mw = i32::try_from(mon_w).unwrap_or(0);
    let mh = i32::try_from(mon_h).unwrap_or(0);
    let stride = mon_w as usize;
    let bx_start = ((x1 - sel.x) / block) * block + sel.x;
    let by_start = ((y1 - sel.y) / block) * block + sel.y;

    let paint_cell = |buf: &mut [u32], bx: i32, by: i32| {
        let cx = (bx + block / 2).clamp(0, mw.saturating_sub(1));
        let cy = (by + block / 2).clamp(0, mh.saturating_sub(1));
        let sample_idx = (cy as usize) * stride + (cx as usize);
        if sample_idx >= orig_argb.len() {
            return;
        }
        let color = orig_argb[sample_idx];
        let px_x1 = bx.max(x1).max(0) as usize;
        let px_x2 = (bx + block).min(x2).min(mw) as usize;
        let px_y1 = by.max(y1).max(0);
        let px_y2 = (by + block).min(y2).min(mh);
        if px_x2 > px_x1 {
            for py in px_y1..px_y2 {
                let row_off = (py as usize) * stride;
                if row_off + px_x2 <= buf.len() {
                    buf[row_off + px_x1..row_off + px_x2].fill(color);
                }
            }
        }
    };

    if let Some((pts, r_sq)) = stroke {
        // 反向笔刷打点位图 (`O(P * (r/block)^2)` 替代 `O(BBoxBlocks * P)`, 4K 长笔划提速 100x–1000x)
        let cols = usize::try_from((x2 - bx_start + block - 1) / block).unwrap_or(0);
        let rows = usize::try_from((y2 - by_start + block - 1) / block).unwrap_or(0);
        let total_cells = cols.saturating_mul(rows);
        if total_cells == 0 {
            return;
        }
        let mut bits = vec![0_u64; total_cells.div_ceil(64)];
        let radius = r_sq.sqrt();
        let inv_block = 1.0 / (block as f32);
        let half_b = (block / 2) as f32;
        let rel_x0 = (bx_start - sel.x) as f32;
        let rel_y0 = (by_start - sel.y) as f32;
        let max_col = (cols - 1) as isize;
        let max_row = (rows - 1) as isize;

        for p in pts {
            let c0 = (((p.x - radius - rel_x0 - half_b) * inv_block).floor() as isize)
                .clamp(0, max_col) as usize;
            let c1 = (((p.x + radius - rel_x0 - half_b) * inv_block).ceil() as isize)
                .clamp(0, max_col) as usize;
            let r0 = (((p.y - radius - rel_y0 - half_b) * inv_block).floor() as isize)
                .clamp(0, max_row) as usize;
            let r1 = (((p.y + radius - rel_y0 - half_b) * inv_block).ceil() as isize)
                .clamp(0, max_row) as usize;
            for r in r0..=r1 {
                let ly = rel_y0 + (r as f32) * (block as f32) + half_b;
                let dy = ly - p.y;
                let dy_sq = dy * dy;
                if dy_sq > r_sq {
                    continue;
                }
                let row_base = r * cols;
                for c in c0..=c1 {
                    let lx = rel_x0 + (c as f32) * (block as f32) + half_b;
                    let dx = lx - p.x;
                    if dx * dx + dy_sq <= r_sq {
                        let bit_idx = row_base + c;
                        bits[bit_idx >> 6] |= 1_u64 << (bit_idx & 63);
                    }
                }
            }
        }

        for (w_idx, mut word) in bits.into_iter().enumerate() {
            let base = w_idx << 6;
            while word != 0 {
                let tz = word.trailing_zeros() as usize;
                let cell = base + tz;
                let r = cell / cols;
                let c = cell % cols;
                paint_cell(
                    buf,
                    bx_start + (c as i32) * block,
                    by_start + (r as i32) * block,
                );
                word &= word - 1;
            }
        }
        return;
    }

    let mut by = by_start;
    while by < y2 {
        let mut bx = bx_start;
        while bx < x2 {
            paint_cell(buf, bx, by);
            bx += block;
        }
        by += block;
    }
}

pub(super) struct MosaicRegionParams<'a> {
    pub(super) x1: i32,
    pub(super) y1: i32,
    pub(super) x2: i32,
    pub(super) y2: i32,
    pub(super) block: i32,
    pub(super) stroke: Option<(&'a [CanvasLocalPt], f32)>,
}

pub(super) fn apply_mosaic_to_crop_rgba(
    out_rgba: &mut [u8],
    orig_crop: &[u8],
    w: u32,
    h: u32,
    prim: &DrawPrimitive,
    row_pts: &mut Vec<CanvasLocalPt>,
) {
    let wi = i32::try_from(w).unwrap_or(0);
    let hi = i32::try_from(h).unwrap_or(0);
    let params = match prim {
        DrawPrimitive::PixelateRect {
            x,
            y,
            w: rw,
            h: rh,
            block_px,
        } => MosaicRegionParams {
            x1: (x.floor() as i32).clamp(0, wi),
            y1: (y.floor() as i32).clamp(0, hi),
            x2: ((x + rw).ceil() as i32).clamp(0, wi),
            y2: ((y + rh).ceil() as i32).clamp(0, hi),
            block: (*block_px).clamp(4, 256) as i32,
            stroke: None,
        },
        DrawPrimitive::PixelateStroke {
            points,
            radius_px,
            block_px,
        } => {
            if points.is_empty() {
                return;
            }
            let r = radius_px.max(4.0);
            let (mut min_x, mut min_y, mut max_x, mut max_y) =
                (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for p in points {
                min_x = min_x.min(p.x - r);
                min_y = min_y.min(p.y - r);
                max_x = max_x.max(p.x + r);
                max_y = max_y.max(p.y + r);
            }
            MosaicRegionParams {
                x1: (min_x.floor() as i32).clamp(0, wi),
                y1: (min_y.floor() as i32).clamp(0, hi),
                x2: (max_x.ceil() as i32).clamp(0, wi),
                y2: (max_y.ceil() as i32).clamp(0, hi),
                block: (*block_px).clamp(4, 256) as i32,
                stroke: Some((points.as_slice(), r)),
            }
        }
        DrawPrimitive::Arrow { .. }
        | DrawPrimitive::ShapeAnnotate { .. }
        | DrawPrimitive::MarkerStroke { .. }
        | DrawPrimitive::StepCounter { .. }
        | DrawPrimitive::TextSticker { .. }
        | DrawPrimitive::CalloutSticker { .. }
        | DrawPrimitive::EmojiSticker { .. }
        | DrawPrimitive::MagnifierLoupe { .. }
        | DrawPrimitive::SpotlightHighlight { .. } => return,
    };

    let (x1, y1, x2, y2, block, stroke) = (
        params.x1,
        params.y1,
        params.x2,
        params.y2,
        params.block,
        params.stroke,
    );

    let stride_bytes = (w as usize) * 4;
    let bx_start = (x1 / block) * block;
    let by_start = (y1 / block) * block;
    let mut by = by_start;
    while by < y2 {
        let px_y1 = by.max(y1) as usize;
        let px_y2 = (by + block).min(y2) as usize;
        if px_y2 > px_y1 {
            let cy = (by + block / 2).clamp(0, hi.saturating_sub(1)) as f32;
            let row_band_r_sq = if let Some((pts, r)) = stroke {
                row_pts.clear();
                for &p in pts {
                    if (cy - p.y).abs() <= r {
                        row_pts.push(p);
                    }
                }
                if row_pts.is_empty() {
                    by += block;
                    continue;
                }
                Some(r * r)
            } else {
                None
            };
            let mut bx = bx_start;
            while bx < x2 {
                let px_x1 = bx.max(x1) as usize;
                let px_x2 = (bx + block).min(x2) as usize;
                if px_x2 > px_x1 {
                    let cx = (bx + block / 2).clamp(0, wi.saturating_sub(1)) as f32;
                    let active = match row_band_r_sq {
                        None => true,
                        Some(r_sq) => row_pts.iter().any(|p| {
                            let dx = cx - p.x;
                            let dy = cy - p.y;
                            dx * dx + dy * dy <= r_sq
                        }),
                    };
                    if active {
                        let span = (px_x2 - px_x1) as u32;
                        let cnt = ((px_y2 - px_y1) as u32) * span;
                        let (mut sr, mut sg, mut sb) = (0_u32, 0_u32, 0_u32);
                        let row_b1 = px_x1 * 4;
                        let row_b2 = px_x2 * 4;
                        for py in px_y1..px_y2 {
                            let row_slice =
                                &orig_crop[py * stride_bytes + row_b1..py * stride_bytes + row_b2];
                            for px in row_slice.as_chunks::<4>().0 {
                                sr += u32::from(px[0]);
                                sg += u32::from(px[1]);
                                sb += u32::from(px[2]);
                            }
                        }
                        if let (Some(ar), Some(ag), Some(ab)) = (
                            sr.checked_div(cnt),
                            sg.checked_div(cnt),
                            sb.checked_div(cnt),
                        ) {
                            let (ar, ag, ab) = (ar as u8, ag as u8, ab as u8);
                            for py in px_y1..px_y2 {
                                let dst_slice = &mut out_rgba
                                    [py * stride_bytes + row_b1..py * stride_bytes + row_b2];
                                for px in dst_slice.as_chunks_mut::<4>().0 {
                                    px[0] = ar;
                                    px[1] = ag;
                                    px[2] = ab;
                                }
                            }
                        }
                    }
                }
                bx += block;
            }
        }
        by += block;
    }
}

/// 实时绘制马赛克选区边框提示: 无论底图多黑/多白, 一眼看清正在覆盖的准确范围.
pub(super) fn draw_mosaic_live_preview_outline(
    pm: &mut PixmapMut<'_>,
    sel: PhysicalRect,
    prim: &DrawPrimitive,
    scale: f32,
    theme: &PlatformTheme,
) {
    let DrawPrimitive::PixelateRect { x, y, w, h, .. } = prim else {
        return;
    };
    if *w < 4.0 || *h < 4.0 {
        return;
    }
    let rx = sel.x as f32 + *x;
    let ry = sel.y as f32 + *y;
    let Some(rect) = tiny_skia::Rect::from_xywh(rx, ry, *w, *h) else {
        return;
    };
    let path = PathBuilder::from_rect(rect);

    let dash = StrokeDash::new(vec![6.0 * scale, 4.0 * scale], 0.0);
    for (color, width) in [
        ([0, 0, 0, 175], 2.2 * scale),
        ([255, 255, 255, 240], 1.3 * scale),
    ] {
        let stroke = Stroke {
            width,
            dash: dash.clone(),
            ..Stroke::default()
        };
        stroke_solid_path(pm, &path, color, &stroke);
    }

    // 四个高亮角标 + 实时像素尺寸小标签
    let tick = (7.0 * scale).min(*w * 0.35).min(*h * 0.35);
    let corner_color = [theme.accent[0], theme.accent[1], theme.accent[2], 255];
    let corner_stroke = Stroke {
        width: 2.0 * scale,
        line_cap: tiny_skia::LineCap::Square,
        ..Stroke::default()
    };
    let mut pb = PathBuilder::new();
    pb.move_to(rx, ry + tick);
    pb.line_to(rx, ry);
    pb.line_to(rx + tick, ry);
    pb.move_to(rx + *w - tick, ry);
    pb.line_to(rx + *w, ry);
    pb.line_to(rx + *w, ry + tick);
    pb.move_to(rx, ry + *h - tick);
    pb.line_to(rx, ry + *h);
    pb.line_to(rx + tick, ry + *h);
    pb.move_to(rx + *w - tick, ry + *h);
    pb.line_to(rx + *w, ry + *h);
    pb.line_to(rx + *w, ry + *h - tick);
    if let Some(cp) = pb.finish() {
        stroke_solid_path(pm, &cp, corner_color, &corner_stroke);
    }

    let dim_txt = format!("{} × {}", w.round() as u32, h.round() as u32);
    let font_px = 10.0 * scale;
    let (tw, _) = TextEngine::global().measure(&dim_txt, font_px, true);
    let px = 6.0 * scale;
    let py = 3.0 * scale;
    let tag_r = PhysicalRect {
        x: rx.round() as i32,
        y: (ry - font_px * 1.2 - py * 2.0 - 4.0 * scale).round() as i32,
        w: (tw + px * 2.0).ceil() as u32,
        h: (font_px * 1.2 + py * 2.0).ceil() as u32,
    };
    if tag_r.y >= sel.y {
        fill_rounded_rect(pm, tag_r, 4.0 * scale, [16, 16, 20, 210]);
        TextEngine::global().draw(
            pm,
            &dim_txt,
            tag_r.x as f32 + px,
            tag_r.y as f32 + py,
            font_px,
            [245, 245, 247, 255],
            true,
        );
    }
}

pub(super) fn draw_highlight_live_preview_outline(
    pm: &mut PixmapMut<'_>,
    sel: PhysicalRect,
    prim: &DrawPrimitive,
    scale: f32,
) {
    let DrawPrimitive::SpotlightHighlight {
        x,
        y,
        w,
        h,
        corner_radius_px,
        ..
    } = prim
    else {
        return;
    };
    if *w < 4.0 || *h < 4.0 {
        return;
    }
    let rx = sel.x as f32 + *x;
    let ry = sel.y as f32 + *y;
    let path = if *corner_radius_px > 0.5 {
        rounded_rect_path(rx, ry, *w, *h, *corner_radius_px)
    } else {
        tiny_skia::Rect::from_xywh(rx, ry, *w, *h).map(PathBuilder::from_rect)
    };
    let Some(path) = path else {
        return;
    };
    let dash = StrokeDash::new(vec![5.0 * scale, 4.0 * scale], 0.0);
    for (color, width) in [
        ([0, 0, 0, 175], 2.0 * scale),
        ([255, 255, 255, 240], 1.15 * scale),
    ] {
        let stroke = Stroke {
            width,
            dash: dash.clone(),
            ..Stroke::default()
        };
        stroke_solid_path(pm, &path, color, &stroke);
    }
}
