use super::*;

pub(super) fn clip_pixmap_to_rect(pm: &mut PixmapMut<'_>, rect: PhysicalRect) {
    let pw = pm.width() as usize;
    let ph = pm.height() as usize;
    let x0 = usize::try_from(rect.x.max(0)).unwrap_or(0).min(pw);
    let y0 = usize::try_from(rect.y.max(0)).unwrap_or(0).min(ph);
    let x1 = usize::try_from(
        rect.x
            .saturating_add(i32::try_from(rect.w).unwrap_or(0))
            .max(0),
    )
    .unwrap_or(0)
    .min(pw);
    let y1 = usize::try_from(
        rect.y
            .saturating_add(i32::try_from(rect.h).unwrap_or(0))
            .max(0),
    )
    .unwrap_or(0)
    .min(ph);
    let data = pm.data_mut();
    let row_bytes = pw * 4;
    if y0 > 0 {
        data[..y0 * row_bytes].fill(0);
    }
    if y1 < ph {
        data[y1 * row_bytes..].fill(0);
    }
    if x0 > 0 || x1 < pw {
        for y in y0..y1 {
            let row = &mut data[y * row_bytes..(y + 1) * row_bytes];
            if x0 > 0 {
                row[..x0 * 4].fill(0);
            }
            if x1 < pw {
                row[x1 * 4..].fill(0);
            }
        }
    }
}

