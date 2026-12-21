use std::f32::consts::{FRAC_PI_2, TAU};

use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, PixmapMut, Stroke, Transform,
};

use crate::coords::CanvasLocalPt;
use crate::plugin::{AnnotateShapeKind, ArrowStyle, StickerKind};
use crate::text::TextEngine;

#[inline]
fn anchor_seed(x: f32, y: f32) -> u64 {
    let xi = i64::from((x * 0.25).round() as i32);
    let yi = i64::from((y * 0.25).round() as i32);
    ((xi.wrapping_mul(73_856_093) ^ yi.wrapping_mul(19_349_663)) as u64) ^ 0x517c_c1b7_2722_0a95
}

#[inline]
fn mix_unit(bits: u64) -> f32 {
    let mut z = bits.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^= z >> 31;
    let norm = ((z >> 40) as f32) / ((1_u64 << 24) as f32);
    norm * 2.0 - 1.0
}

#[inline]
fn solid_paint(color: [u8; 4]) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(color[0], color[1], color[2], color[3]));
    paint.anti_alias = true;
    paint
}

fn fill_solid(pm: &mut PixmapMut<'_>, path: &Path, color: [u8; 4]) {
    let paint = solid_paint(color);
    pm.fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
}

fn stroke_solid(pm: &mut PixmapMut<'_>, path: &Path, color: [u8; 4], stroke: &Stroke) {
    let paint = solid_paint(color);
    pm.stroke_path(path, &paint, stroke, Transform::identity(), None);
}