pub(super) fn compute_annotation_dirty_rect(
    sel: PhysicalRect,
    state: &OverlayRenderState<'_>,
    scale: f32,
) -> Option<PhysicalRect> {
    if state.active_text_edit.is_some() {
        return Some(sel);
    }
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    let mut include_bounds = |b: CanvasBounds| {
        if b.max_x >= b.min_x && b.max_y >= b.min_y {
            min_x = min_x.min(b.min_x);
            min_y = min_y.min(b.min_y);
            max_x = max_x.max(b.max_x);
            max_y = max_y.max(b.max_y);
        }
    };
    if let Some(hb) = state.marker_hover_line {
        include_bounds(hb);
    }
    if let Some(mq) = state.marquee_local {
        include_bounds(mq);
    }
    for item in state.items {
        include_bounds(item.primitive.bounds());
    }
    for prim in state.preview {
        include_bounds(prim.bounds());
    }
    if min_x >= max_x || min_y >= max_y {
        return None;
    }
    let margin = 10.0 * scale;
    let gx1 = (sel.x as f32 + min_x - margin).floor() as i32;
    let gy1 = (sel.y as f32 + min_y - margin).floor() as i32;
    let gx2 = (sel.x as f32 + max_x + margin).ceil() as i32;
    let gy2 = (sel.y as f32 + max_y + margin).ceil() as i32;
    Some(PhysicalRect {
        x: gx1,
        y: gy1,
        w: u32::try_from((gx2 - gx1).max(1)).unwrap_or(1),
        h: u32::try_from((gy2 - gy1).max(1)).unwrap_or(1),
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_selected_annotation_overlays(
    pm: &mut PixmapMut<'_>,
    sel: PhysicalRect,
    items: &[AnnotationItem],
    selected_ids: &[u64],
    editing_text_item_id: Option<u64>,
    marquee_local: Option<CanvasBounds>,
    scale: f32,
    theme: &PlatformTheme,
) {
    let sx = sel.x as f32;
    let sy = sel.y as f32;
    if !selected_ids.is_empty() {
        let dash = StrokeDash::new(vec![5.0 * scale, 3.5 * scale], 0.0);
        for item in items {
            if !selected_ids.contains(&item.id) || editing_text_item_id == Some(item.id) {
                continue;
            }
            let outline_path = match item.primitive {
                DrawPrimitive::SpotlightHighlight {
                    x,
                    y,
                    w,
                    h,
                    corner_radius_px,
                    ..
                } if corner_radius_px > 0.5 => {
                    let eff_r = corner_radius_px.min(w.min(h) * 0.5);
                    rounded_rect_path(sx + x, sy + y, w.max(6.0), h.max(6.0), eff_r)
                }
                DrawPrimitive::TextSticker {
                    font_px,
                    style: TextStyle::Badge,
                    ..
                } => {
                    let b = item.primitive.bounds();
                    let bw = b.width().max(6.0);
                    let bh = b.height().max(6.0);
                    let r = text_badge_corner_radius(font_px, bh);
                    rounded_rect_path(sx + b.min_x, sy + b.min_y, bw, bh, r)
                }
                _ => {
                    let b = item.primitive.bounds();
                    let bw = b.width().max(6.0);
                    let bh = b.height().max(6.0);
                    tiny_skia::Rect::from_xywh(sx + b.min_x, sy + b.min_y, bw, bh)
                        .map(PathBuilder::from_rect)
                }
            };
            if let Some(path) = outline_path {
                stroke_solid_path(
                    pm,
                    &path,
                    [0, 0, 0, 160],
                    &Stroke {
                        width: 2.0 * scale,
                        dash: dash.clone(),
                        ..Stroke::default()
                    },
                );
                stroke_solid_path(
                    pm,
                    &path,
                    [theme.accent[0], theme.accent[1], theme.accent[2], 235],
                    &Stroke {
                        width: 1.2 * scale,
                        dash: dash.clone(),
                        ..Stroke::default()
                    },
                );
            }
            if let Some((a, e)) = item.primitive.arrow_handles() {
                for pt in [a, e] {
                    let hx = sx + pt.x;
                    let hy = sy + pt.y;
                    let hr = 4.6 * scale;
                    draw_circle(pm, hx, hy + 0.7 * scale, hr + 1.0 * scale, [0, 0, 0, 100]);
                    draw_circle(pm, hx, hy, hr, [255, 255, 255, 255]);
                    draw_circle_stroke(pm, hx, hy, hr, theme.accent, 1.5 * scale);
                }
            } else if selected_ids.len() == 1 {
                for (_, pt) in item.primitive.resize_handles() {
                    let hx = sx + pt.x;
                    let hy = sy + pt.y;
                    let hr = 4.2 * scale;
                    draw_circle(pm, hx, hy + 0.65 * scale, hr + 0.9 * scale, [0, 0, 0, 100]);
                    draw_circle(pm, hx, hy, hr, [255, 255, 255, 255]);
                    draw_circle_stroke(pm, hx, hy, hr, theme.accent, 1.35 * scale);
                }
                if let Some((center, tip, _)) = item.primitive.sticker_pointer_handle() {
                    let tx = sx + tip.x;
                    let ty = sy + tip.y;
                    let cx = sx + center.x;
                    let cy = sy + center.y;
                    let mut pb = PathBuilder::new();
                    pb.move_to(cx, cy);
                    pb.line_to(tx, ty);
                    if let Some(p) = pb.finish() {
                        stroke_solid_path(
                            pm,
                            &p,
                            [theme.accent[0], theme.accent[1], theme.accent[2], 140],
                            &Stroke {
                                width: 1.2 * scale,
                                ..Stroke::default()
                            },
                        );
                    }
                    let hr = 4.5 * scale;
                    draw_circle(pm, tx, ty + 0.65 * scale, hr + 0.9 * scale, [0, 0, 0, 100]);
                    draw_circle(
                        pm,
                        tx,
                        ty,
                        hr,
                        [theme.accent[0], theme.accent[1], theme.accent[2], 255],
                    );
                    draw_circle_stroke(pm, tx, ty, hr, [255, 255, 255, 255], 1.35 * scale);
                }
            }
            if let DrawPrimitive::MagnifierLoupe {
                center,
                sample_center,
                radius_px,
                zoom,
                ..
            } = item.primitive
                && (sample_center.x - center.x).hypot(sample_center.y - center.y) > 2.0
            {
                let scx = sx + sample_center.x;
                let scy = sy + sample_center.y;
                let lcx = sx + center.x;
                let lcy = sy + center.y;
                let src_r = (radius_px / zoom.clamp(1.2, 6.0)).clamp(5.0 * scale, radius_px);
                let mut pb = PathBuilder::new();
                pb.move_to(scx, scy);
                pb.line_to(lcx, lcy);
                if let Some(guide) = pb.finish() {
                    stroke_solid_path(
                        pm,
                        &guide,
                        [255, 255, 255, 190],
                        &Stroke {
                            width: 1.4 * scale,
                            dash: dash.clone(),
                            ..Stroke::default()
                        },
                    );
                }
                draw_circle_stroke(pm, scx, scy, src_r, [0, 0, 0, 160], 2.4 * scale);
                draw_circle_stroke(pm, scx, scy, src_r, [10, 132, 255, 235], 1.4 * scale);
                draw_circle(pm, scx, scy, 2.5 * scale, [255, 255, 255, 240]);
            }
        }
    }

    if let Some(mq) = marquee_local
        && let Some(rect) = tiny_skia::Rect::from_xywh(
            sx + mq.min_x,
            sy + mq.min_y,
            mq.width().max(1.0),
            mq.height().max(1.0),
        )
    {
        let path = PathBuilder::from_rect(rect);
        fill_solid_path(
            pm,
            &path,
            [theme.accent[0], theme.accent[1], theme.accent[2], 36],
        );
        stroke_solid_path(
            pm,
            &path,
            [theme.accent[0], theme.accent[1], theme.accent[2], 225],
            &Stroke {
                width: 1.2 * scale,
                ..Stroke::default()
            },
        );
    }
}

pub(super) fn draw_vector_primitive(
    pm: &mut PixmapMut<'_>,
    sel: PhysicalRect,
    prim: &DrawPrimitive,
) {
    let ox = sel.x as f32;
    let oy = sel.y as f32;
    match prim {
        DrawPrimitive::Arrow {
            start,
            end,
            color,
            stroke_px,
            style,
        } => {
            draw_sketch_arrow(
                pm,
                ox + start.x,
                oy + start.y,
                ox + end.x,
                oy + end.y,
                *color,
                *stroke_px,
                *style,
            );
        }
        DrawPrimitive::ShapeAnnotate {
            kind,
            filled,
            x,
            y,
            w,
            h,
            color,
            stroke_px,
        } => {
            draw_sketch_shape(
                pm,
                *kind,
                *filled,
                ox + *x,
                oy + *y,
                *w,
                *h,
                *color,
                *stroke_px,
            );
        }
        DrawPrimitive::TextSticker {
            pos,
            text,
            color,
            font_px,
            style,
        } => {
            draw_text_sticker(
                pm,
                CanvasLocalPt {
                    x: ox + pos.x,
                    y: oy + pos.y,
                },
                text,
                None,
                *color,
                *font_px,
                *style,
                false,
                None,
                None,
            );
        }
        DrawPrimitive::CalloutSticker {
            center,
            size_px,
            kind,
            color,
            pointer_angle,
        } => {
            draw_callout_sticker(
                pm,
                CanvasLocalPt {
                    x: ox + center.x,
                    y: oy + center.y,
                },
                *size_px,
                *kind,
                *color,
                *pointer_angle,
            );
        }
        DrawPrimitive::EmojiSticker {
            center,
            size_px,
            emoji,
        } => {
            render_emoji_sticker(
                pm,
                CanvasLocalPt {
                    x: ox + center.x,
                    y: oy + center.y,
                },
                *size_px,
                emoji,
            );
        }
        DrawPrimitive::MarkerStroke {
            points,
            color,
            width_px,
            snapped,
            style,
        } => {
            if ox == 0.0 && oy == 0.0 {
                draw_marker_stroke(pm, points, *color, *width_px, *snapped, *style);
            } else {
                let shifted: Vec<CanvasLocalPt> = points
                    .iter()
                    .map(|p| CanvasLocalPt {
                        x: ox + p.x,
                        y: oy + p.y,
                    })
                    .collect();
                draw_marker_stroke(pm, &shifted, *color, *width_px, *snapped, *style);
            }
        }
        DrawPrimitive::StepCounter {
            center,
            number,
            color,
            radius_px,
        } => {
            draw_step_counter(
                pm,
                CanvasLocalPt {
                    x: ox + center.x,
                    y: oy + center.y,
                },
                *number,
                *color,
                *radius_px,
            );
        }
        _ => {}
    }
}

pub(super) fn solid_paint(color: [u8; 4], anti_alias: bool) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(color[0], color[1], color[2], color[3]));
    paint.anti_alias = anti_alias;
    paint
}

pub(super) fn fill_solid_path(pm: &mut PixmapMut<'_>, path: &tiny_skia::Path, color: [u8; 4]) {
    let paint = solid_paint(color, true);
    pm.fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
}

pub(super) fn stroke_solid_path(
    pm: &mut PixmapMut<'_>,
    path: &tiny_skia::Path,
    color: [u8; 4],
    stroke: &Stroke,
) {
    let paint = solid_paint(color, true);
    pm.stroke_path(path, &paint, stroke, Transform::identity(), None);
}

pub(super) fn draw_centered_text(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    text: &str,
    font_px: f32,
    color: [u8; 4],
    mono: bool,
) {
    let (tw, th) = TextEngine::global().measure(text, font_px, mono);
    let tx = rect.x as f32 + (rect.w as f32 - tw) * 0.5;
    let ty = rect.y as f32 + (rect.h as f32 - th) * 0.5;
    TextEngine::global().draw(pm, text, tx, ty, font_px, color, mono);
}

pub(super) fn fill_rect(pm: &mut PixmapMut<'_>, r: PhysicalRect, color: [u8; 4]) {
    if r.w == 0 || r.h == 0 {
        return;
    }
    let Some(rect) = tiny_skia::Rect::from_xywh(r.x as f32, r.y as f32, r.w as f32, r.h as f32)
    else {
        return;
    };
    let paint = solid_paint(color, false);
    pm.fill_rect(rect, &paint, Transform::identity(), None);
}

pub(super) fn rounded_rect_path(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
) -> Option<tiny_skia::Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let rad = radius.min(w * 0.5).min(h * 0.5).max(0.0);
    let k = rad * 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(x + rad, y);
    pb.line_to(x + w - rad, y);
    pb.cubic_to(x + w - rad + k, y, x + w, y + rad - k, x + w, y + rad);
    pb.line_to(x + w, y + h - rad);
    pb.cubic_to(
        x + w,
        y + h - rad + k,
        x + w - rad + k,
        y + h,
        x + w - rad,
        y + h,
    );
    pb.line_to(x + rad, y + h);
    pb.cubic_to(x + rad - k, y + h, x, y + h - rad + k, x, y + h - rad);
    pb.line_to(x, y + rad);
    pb.cubic_to(x, y + rad - k, x + rad - k, y, x + rad, y);
    pb.close();
    pb.finish()
}