/// 统一模切贴纸描边 + 柔暗抬升阴影外框渲染 (保证深色/黑色墨迹在暗底上同样锋利清晰).
fn draw_sticker_closed_path(
    pm: &mut PixmapMut<'_>,
    path: &Path,
    shadow_path: Option<&Path>,
    color: [u8; 4],
    rim_w: f32,
) {
    let outline_w = rim_w * 2.0;
    if let Some(sp) = shadow_path {
        let wide = Stroke {
            width: outline_w + (rim_w * 0.95).max(2.0),
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        stroke_solid(pm, sp, [0, 0, 0, 36], &wide);
        let tight = Stroke {
            width: outline_w + 1.0,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        stroke_solid(pm, sp, [0, 0, 0, 58], &tight);
        fill_solid(pm, sp, [0, 0, 0, 58]);
    }
    let sticker_stroke = Stroke {
        width: outline_w,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    stroke_solid(pm, path, [255, 255, 255, 252], &sticker_stroke);
    fill_solid(pm, path, color);
}

fn draw_sticker_stroked_path(
    pm: &mut PixmapMut<'_>,
    path: &Path,
    shadow_path: Option<&Path>,
    color: [u8; 4],
    stroke_px: f32,
) {
    let rim = (stroke_px * 0.42).clamp(2.2, 5.2);
    if let Some(sp) = shadow_path {
        let s_wide = Stroke {
            width: stroke_px + rim * 2.0 + 2.4,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        stroke_solid(pm, sp, [0, 0, 0, 38], &s_wide);
        let s_tight = Stroke {
            width: stroke_px + rim * 2.0 + 0.8,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        stroke_solid(pm, sp, [0, 0, 0, 56], &s_tight);
    }
    let white_stroke = Stroke {
        width: stroke_px + rim * 2.0,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    stroke_solid(pm, path, [255, 255, 255, 252], &white_stroke);
    let core_stroke = Stroke {
        width: stroke_px,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    stroke_solid(pm, path, color, &core_stroke);
}

/// 手绘贴纸风箭头 / 双向箭头 / 有机直线.
#[allow(clippy::too_many_arguments)]
pub fn draw_sketch_arrow(
    pm: &mut PixmapMut<'_>,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    color: [u8; 4],
    stroke_px: f32,
    style: ArrowStyle,
) {
    let seed = anchor_seed(x1, y1);
    let rim = (stroke_px * 0.42).clamp(2.4, 5.4);
    let shadow_dy = (stroke_px * 0.28).clamp(2.0, 4.8);

    match style {
        ArrowStyle::Line => {
            let line_w = (stroke_px * 1.12).clamp(2.4, 24.0);
            let Some(path) = build_sketch_line_path(x1, y1, x2, y2, seed) else {
                return;
            };
            let shadow = build_sketch_line_path(x1, y1 + shadow_dy, x2, y2 + shadow_dy, seed);
            draw_sticker_stroked_path(pm, &path, shadow.as_ref(), color, line_w);
        }
        ArrowStyle::Single => {
            let Some(path) = build_sketch_single_arrow(x1, y1, x2, y2, stroke_px, seed) else {
                return;
            };
            let shadow =
                build_sketch_single_arrow(x1, y1 + shadow_dy, x2, y2 + shadow_dy, stroke_px, seed);
            draw_sticker_closed_path(pm, &path, shadow.as_ref(), color, rim);
        }
        ArrowStyle::Double => {
            let Some(path) = build_sketch_double_arrow(x1, y1, x2, y2, stroke_px, seed) else {
                return;
            };
            let shadow =
                build_sketch_double_arrow(x1, y1 + shadow_dy, x2, y2 + shadow_dy, stroke_px, seed);
            draw_sticker_closed_path(pm, &path, shadow.as_ref(), color, rim);
        }
    }
}

fn build_sketch_line_path(x1: f32, y1: f32, x2: f32, y2: f32, seed: u64) -> Option<Path> {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let len = dx.hypot(dy);
    if len < 3.0 {
        return None;
    }
    let ux = dx / len;
    let uy = dy / len;
    let px = -uy;
    let py = ux;

    let bow = mix_unit(seed ^ 0x101) * (len * 0.022).clamp(0.7, 5.2);
    let wave = mix_unit(seed ^ 0x202) * (len * 0.014).clamp(0.4, 3.2);
    let c1x = x1 + dx * 0.33 + px * (bow + wave);
    let c1y = y1 + dy * 0.33 + py * (bow + wave);
    let c2x = x1 + dx * 0.67 + px * (bow - wave * 0.7);
    let c2y = y1 + dy * 0.67 + py * (bow - wave * 0.7);

    let mut pb = PathBuilder::new();
    pb.move_to(x1, y1);
    pb.cubic_to(c1x, c1y, c2x, c2y, x2, y2);
    pb.finish()
}

fn build_sketch_single_arrow(
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    stroke_px: f32,
    seed: u64,
) -> Option<Path> {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let len = dx.hypot(dy);
    if len < 3.0 {
        return None;
    }
    let ux = dx / len;
    let uy = dy / len;
    let px = -uy;
    let py = ux;

    let bow = mix_unit(seed ^ 0x31) * (len * 0.024).clamp(0.8, 7.0);
    let head_asym = mix_unit(seed ^ 0x77) * 0.05;

    let head_len = (stroke_px * 3.9).clamp(18.0, 58.0).min(len * 0.45);
    let head_half_w = head_len * 0.58;
    let neck_offset = head_len * 0.70;
    let tail_r = (stroke_px * 0.32).clamp(1.2, 5.5);
    let neck_r = (stroke_px * 0.88).clamp(2.4, 16.0).min(head_half_w * 0.58);

    let nx = x2 - ux * neck_offset;
    let ny = y2 - uy * neck_offset;
    let base_x = x2 - ux * head_len;
    let base_y = y2 - uy * head_len;

    let mid_r = (tail_r + neck_r) * 0.54;
    let mx = x1 + (nx - x1) * 0.5;
    let my = y1 + (ny - y1) * 0.5;
    let w1_scale = head_half_w * (1.0 + head_asym);
    let w2_scale = head_half_w * (1.0 - head_asym);
    let wing_pull = ux * (head_len * 0.14);
    let wing_pull_y = uy * (head_len * 0.14);

    let tail_ctrl = tail_r * 1.15;
    let mut pb = PathBuilder::new();
    pb.move_to(x1 + px * tail_r, y1 + py * tail_r);
    pb.quad_to(
        mx + px * (mid_r + bow),
        my + py * (mid_r + bow),
        nx + px * neck_r,
        ny + py * neck_r,
    );
    pb.quad_to(
        base_x + px * w1_scale - wing_pull,
        base_y + py * w1_scale - wing_pull_y,
        base_x + px * w1_scale,
        base_y + py * w1_scale,
    );
    pb.quad_to(
        (base_x + px * w1_scale + x2) * 0.5 - px * (head_half_w * 0.08),
        (base_y + py * w1_scale + y2) * 0.5 - py * (head_half_w * 0.08),
        x2,
        y2,
    );
    pb.quad_to(
        (base_x - px * w2_scale + x2) * 0.5 + px * (head_half_w * 0.08),
        (base_y - py * w2_scale + y2) * 0.5 + py * (head_half_w * 0.08),
        base_x - px * w2_scale,
        base_y - py * w2_scale,
    );
    pb.quad_to(
        base_x - px * w2_scale - wing_pull,
        base_y - py * w2_scale - wing_pull_y,
        nx - px * neck_r,
        ny - py * neck_r,
    );
    pb.quad_to(
        mx - px * (mid_r - bow),
        my - py * (mid_r - bow),
        x1 - px * tail_r,
        y1 - py * tail_r,
    );
    pb.quad_to(
        x1 - ux * tail_ctrl,
        y1 - uy * tail_ctrl,
        x1 + px * tail_r,
        y1 + py * tail_r,
    );
    pb.close();
    pb.finish()
}

fn build_sketch_double_arrow(
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    stroke_px: f32,
    seed: u64,
) -> Option<Path> {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let len = dx.hypot(dy);
    if len < 6.0 {
        return None;
    }
    let ux = dx / len;
    let uy = dy / len;
    let px = -uy;
    let py = ux;

    let bow = mix_unit(seed ^ 0x59) * (len * 0.022).clamp(0.6, 6.0);
    let head_len = (stroke_px * 3.6).clamp(15.0, 52.0).min(len * 0.34);
    let head_half_w = head_len * 0.58;
    let neck_offset = head_len * 0.72;
    let shaft_r = (stroke_px * 0.78).clamp(2.2, 13.0).min(head_half_w * 0.56);

    let n1x = x1 + ux * neck_offset;
    let n1y = y1 + uy * neck_offset;
    let b1x = x1 + ux * head_len;
    let b1y = y1 + uy * head_len;

    let n2x = x2 - ux * neck_offset;
    let n2y = y2 - uy * neck_offset;
    let b2x = x2 - ux * head_len;
    let b2y = y2 - uy * head_len;

    let mx = (x1 + x2) * 0.5;
    let my = (y1 + y2) * 0.5;

    let mut pb = PathBuilder::new();
    pb.move_to(x1, y1);
    pb.line_to(b1x + px * head_half_w, b1y + py * head_half_w);
    pb.line_to(n1x + px * shaft_r, n1y + py * shaft_r);
    pb.quad_to(
        mx + px * (shaft_r + bow),
        my + py * (shaft_r + bow),
        n2x + px * shaft_r,
        n2y + py * shaft_r,
    );
    pb.line_to(b2x + px * head_half_w, b2y + py * head_half_w);
    pb.line_to(x2, y2);
    pb.line_to(b2x - px * head_half_w, b2y - py * head_half_w);
    pb.line_to(n2x - px * shaft_r, n2y - py * shaft_r);
    pb.quad_to(
        mx - px * (shaft_r - bow),
        my - py * (shaft_r - bow),
        n1x - px * shaft_r,
        n1y - py * shaft_r,
    );
    pb.line_to(b1x - px * head_half_w, b1y - py * head_half_w);
    pb.close();
    pb.finish()
}

/// 手绘贴纸风矩形或圆形/椭圆框选标注 (支持镂空描边或实心模切填色).
#[allow(clippy::too_many_arguments)]
pub fn draw_sketch_shape(
    pm: &mut PixmapMut<'_>,
    kind: AnnotateShapeKind,
    filled: bool,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    color: [u8; 4],
    stroke_px: f32,
) {
    if w < 4.0 || h < 4.0 {
        return;
    }
    let seed = anchor_seed(x, y);
    let shadow_dy = (stroke_px * 0.28).clamp(2.0, 4.8);
    let (path, shadow) = match kind {
        AnnotateShapeKind::Rect => (
            build_sketch_rect(x, y, w, h, seed),
            build_sketch_rect(x, y + shadow_dy, w, h, seed),
        ),
        AnnotateShapeKind::Ellipse => (
            build_sketch_ellipse(x, y, w, h, seed),
            build_sketch_ellipse(x, y + shadow_dy, w, h, seed),
        ),
    };
    if let Some(p) = path {
        if filled {
            draw_sticker_closed_path(
                pm,
                &p,
                shadow.as_ref(),
                color,
                (stroke_px * 0.45).clamp(2.2, 5.2),
            );
        } else {
            draw_sticker_stroked_path(pm, &p, shadow.as_ref(), color, stroke_px);
        }
    }
}

fn build_rounded_rect_path(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<Path> {
    if w <= 0.5 || h <= 0.5 {
        return None;
    }
    let r = radius.min(w * 0.5).min(h * 0.5).max(0.0);
    if r <= 0.25 {
        return tiny_skia::Rect::from_xywh(x, y, w, h).map(PathBuilder::from_rect);
    }
    let k = r * 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

/// 荧光半透明马克笔笔迹 (支持苹果 Preview 风格智能贴字圆角高亮条与自由圆头单路径笔触).
pub fn draw_marker_stroke(
    pm: &mut PixmapMut<'_>,
    points: &[CanvasLocalPt],
    color: [u8; 4],
    width_px: f32,
    snapped: bool,
) {
    if points.is_empty() || width_px < 1.0 {
        return;
    }
    if snapped && points.len() == 2 {
        let x1 = points[0].x.min(points[1].x);
        let x2 = points[0].x.max(points[1].x);
        let mid_y = (points[0].y + points[1].y) * 0.5;
        let h = width_px.clamp(6.0, 240.0);
        let w = (x2 - x1).max(6.0);
        let r = (h * 0.20).clamp(2.5, 10.0);
        let ink = [color[0], color[1], color[2], 108];
        if let Some(bar) = build_rounded_rect_path(x1, mid_y - h * 0.5, w, h, r) {
            fill_solid(pm, &bar, ink);
        }
        return;
    }
    let ink = [color[0], color[1], color[2], 112];
    if points.len() == 1 {
        if let Some(dot) = build_circle_path(points[0].x, points[0].y, width_px * 0.5) {
            fill_solid(pm, &dot, ink);
        }
        return;
    }
    let mut pb = PathBuilder::new();
    pb.move_to(points[0].x, points[0].y);
    if points.len() == 2 {
        pb.line_to(points[1].x, points[1].y);
    } else {
        for i in 1..(points.len() - 1) {
            let p = points[i];
            let next = points[i + 1];
            pb.quad_to(p.x, p.y, (p.x + next.x) * 0.5, (p.y + next.y) * 0.5);
        }
        let last = points[points.len() - 1];
        pb.line_to(last.x, last.y);
    }
    if let Some(path) = pb.finish() {
        let stroke = Stroke {
            width: width_px.clamp(4.0, 72.0),
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        stroke_solid(pm, &path, ink, &stroke);
    }
}

/// 模切序号步骤贴纸 (`1`, `2`, `3`...), 带纯白模切外圈、软投影与高对比居中编号.
pub fn draw_step_counter(
    pm: &mut PixmapMut<'_>,
    center: CanvasLocalPt,
    number: u32,
    color: [u8; 4],
    radius_px: f32,
) {
    let r = radius_px.clamp(10.0, 72.0);
    let rim = (r * 0.16).clamp(2.2, 4.8);
    let shadow_dy = (r * 0.12).clamp(2.0, 4.5);
    let Some(circle) = build_circle_path(center.x, center.y, r) else {
        return;
    };
    let shadow = build_circle_path(center.x, center.y + shadow_dy, r);
    draw_sticker_closed_path(pm, &circle, shadow.as_ref(), color, rim);

    let luma =
        0.299 * f32::from(color[0]) + 0.587 * f32::from(color[1]) + 0.114 * f32::from(color[2]);
    let fg = if luma > 180.0 {
        [28, 28, 32, 255]
    } else {
        [255, 255, 255, 255]
    };

    let label = number.to_string();
    let font_px = match label.len() {
        0 | 1 => r * 1.24,
        2 => r * 1.06,
        _ => r * 0.88,
    };
    TextEngine::global()
        .draw_centered_ink(pm, &label, center.x, center.y, font_px, fg, false, true);
}

fn build_sketch_rect(x: f32, y: f32, w: f32, h: f32, seed: u64) -> Option<Path> {
    let rad = (w.min(h) * 0.14).clamp(4.0, 14.0);
    let bow_x = (w * 0.012).clamp(0.6, 2.8);
    let bow_y = (h * 0.012).clamp(0.6, 2.8);
    let j = |salt: u64, amp: f32| mix_unit(seed ^ salt) * amp;

    let mut pb = PathBuilder::new();
    let x0 = x + j(1, 0.9);
    let y0 = y + j(2, 0.9);
    let x1 = x + w + j(3, 0.9);
    let y1 = y + h + j(4, 0.9);

    pb.move_to(x0 + rad, y0);
    // 顶边 (带柔和手绘弧度)
    pb.quad_to((x0 + x1) * 0.5, y0 + j(11, bow_y), x1 - rad, y0);
    pb.quad_to(x1, y0, x1, y0 + rad);
    // 右边
    pb.quad_to(x1 + j(12, bow_x), (y0 + y1) * 0.5, x1, y1 - rad);
    pb.quad_to(x1, y1, x1 - rad, y1);
    // 底边
    pb.quad_to((x0 + x1) * 0.5, y1 + j(13, bow_y), x0 + rad, y1);
    pb.quad_to(x0, y1, x0, y1 - rad);
    // 左边
    pb.quad_to(x0 + j(14, bow_x), (y0 + y1) * 0.5, x0, y0 + rad);
    pb.quad_to(x0, y0, x0 + rad, y0);
    pb.close();
    pb.finish()
}

fn build_sketch_ellipse(x: f32, y: f32, w: f32, h: f32, seed: u64) -> Option<Path> {
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let rx = w * 0.5;
    let ry = h * 0.5;
    if rx < 2.0 || ry < 2.0 {
        return None;
    }

    // 10 段有机采样 + 收笔轻微搭接, 呈现真实手绘椭圆感
    let segs = 10_usize;
    let pts: Vec<(f32, f32)> = (0..=segs)
        .map(|i| {
            let frac = (i as f32) / (segs as f32);
            let angle = frac * TAU + 0.12;
            let wobble = 1.0 + mix_unit(seed ^ ((i as u64) + 50)) * 0.024;
            (
                cx + rx * wobble * angle.cos(),
                cy + ry * wobble * angle.sin(),
            )
        })
        .collect();

    let mut pb = PathBuilder::new();
    let start_mid = ((pts[0].0 + pts[1].0) * 0.5, (pts[0].1 + pts[1].1) * 0.5);
    pb.move_to(start_mid.0, start_mid.1);
    for i in 1..segs {
        let p = pts[i];
        let next = pts[i + 1];
        pb.quad_to(p.0, p.1, (p.0 + next.0) * 0.5, (p.1 + next.1) * 0.5);
    }
    let last = pts[segs];
    pb.quad_to(last.0, last.1, start_mid.0, start_mid.1);
    pb.close();
    pb.finish()
}

/// Skitch 经典徽章贴纸 & 带方向箭头指针模切圈点贴图 (`!` 感叹号 / `?` 问号 / `✓` 对勾 / `✕` 叉 / `★` 星形).
pub fn draw_callout_sticker(
    pm: &mut PixmapMut<'_>,
    center: CanvasLocalPt,
    size_px: f32,
    kind: StickerKind,
    color: [u8; 4],
    pointer_angle: Option<f32>,
) {
    let r = (size_px * 0.5).clamp(14.0, 96.0);
    let tilt_rad: f32 = if pointer_angle.is_some() {
        0.0
    } else {
        match kind {
            StickerKind::Exclamation | StickerKind::Question => -0.10,
            StickerKind::Star => 0.08,
            _ => 0.0,
        }
    };
    let rim = (r * 0.16).clamp(2.6, 5.8);
    let shadow_dy = (r * 0.12).clamp(2.0, 5.0);

    let fg = if let Some(ang) = pointer_angle {
        let dir_x = ang.cos();
        let dir_y = ang.sin();
        let perp_x = -dir_y;
        let perp_y = dir_x;
        let tip_len = r * 1.48;
        let base_r = r * 0.72;
        let half_w = r * 0.58;

        let build_pointer = |ox: f32, oy: f32| -> Option<Path> {
            let mut pb = PathBuilder::new();
            let tip_x = center.x + ox + dir_x * tip_len;
            let tip_y = center.y + oy + dir_y * tip_len;
            let b1x = center.x + ox + dir_x * base_r + perp_x * half_w;
            let b1y = center.y + oy + dir_y * base_r + perp_y * half_w;
            let b2x = center.x + ox + dir_x * base_r - perp_x * half_w;
            let b2y = center.y + oy + dir_y * base_r - perp_y * half_w;
            pb.move_to(b1x, b1y);
            pb.line_to(tip_x, tip_y);
            pb.line_to(b2x, b2y);
            pb.close();
            pb.finish()
        };

        // 1. 组合圆盘 + 箭头投影
        if let Some(sh_circ) = build_circle_path(center.x, center.y + shadow_dy, r + rim) {
            fill_solid(pm, &sh_circ, [0, 0, 0, 58]);
        }
        if let Some(sh_ptr) = build_pointer(0.0, shadow_dy) {
            stroke_solid(
                pm,
                &sh_ptr,
                [0, 0, 0, 58],
                &Stroke {
                    width: rim * 2.0,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                },
            );
            fill_solid(pm, &sh_ptr, [0, 0, 0, 58]);
        }

        // 2. 白色模切外圈描边 (包裹圆环与指针三角)
        if let Some(w_circ) = build_circle_path(center.x, center.y, r + rim) {
            fill_solid(pm, &w_circ, [255, 255, 255, 255]);
        }
        if let Some(w_ptr) = build_pointer(0.0, 0.0) {
            stroke_solid(
                pm,
                &w_ptr,
                [255, 255, 255, 255],
                &Stroke {
                    width: rim * 2.0,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                },
            );
            fill_solid(pm, &w_ptr, [255, 255, 255, 255]);
        }

        // 3. 彩色圆环外框 + 实心指向三角 + 纯白中心圆盘
        if let Some(c_ptr) = build_pointer(0.0, 0.0) {
            fill_solid(pm, &c_ptr, color);
        }
        if let Some(c_circ) = build_circle_path(center.x, center.y, r) {
            fill_solid(pm, &c_circ, color);
        }
        let inner_r = r * 0.64;
        if let Some(inner) = build_circle_path(center.x, center.y, inner_r) {
            fill_solid(pm, &inner, [255, 255, 255, 255]);
        }

        // 在纯白内圆中用彩色高对比绘制核心图标
        let luma =
            0.299 * f32::from(color[0]) + 0.587 * f32::from(color[1]) + 0.114 * f32::from(color[2]);
        if luma > 205.0 {
            [188, 132, 0, 255]
        } else {
            color
        }
    } else {
        // 圆形略带手绘弹性弧边的贴纸底托
        let badge_path =
            build_organic_badge_path(center.x, center.y, r, anchor_seed(center.x, center.y));
        let shadow_path = build_organic_badge_path(
            center.x,
            center.y + shadow_dy,
            r,
            anchor_seed(center.x, center.y),
        );
        let Some(path) = badge_path else {
            return;
        };
        draw_sticker_closed_path(pm, &path, shadow_path.as_ref(), color, rim);

        // 亮色底 (如黄色) 使用深炭黑符号, 深/艳色底使用纯白符号保证高对比
        let luma =
            0.299 * f32::from(color[0]) + 0.587 * f32::from(color[1]) + 0.114 * f32::from(color[2]);
        if luma > 180.0 {
            [28, 28, 32, 255]
        } else {
            [255, 255, 255, 255]
        }
    };

    let sym_r = if pointer_angle.is_some() { r * 0.72 } else { r };
    let rot = |lx: f32, ly: f32| -> (f32, f32) {
        let (s, c) = tilt_rad.sin_cos();
        (center.x + lx * c - ly * s, center.y + lx * s + ly * c)
    };

    match kind {
        StickerKind::Exclamation => {
            // 上宽下窄感叹号主干
            let top_w = sym_r * 0.22;
            let bot_w = sym_r * 0.12;
            let mut pb = PathBuilder::new();
            let p0 = rot(-top_w, -sym_r * 0.52);
            let p1 = rot(top_w, -sym_r * 0.52);
            let p2 = rot(bot_w, sym_r * 0.12);
            let p3 = rot(-bot_w, sym_r * 0.12);
            let top_cap = rot(0.0, -sym_r * 0.62);
            let bot_cap = rot(0.0, sym_r * 0.18);
            pb.move_to(p0.0, p0.1);
            pb.quad_to(top_cap.0, top_cap.1, p1.0, p1.1);
            pb.line_to(p2.0, p2.1);
            pb.quad_to(bot_cap.0, bot_cap.1, p3.0, p3.1);
            pb.close();
            if let Some(stem) = pb.finish() {
                fill_solid(pm, &stem, fg);
            }
            let dot_c = rot(0.0, sym_r * 0.44);
            if let Some(dot) = build_circle_path(dot_c.0, dot_c.1, (sym_r * 0.16).max(2.2)) {
                fill_solid(pm, &dot, fg);
            }
        }
        StickerKind::Question => {
            let mut pb = PathBuilder::new();
            let s0 = rot(-sym_r * 0.26, -sym_r * 0.28);
            let c0 = rot(-sym_r * 0.26, -sym_r * 0.62);
            let p1 = rot(sym_r * 0.04, -sym_r * 0.56);
            let c1 = rot(sym_r * 0.34, -sym_r * 0.52);
            let p2 = rot(sym_r * 0.28, -sym_r * 0.22);
            let c2 = rot(sym_r * 0.22, -sym_r * 0.04);
            let p3 = rot(0.0, sym_r * 0.08);
            pb.move_to(s0.0, s0.1);
            pb.quad_to(c0.0, c0.1, p1.0, p1.1);
            pb.quad_to(c1.0, c1.1, p2.0, p2.1);
            pb.quad_to(c2.0, c2.1, p3.0, p3.1);
            pb.line_to(rot(0.0, sym_r * 0.14).0, rot(0.0, sym_r * 0.14).1);
            if let Some(q) = pb.finish() {
                let st = Stroke {
                    width: (sym_r * 0.23).max(2.4),
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                };
                stroke_solid(pm, &q, fg, &st);
            }
            let dot_c = rot(0.0, sym_r * 0.46);
            if let Some(dot) = build_circle_path(dot_c.0, dot_c.1, (sym_r * 0.16).max(2.2)) {
                fill_solid(pm, &dot, fg);
            }
        }
        StickerKind::Check => {
            let mut pb = PathBuilder::new();
            let a = rot(-sym_r * 0.42, sym_r * 0.04);
            let b = rot(-sym_r * 0.10, sym_r * 0.36);
            let c = rot(sym_r * 0.44, -sym_r * 0.32);
            pb.move_to(a.0, a.1);
            pb.line_to(b.0, b.1);
            pb.line_to(c.0, c.1);
            if let Some(p) = pb.finish() {
                let st = Stroke {
                    width: (sym_r * 0.24).max(2.5),
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                };
                stroke_solid(pm, &p, fg, &st);
            }
        }
        StickerKind::Cross => {
            let k = sym_r * 0.36;
            let mut pb = PathBuilder::new();
            let p0 = rot(-k, -k);
            let p1 = rot(k, k);
            let p2 = rot(k, -k);
            let p3 = rot(-k, k);
            pb.move_to(p0.0, p0.1);
            pb.line_to(p1.0, p1.1);
            pb.move_to(p2.0, p2.1);
            pb.line_to(p3.0, p3.1);
            if let Some(p) = pb.finish() {
                let st = Stroke {
                    width: (sym_r * 0.23).max(2.5),
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                };
                stroke_solid(pm, &p, fg, &st);
            }
        }
        StickerKind::Star => {
            let outer = sym_r * 0.56;
            let inner = sym_r * 0.25;
            let mut pb = PathBuilder::new();
            for idx in 0..10 {
                let ang = -FRAC_PI_2 + (idx as f32) * (TAU / 10.0);
                let rad = if idx % 2 == 0 { outer } else { inner };
                let pt = rot(rad * ang.cos(), rad * ang.sin());
                if idx == 0 {
                    pb.move_to(pt.0, pt.1);
                } else {
                    pb.line_to(pt.0, pt.1);
                }
            }
            pb.close();
            if let Some(p) = pb.finish() {
                fill_solid(pm, &p, fg);
            }
        }
    }
}

fn build_organic_badge_path(cx: f32, cy: f32, r: f32, seed: u64) -> Option<Path> {
    let segs = 10_usize;
    let pts: Vec<(f32, f32)> = (0..=segs)
        .map(|i| {
            let angle = (i as f32) / (segs as f32) * TAU;
            let wobble = 1.0 + mix_unit(seed ^ (i as u64 + 19)) * 0.035;
            (cx + r * wobble * angle.cos(), cy + r * wobble * angle.sin())
        })
        .collect();
    let mut pb = PathBuilder::new();
    let start_mid = ((pts[0].0 + pts[1].0) * 0.5, (pts[0].1 + pts[1].1) * 0.5);
    pb.move_to(start_mid.0, start_mid.1);
    for i in 1..segs {
        let p = pts[i];
        let next = pts[i + 1];
        pb.quad_to(p.0, p.1, (p.0 + next.0) * 0.5, (p.1 + next.1) * 0.5);
    }
    pb.quad_to(pts[segs].0, pts[segs].1, start_mid.0, start_mid.1);
    pb.close();
    pb.finish()
}

fn build_circle_path(cx: f32, cy: f32, r: f32) -> Option<Path> {
    if r <= 0.1 {
        return None;
    }
    let k = r * 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - r);
    pb.cubic_to(cx + k, cy - r, cx + r, cy - k, cx + r, cy);
    pb.cubic_to(cx + r, cy + k, cx + k, cy + r, cx, cy + r);
    pb.cubic_to(cx - k, cy + r, cx - r, cy + k, cx - r, cy);
    pb.cubic_to(cx - r, cy - k, cx - k, cy - r, cx, cy - r);
    pb.close();
    pb.finish()
}

/// 将任意字节偏移夹紧到合法的 UTF-8 字符边界 (向下对齐).
#[must_use]
pub fn clamp_char_boundary(text: &str, byte_idx: usize) -> usize {
    let mut idx = byte_idx.min(text.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// 计算指定光标字节偏移相对于文字左上角 `pos` 的像素坐标 `(x_offset, y_offset)`.
#[must_use]
pub fn text_cursor_visual_offset(text: &str, cursor_byte: usize, font_px: f32) -> (f32, f32) {
    let eng = TextEngine::global();
    let line_h = (font_px * 1.24).max(16.0);
    let idx = clamp_char_boundary(text, cursor_byte);
    let before = &text[..idx];
    let line_idx = before.matches('\n').count();
    let line_prefix = before.rsplit('\n').next().unwrap_or("");
    let x = if line_prefix.is_empty() {
        0.0
    } else {
        eng.measure(line_prefix, font_px, false).0
    };
    (x, (line_idx as f32) * line_h)
}

/// 根据鼠标点击位置 (画布局部坐标) 反推多行文字中最接近的 UTF-8 光标字节偏移.
#[must_use]
pub fn hit_test_text_cursor(
    text: &str,
    pos: CanvasLocalPt,
    font_px: f32,
    pt: CanvasLocalPt,
) -> usize {
    if text.is_empty() {
        return 0;
    }
    let eng = TextEngine::global();
    let line_h = (font_px * 1.24).max(16.0);
    let mut line_ranges: Vec<(usize, &str)> = Vec::new();
    let mut start = 0usize;
    for part in text.split('\n') {
        line_ranges.push((start, part));
        start += part.len() + 1;
    }
    let raw_line = ((pt.y - pos.y) / line_h).floor();
    let target_line = if raw_line <= 0.0 {
        0
    } else {
        (raw_line as usize).min(line_ranges.len().saturating_sub(1))
    };
    let (line_start, line_str) = line_ranges[target_line];
    let rel_x = pt.x - pos.x;
    if rel_x <= 0.0 || line_str.is_empty() {
        return line_start;
    }

    let mut prev_w = 0.0_f32;
    let mut prev_byte = 0usize;
    for (byte_idx, ch) in line_str.char_indices() {
        let next_byte = byte_idx + ch.len_utf8();
        let next_w = eng.measure(&line_str[..next_byte], font_px, false).0;
        let mid = (prev_w + next_w) * 0.5;
        if rel_x < mid {
            return line_start + prev_byte;
        }
        prev_w = next_w;
        prev_byte = next_byte;
    }
    line_start + line_str.len()
}

/// 编辑态浮动输入框内边距 `(pad_x, pad_y)` (供渲染、选区夹紧与点击命中共用单源).
#[must_use]
pub fn text_edit_box_padding(font_px: f32) -> (f32, f32) {
    (
        (font_px * 0.38).clamp(8.0, 20.0),
        (font_px * 0.24).clamp(5.0, 14.0),
    )
}

fn draw_text_edit_chrome(
    pm: &mut PixmapMut<'_>,
    pos: CanvasLocalPt,
    content_w: f32,
    content_h: f32,
    font_px: f32,
) {
    let (pad_x, pad_y) = text_edit_box_padding(font_px);
    let x = pos.x - pad_x;
    let y = pos.y - pad_y;
    let w = content_w + pad_x * 2.0;
    let h = content_h + pad_y * 2.0;
    let radius = (font_px * 0.28).clamp(6.0, 14.0);
    let border_w = (font_px * 0.065).clamp(1.6, 2.6);

    // 1. 柔和悬浮阴影, 让编辑框在任意深浅底图上明显浮起
    if let Some(sh) = build_rounded_rect_path(x, y + (border_w * 1.4), w, h, radius) {
        pm.fill_path(
            &sh,
            &solid_paint([0, 0, 0, 110]),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    // 2. 高不透明深色隔离底板 + 外圈微白描边 + 焦点蓝边框, 彻底隔绝背后密集文字干扰
    if let Some(bg) = build_rounded_rect_path(x, y, w, h, radius) {
        pm.fill_path(
            &bg,
            &solid_paint([18, 20, 28, 232]),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
        let outer_stroke = Stroke {
            width: border_w + 1.4,
            ..Stroke::default()
        };
        pm.stroke_path(
            &bg,
            &solid_paint([255, 255, 255, 82]),
            &outer_stroke,
            Transform::identity(),
            None,
        );
        let focus_stroke = Stroke {
            width: border_w,
            ..Stroke::default()
        };
        pm.stroke_path(
            &bg,
            &solid_paint([10, 132, 255, 248]),
            &focus_stroke,
            Transform::identity(),
            None,
        );
    }
}

/// Skitch 模切贴纸文字渲染: 多角度纯白轮廓描边 + 柔暗抬升阴影, 确保任何色彩(包括炭黑)在深/浅底图上均高对比可辨.
#[allow(clippy::too_many_arguments)]
pub fn draw_text_sticker(
    pm: &mut PixmapMut<'_>,
    pos: CanvasLocalPt,
    text: &str,
    preedit: Option<&str>,
    color: [u8; 4],
    font_px: f32,
    cursor_visible: bool,
    cursor_byte: Option<usize>,
    placeholder: Option<&str>,
) {
    let eng = TextEngine::global();
    let line_h = (font_px * 1.24).max(16.0);
    let outline_r = (font_px * 0.115).clamp(1.8, 4.4);
    let shadow_dy = (outline_r * 0.9).clamp(1.5, 4.5);
    let active_preedit = preedit.filter(|s| !s.is_empty());

    if text.is_empty() && active_preedit.is_none() {
        if cursor_visible {
            let ph_w = placeholder.map_or(0.0, |ph| eng.measure(ph, font_px, false).0 + 8.0);
            draw_text_edit_chrome(pm, pos, ph_w.max(font_px * 3.0), line_h, font_px);
            if let Some(ph) = placeholder {
                eng.draw(
                    pm,
                    ph,
                    pos.x + 5.0,
                    pos.y,
                    font_px,
                    [198, 204, 218, 225],
                    false,
                );
            }
            draw_text_caret(pm, pos.x, pos.y, font_px);
        }
        return;
    }

    let c_idx = clamp_char_boundary(text, cursor_byte.unwrap_or(text.len()));
    let before = &text[..c_idx];
    let after = &text[c_idx..];
    let caret_line_idx = before.matches('\n').count();
    let before_line_prefix = before.rsplit('\n').next().unwrap_or("");
    let base_prefix_w = if before_line_prefix.is_empty() {
        0.0
    } else {
        eng.measure(before_line_prefix, font_px, false).0
    };

    let (display_owned, preedit_span_w, caret_x_offset) = if let Some(pe) = active_preedit {
        let mut combined_prefix = String::with_capacity(before_line_prefix.len() + pe.len());
        combined_prefix.push_str(before_line_prefix);
        combined_prefix.push_str(pe);
        let full_w = eng.measure(&combined_prefix, font_px, false).0;
        let span_w = (full_w - base_prefix_w).max(font_px * 0.45);
        let mut full = String::with_capacity(text.len() + pe.len());
        full.push_str(before);
        full.push_str(pe);
        full.push_str(after);
        (Some(full), span_w, full_w)
    } else {
        (None, 0.0, base_prefix_w)
    };
    let display_text = display_owned.as_deref().unwrap_or(text);

    if cursor_visible {
        let (cw, ch) = measure_text_sticker(display_text, font_px);
        draw_text_edit_chrome(pm, pos, cw.max(caret_x_offset + 6.0), ch, font_px);
    }

    for (idx, line) in display_text.split('\n').enumerate() {
        let ly = pos.y + (idx as f32) * line_h;
        if !line.is_empty() {
            // 1. 柔暗抬升投影
            eng.draw(
                pm,
                line,
                pos.x,
                ly + shadow_dy,
                font_px,
                [0, 0, 0, 74],
                false,
            );
            // 2. 纯白模切外缘光晕 (8 主向 + 4 内斜向)
            for step in 0..8 {
                let ang = (step as f32) * (TAU / 8.0);
                eng.draw(
                    pm,
                    line,
                    pos.x + ang.cos() * outline_r,
                    ly + ang.sin() * outline_r,
                    font_px,
                    [255, 255, 255, 252],
                    false,
                );
            }
            let inner_r = outline_r * 0.56;
            for step in 0..4 {
                let ang = (step as f32) * FRAC_PI_2 + 0.785;
                eng.draw(
                    pm,
                    line,
                    pos.x + ang.cos() * inner_r,
                    ly + ang.sin() * inner_r,
                    font_px,
                    [255, 255, 255, 252],
                    false,
                );
            }
            // 3. 饱和核心字符填充
            eng.draw(pm, line, pos.x, ly, font_px, color, false);
        }
    }

    let caret_y = pos.y + (caret_line_idx as f32) * line_h;
    if preedit_span_w > 0.0
        && let Some(ul) = tiny_skia::Rect::from_xywh(
            pos.x + base_prefix_w,
            caret_y + font_px * 1.08,
            preedit_span_w,
            (font_px * 0.09).clamp(1.8, 3.5),
        )
    {
        pm.fill_rect(
            ul,
            &solid_paint([10, 132, 255, 240]),
            Transform::identity(),
            None,
        );
    }

    if cursor_visible {
        let caret_nudge = if after.is_empty() || after.starts_with('\n') {
            1.5
        } else {
            0.0
        };
        draw_text_caret(pm, pos.x + caret_x_offset + caret_nudge, caret_y, font_px);
    }
}

fn draw_text_caret(pm: &mut PixmapMut<'_>, x: f32, y: f32, font_px: f32) {
    let w = (font_px * 0.09).clamp(2.0, 4.0);
    let h = (font_px * 1.12).max(16.0);
    if let Some(bg) = tiny_skia::Rect::from_xywh(x - 1.0, y - 1.0, w + 2.0, h + 2.0) {
        pm.fill_rect(
            bg,
            &solid_paint([255, 255, 255, 240]),
            Transform::identity(),
            None,
        );
    }
    if let Some(rect) = tiny_skia::Rect::from_xywh(x, y, w, h) {
        pm.fill_rect(
            rect,
            &solid_paint([10, 132, 255, 255]),
            Transform::identity(),
            None,
        );
    }
}

/// 估算 `TextSticker` 多行文字的像素包围盒尺寸.
#[must_use]
pub fn measure_text_sticker(text: &str, font_px: f32) -> (f32, f32) {
    let eng = TextEngine::global();
    let line_h = (font_px * 1.24).max(16.0);
    if text.is_empty() {
        return (font_px.max(24.0), line_h);
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let mut max_w = font_px * 0.8;
    for line in &lines {
        let (lw, _) = eng.measure(line, font_px, false);
        if lw > max_w {
            max_w = lw;
        }
    }
    let total_h = (lines.len() as f32) * line_h;
    (max_w + font_px * 0.25, total_h.max(line_h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn measure_vertical_alpha_span(
        pm: &tiny_skia::Pixmap,
        col_x: u32,
        y_min: u32,
        y_max: u32,
    ) -> u32 {
        let w = pm.width();
        let data = pm.data();
        let mut count = 0_u32;
        for y in y_min..y_max {
            let alpha = data[((y * w + col_x) * 4 + 3) as usize];
            if alpha >= 64 {
                count += 1;
            }
        }
        count
    }

    #[test]
    fn snapped_marker_bars_render_consistent_vertical_band_height_including_retina_headings() {
        let mut pm = tiny_skia::Pixmap::new(320, 260).expect("pixmap allocation");
        let color = [255, 45, 85, 255];

        // 两条同高吸附荧光条在不同行位置应光栅化出完全一致的垂直像素带高度
        draw_marker_stroke(
            &mut pm.as_mut(),
            &[
                CanvasLocalPt { x: 24.0, y: 36.0 },
                CanvasLocalPt { x: 240.0, y: 36.0 },
            ],
            color,
            26.0,
            true,
        );
        draw_marker_stroke(
            &mut pm.as_mut(),
            &[
                CanvasLocalPt { x: 24.0, y: 92.0 },
                CanvasLocalPt { x: 240.0, y: 92.0 },
            ],
            color,
            26.0,
            true,
        );
        // 大号 Retina 标题条 (>72px) 须完整保留高度不被截断到 72px
        draw_marker_stroke(
            &mut pm.as_mut(),
            &[
                CanvasLocalPt { x: 24.0, y: 186.0 },
                CanvasLocalPt { x: 240.0, y: 186.0 },
            ],
            color,
            96.0,
            true,
        );

        let h1 = measure_vertical_alpha_span(&pm, 120, 10, 64);
        let h2 = measure_vertical_alpha_span(&pm, 120, 65, 120);
        let h_big = measure_vertical_alpha_span(&pm, 120, 125, 250);
        assert_eq!(h1, 26);
        assert_eq!(h2, 26);
        assert_eq!(h_big, 96);
    }

    #[test]
    fn hit_test_text_cursor_and_visual_offset_roundtrip_cjk_and_multiline() {
        let text = "你好世界\nABcd";
        let pos = CanvasLocalPt { x: 40.0, y: 60.0 };
        let font_px = 28.0;

        // 左侧越界回退行首, 右侧越界落行尾
        assert_eq!(
            hit_test_text_cursor(text, pos, font_px, CanvasLocalPt { x: 10.0, y: 65.0 }),
            0
        );
        assert_eq!(
            hit_test_text_cursor(text, pos, font_px, CanvasLocalPt { x: 999.0, y: 65.0 }),
            "你好世界".len()
        );

        // 对每个合法字符边界, 其 visual_offset 附近点击应精确映射回同一字节偏移
        for (byte_idx, _) in text.char_indices() {
            let (ox, oy) = text_cursor_visual_offset(text, byte_idx, font_px);
            let mapped = hit_test_text_cursor(
                text,
                pos,
                font_px,
                CanvasLocalPt {
                    x: pos.x + ox + 0.5,
                    y: pos.y + oy + font_px * 0.5,
                },
            );
            assert_eq!(mapped, byte_idx, "mismatch at byte {byte_idx}");
        }

        // 在文字中间插入 preedit 并渲染不应 panic 且须绘制编辑态隔离底板与焦点蓝框
        let mut pm = tiny_skia::Pixmap::new(400, 200).expect("pixmap");
        draw_text_sticker(
            &mut pm.as_mut(),
            pos,
            text,
            Some("zhong"),
            [255, 59, 48, 255],
            font_px,
            true,
            Some("你好".len()),
            None,
        );
        assert!(pm.data().as_chunks::<4>().0.iter().any(|px| px[3] > 200));

        // 空编辑态占位文字须带高对比隔离深色底板, 防止与背后底图文字混在一起
        let mut empty_pm = tiny_skia::Pixmap::new(400, 140).expect("pixmap");
        draw_text_sticker(
            &mut empty_pm.as_mut(),
            CanvasLocalPt { x: 40.0, y: 40.0 },
            "",
            None,
            [255, 59, 48, 255],
            28.0,
            true,
            Some(0),
            Some("输入标注文字..."),
        );
        let backdrop_px = empty_pm.pixel(36, 42).expect("inside edit box chrome");
        assert!(
            backdrop_px.alpha() >= 200,
            "active text editor must render opaque backdrop behind placeholder"
        );
    }

    #[test]
    fn step_counter_digit_ink_is_optically_centered_inside_circle() {
        let center = CanvasLocalPt { x: 80.0, y: 80.0 };
        let radius = 32.0;
        for num in [1_u32, 4, 7, 28, 105] {
            let mut pm = tiny_skia::Pixmap::new(160, 160).expect("pixmap");
            // 使用纯黑圆底 + 纯白数字, 验证光学重心 (质心与外框融合) 落在圆心容差内
            draw_step_counter(&mut pm.as_mut(), center, num, [24, 24, 28, 255], radius);
            let mut min_x = u32::MAX;
            let mut max_x = 0_u32;
            let mut min_y = u32::MAX;
            let mut max_y = 0_u32;
            let mut sum_w = 0.0_f64;
            let mut sum_wx = 0.0_f64;
            let mut sum_wy = 0.0_f64;
            for y in 52..108 {
                for x in 52..108 {
                    let dx = x as f32 - center.x;
                    let dy = y as f32 - center.y;
                    if dx * dx + dy * dy <= (radius - 5.0).powi(2) {
                        let px = pm.pixel(x, y).expect("pixel");
                        if px.red() > 80 && px.green() > 80 && px.blue() > 80 {
                            min_x = min_x.min(x);
                            max_x = max_x.max(x);
                            min_y = min_y.min(y);
                            max_y = max_y.max(y);
                            let w = f64::from(px.red());
                            sum_w += w;
                            sum_wx += w * (f64::from(x) + 0.5);
                            sum_wy += w * (f64::from(y) + 0.5);
                        }
                    }
                }
            }
            assert!(
                min_x < max_x && min_y < max_y && sum_w > 0.0,
                "digit {num} must draw ink"
            );
            let bbox_cx = (min_x as f32 + max_x as f32 + 1.0) * 0.5;
            let bbox_cy = (min_y as f32 + max_y as f32 + 1.0) * 0.5;
            let mass_cx = (sum_wx / sum_w) as f32;
            let mass_cy = (sum_wy / sum_w) as f32;
            let opt_cx = mass_cx * 0.72 + bbox_cx * 0.28;
            let opt_cy = mass_cy * 0.35 + bbox_cy * 0.65;
            assert!(
                (opt_cx - center.x).abs() <= 1.8 && (opt_cy - center.y).abs() <= 1.8,
                "digit {num} optically off-center: opt=({opt_cx:.1}, {opt_cy:.1}) mass=({mass_cx:.1}, {mass_cy:.1}) bbox=({bbox_cx:.1}, {bbox_cy:.1}) vs center=({:.1}, {:.1})",
                center.x,
                center.y
            );
        }
    }
}