pub(super) fn fill_rounded_rect(
    pm: &mut PixmapMut<'_>,
    r: PhysicalRect,
    radius: f32,
    color: [u8; 4],
) {
    if r.w == 0 || r.h == 0 {
        return;
    }
    if let Some(path) = rounded_rect_path(r.x as f32, r.y as f32, r.w as f32, r.h as f32, radius) {
        fill_solid_path(pm, &path, color);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn stroke_rounded_rect(
    pm: &mut PixmapMut<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    color: [u8; 4],
    width: f32,
) {
    if let Some(path) = rounded_rect_path(x, y, w, h, radius) {
        let stroke = Stroke {
            width,
            ..Stroke::default()
        };
        stroke_solid_path(pm, &path, color, &stroke);
    }
}

/// 为毛玻璃面板画柔和多层投影 + 外细暗描边 + 内高光镜面边线.
pub(super) fn draw_panel_chrome(
    pm: &mut PixmapMut<'_>,
    r: PhysicalRect,
    radius: f32,
    theme: &PlatformTheme,
    heavy_shadow: bool,
) {
    let x = r.x as f32;
    let y = r.y as f32;
    let w = r.w as f32;
    let h = r.h as f32;

    if heavy_shadow {
        let base_a = f32::from(theme.shadow_alpha);
        for (expand, dy, mul) in [(6.0_f32, 4.0_f32, 0.28_f32), (2.5_f32, 2.0_f32, 0.52_f32)] {
            let alpha = (base_a * mul).round() as u8;
            stroke_rounded_rect(
                pm,
                x - expand * 0.5,
                y - expand * 0.5 + dy,
                w + expand,
                h + expand,
                radius + expand * 0.4,
                [0, 0, 0, alpha],
                expand,
            );
        }
    }

    // 1px 外暗描边 + 1px 内高光环
    stroke_rounded_rect(
        pm,
        x - 0.5,
        y - 0.5,
        w + 1.0,
        h + 1.0,
        radius + 0.5,
        theme.panel_outer_hairline,
        1.0,
    );
    stroke_rounded_rect(
        pm,
        x + 0.5,
        y + 0.5,
        (w - 1.0).max(1.0),
        (h - 1.0).max(1.0),
        (radius - 0.5).max(0.0),
        theme.panel_inner_rim,
        1.0,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn fill_argb_rect_blend_mode(
    buf: &mut [u32],
    mon_w: u32,
    mon_h: u32,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    rgba: [u8; 4],
    live_alpha: bool,
) {
    let mw = i32::try_from(mon_w).unwrap_or(0);
    let mh = i32::try_from(mon_h).unwrap_or(0);
    let cx1 = x1.max(0);
    let cy1 = y1.max(0);
    let cx2 = x2.min(mw);
    let cy2 = y2.min(mh);
    if cx2 <= cx1 || cy2 <= cy1 || rgba[3] == 0 {
        return;
    }
    let a = u32::from(rgba[3]);
    let stride = mon_w as usize;
    if a == 255 {
        let px = pack_rgb(rgba[0], rgba[1], rgba[2]);
        for y in cy1..cy2 {
            let s = (y as usize) * stride;
            if s + (cx2 as usize) <= buf.len() {
                buf[s + (cx1 as usize)..s + (cx2 as usize)].fill(px);
            }
        }
        return;
    }
    if live_alpha {
        let sr_pm = div255(u32::from(rgba[0]) * a);
        let sg_pm = div255(u32::from(rgba[1]) * a);
        let sb_pm = div255(u32::from(rgba[2]) * a);
        for y in cy1..cy2 {
            let s = (y as usize) * stride;
            let row_end = (s + (cx2 as usize)).min(buf.len());
            let row_start = (s + (cx1 as usize)).min(row_end);
            for px in &mut buf[row_start..row_end] {
                *px = blend_pixel_premul_alpha(*px, a, sr_pm, sg_pm, sb_pm);
            }
        }
        return;
    }
    let inv = 255 - a;
    let sr = u32::from(rgba[0]) * a;
    let sg = u32::from(rgba[1]) * a;
    let sb = u32::from(rgba[2]) * a;
    for y in cy1..cy2 {
        let s = (y as usize) * stride;
        let row_end = (s + (cx2 as usize)).min(buf.len());
        let row_start = (s + (cx1 as usize)).min(row_end);
        for px in &mut buf[row_start..row_end] {
            let bg = *px;
            let nr = (sr + ((bg >> 16) & 0xff) * inv) / 255;
            let ng = (sg + ((bg >> 8) & 0xff) * inv) / 255;
            let nb = (sb + (bg & 0xff) * inv) / 255;
            *px = 0xFF00_0000 | (nr << 16) | (ng << 8) | nb;
        }
    }
}

/// macOS 原生黑白交替 `4pt` 虚线选区边框 + 外部 `1px` 阴影描边 (`O(W + H)` 零分配直写).
pub(super) fn draw_dashed_rect_direct(
    buf: &mut [u32],
    mon_w: u32,
    mon_h: u32,
    r: PhysicalRect,
    scale: f32,
    live_alpha: bool,
) {
    let rw = i32::try_from(r.w).unwrap_or(0);
    let rh = i32::try_from(r.h).unwrap_or(0);
    let mw = i32::try_from(mon_w).unwrap_or(0);
    let mh = i32::try_from(mon_h).unwrap_or(0);
    if rw < 2 || rh < 2 {
        return;
    }
    let t = (1.0 * scale).round().max(1.0) as i32;
    let out_t = t;
    let x1 = r.x;
    let y1 = r.y;
    let x2 = r.x + rw;
    let y2 = r.y + rh;

    // 柔和暗影外衬, 确保纯白背景下黑白虚线仍 crisp 分明
    fill_argb_rect_blend_mode(
        buf,
        mon_w,
        mon_h,
        x1 - out_t,
        y1 - out_t,
        x2 + out_t,
        y1,
        [0, 0, 0, 88],
        live_alpha,
    );
    fill_argb_rect_blend_mode(
        buf,
        mon_w,
        mon_h,
        x1 - out_t,
        y2,
        x2 + out_t,
        y2 + out_t,
        [0, 0, 0, 88],
        live_alpha,
    );
    fill_argb_rect_blend_mode(
        buf,
        mon_w,
        mon_h,
        x1 - out_t,
        y1,
        x1,
        y2,
        [0, 0, 0, 88],
        live_alpha,
    );
    fill_argb_rect_blend_mode(
        buf,
        mon_w,
        mon_h,
        x2,
        y1,
        x2 + out_t,
        y2,
        [0, 0, 0, 88],
        live_alpha,
    );

    let period = (4.0 * scale).round().max(3.0) as i32;
    let period2 = period * 2;
    let white = pack_rgb(252, 252, 254);
    let dark = pack_rgb(28, 28, 32);
    let stride = mon_w as usize;

    let paint_h_line = |buf: &mut [u32], sy: i32| {
        for py in sy..(sy + t) {
            if py < 0 || py >= mh {
                continue;
            }
            let row = (py as usize) * stride;
            let cx1 = x1.max(0);
            let cx2 = x2.min(mw);
            for px in cx1..cx2 {
                let idx = row + (px as usize);
                if idx < buf.len() {
                    let phase = (px - x1).rem_euclid(period2);
                    buf[idx] = if phase < period { white } else { dark };
                }
            }
        }
    };
    let paint_v_line = |buf: &mut [u32], sx: i32| {
        let cy1 = (y1 + t).max(0);
        let cy2 = (y2 - t).min(mh);
        for py in cy1..cy2 {
            let phase = (py - y1).rem_euclid(period2);
            let c = if phase < period { white } else { dark };
            let row = (py as usize) * stride;
            for px in sx..(sx + t) {
                if px >= 0 && px < mw {
                    let idx = row + (px as usize);
                    if idx < buf.len() {
                        buf[idx] = c;
                    }
                }
            }
        }
    };

    paint_h_line(buf, y1);
    paint_h_line(buf, (y2 - t).max(y1));
    paint_v_line(buf, x1);
    paint_v_line(buf, (x2 - t).max(x1));
}

/// 异形选区 (圆角/椭圆/云朵/邮票) 黑白交替 4pt 虚线边缘描边.
pub(super) fn draw_dashed_shape_outline(
    buf: &mut [u32],
    scratch: &mut OverlayScratch,
    mon_w: u32,
    mon_h: u32,
    sel: PhysicalRect,
    shape: &SelectionShape,
    scale: f32,
) {
    let pad = (4.0 * scale).ceil() as i32;
    scratch.render_subrect(buf, mon_w, mon_h, sel, pad, |pm, ls| {
        let Some(local_path) = build_shape_path(shape, ls.w as f32, ls.h as f32, scale) else {
            return;
        };
        let Some(path) = local_path.transform(Transform::from_translate(ls.x as f32, ls.y as f32))
        else {
            return;
        };
        let dash_len = (4.0 * scale).max(3.0);
        let w_stroke = Stroke {
            width: (1.5 * scale).max(1.2),
            dash: StrokeDash::new(vec![dash_len, dash_len], 0.0),
            ..Stroke::default()
        };
        let b_stroke = Stroke {
            width: (1.5 * scale).max(1.2),
            dash: StrokeDash::new(vec![dash_len, dash_len], dash_len),
            ..Stroke::default()
        };
        stroke_solid_path(pm, &path, [24, 24, 28, 225], &b_stroke);
        stroke_solid_path(pm, &path, [252, 252, 254, 245], &w_stroke);
    });
}

pub(super) fn draw_crosshair_direct(
    buf: &mut [u32],
    cursor: PhysicalPx,
    mon_w: u32,
    mon_h: u32,
    scale: f32,
    live_alpha: bool,
) {
    let mw = i32::try_from(mon_w).unwrap_or(0);
    let mh = i32::try_from(mon_h).unwrap_or(0);
    let shadow_w = (1.0 * scale + 1.0).round().max(2.0) as i32;
    let line_w = (1.0 * scale).round().max(1.0) as i32;
    let sy1 = cursor.y - shadow_w / 2;
    let sy2 = sy1 + shadow_w;
    let sx1 = cursor.x - shadow_w / 2;
    let sx2 = sx1 + shadow_w;
    fill_argb_rect_blend_mode(
        buf,
        mon_w,
        mon_h,
        0,
        sy1,
        mw,
        sy2,
        [0, 0, 0, 72],
        live_alpha,
    );
    fill_argb_rect_blend_mode(
        buf,
        mon_w,
        mon_h,
        sx1,
        0,
        sx2,
        sy1,
        [0, 0, 0, 72],
        live_alpha,
    );
    fill_argb_rect_blend_mode(
        buf,
        mon_w,
        mon_h,
        sx1,
        sy2,
        sx2,
        mh,
        [0, 0, 0, 72],
        live_alpha,
    );

    let ly1 = cursor.y - (line_w - 1) / 2;
    let ly2 = ly1 + line_w;
    let lx1 = cursor.x - (line_w - 1) / 2;
    let lx2 = lx1 + line_w;
    fill_argb_rect_blend_mode(
        buf,
        mon_w,
        mon_h,
        0,
        ly1,
        mw,
        ly2,
        [255, 255, 255, 165],
        live_alpha,
    );
    fill_argb_rect_blend_mode(
        buf,
        mon_w,
        mon_h,
        lx1,
        0,
        lx2,
        ly1,
        [255, 255, 255, 165],
        live_alpha,
    );
    fill_argb_rect_blend_mode(
        buf,
        mon_w,
        mon_h,
        lx1,
        ly2,
        lx2,
        mh,
        [255, 255, 255, 165],
        live_alpha,
    );
}

pub(super) fn blend_subrect_premultiplied(
    dst: &mut [u32],
    mon_w: u32,
    mon_h: u32,
    rect: PhysicalRect,
    src_rgba_premul: &[u8],
    live_alpha: bool,
) {
    let mw = i32::try_from(mon_w).unwrap_or(0);
    let mh = i32::try_from(mon_h).unwrap_or(0);
    let stride = mon_w as usize;
    let rw = rect.w as usize;
    let rh = rect.h as usize;
    let ry_start = (0_i32.max(-rect.y) as usize).min(rh);
    let ry_end = ((mh - rect.y).max(0) as usize).min(rh);
    let rx_start = (0_i32.max(-rect.x) as usize).min(rw);
    let rx_end = ((mw - rect.x).max(0) as usize).min(rw);
    if ry_end <= ry_start || rx_end <= rx_start {
        return;
    }
    let dx0 = (rect.x + rx_start as i32) as usize;
    let span = rx_end - rx_start;
    for ry in ry_start..ry_end {
        let dst_row = ((rect.y + ry as i32) as usize) * stride + dx0;
        let src_row = (ry * rw + rx_start) * 4;
        if dst_row + span > dst.len() || src_row + span * 4 > src_rgba_premul.len() {
            continue;
        }
        for (dst_px, s) in dst[dst_row..dst_row + span].iter_mut().zip(
            src_rgba_premul[src_row..src_row + span * 4]
                .as_chunks::<4>()
                .0,
        ) {
            let sa = u32::from(s[3]);
            if sa == 0 {
                continue;
            }
            if sa == 255 {
                *dst_px = pack_rgb(s[0], s[1], s[2]);
                continue;
            }
            if live_alpha {
                *dst_px = blend_pixel_premul_alpha(
                    *dst_px,
                    sa,
                    u32::from(s[0]),
                    u32::from(s[1]),
                    u32::from(s[2]),
                );
                continue;
            }
            let inv = 255 - sa;
            let bg = *dst_px;
            let nr = (u32::from(s[0]) + ((((bg >> 16) & 0xff) * inv) >> 8)).min(255);
            let ng = (u32::from(s[1]) + ((((bg >> 8) & 0xff) * inv) >> 8)).min(255);
            let nb = (u32::from(s[2]) + (((bg & 0xff) * inv) >> 8)).min(255);
            *dst_px = 0xFF00_0000 | (nr << 16) | (ng << 8) | nb;
        }
    }
}
