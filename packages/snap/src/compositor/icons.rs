use super::*;

pub(super) fn draw_rect_solid(
    pm: &mut PixmapMut<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    color: [u8; 4],
) {
    if let Some(r) = tiny_skia::Rect::from_xywh(x, y, w.max(1.0), h.max(1.0)) {
        pm.fill_rect(r, &solid_paint(color, false), Transform::identity(), None);
    }
}

pub(super) fn sub_icon_stroke(scale: f32) -> Stroke {
    Stroke {
        width: (1.55 * scale).max(1.3),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    }
}

pub(super) fn draw_arrow_style_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    style: ArrowStyle,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let d = 5.4 * scale;
    let stroke = sub_icon_stroke(scale);
    let mut pb = PathBuilder::new();
    let (sx, sy, ex, ey) = (cx - d, cy + d, cx + d, cy - d);
    pb.move_to(sx, sy);
    pb.line_to(ex, ey);
    match style {
        ArrowStyle::Single => {
            pb.move_to(ex - d * 0.78, ey);
            pb.line_to(ex, ey);
            pb.line_to(ex, ey + d * 0.78);
        }
        ArrowStyle::Double => {
            pb.move_to(ex - d * 0.72, ey);
            pb.line_to(ex, ey);
            pb.line_to(ex, ey + d * 0.72);
            pb.move_to(sx + d * 0.72, sy);
            pb.line_to(sx, sy);
            pb.line_to(sx, sy - d * 0.72);
        }
        ArrowStyle::Line => {}
    }
    if let Some(p) = pb.finish() {
        stroke_solid_path(pm, &p, fg, &stroke);
    }
}

pub(super) fn draw_shape_box_kind_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    kind: AnnotateShapeKind,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let w = (1.55 * scale).max(1.3);
    match kind {
        AnnotateShapeKind::Rect => {
            stroke_rounded_rect(
                pm,
                cx - 6.2 * scale,
                cy - 4.8 * scale,
                12.4 * scale,
                9.6 * scale,
                1.8 * scale,
                fg,
                w,
            );
        }
        AnnotateShapeKind::Ellipse => {
            draw_circle_stroke(pm, cx, cy, 5.4 * scale, fg, w);
        }
    }
}

pub(super) fn draw_shape_fill_toggle_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    filled: bool,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let rx = cx - 5.2 * scale;
    let ry = cy - 4.4 * scale;
    let rw = 10.4 * scale;
    let rh = 8.8 * scale;
    if filled {
        if let Some(p) = rounded_rect_path(rx, ry, rw, rh, 2.2 * scale) {
            fill_solid_path(pm, &p, fg);
        }
    } else {
        stroke_rounded_rect(pm, rx, ry, rw, rh, 2.2 * scale, fg, (1.5 * scale).max(1.2));
    }
}

pub(super) fn draw_selection_handle_glyph(
    pm: &mut PixmapMut<'_>,
    lh: PhysicalRect,
    kind: HandleKind,
    s: f32,
) {
    let cx = lh.x as f32 + lh.w as f32 * 0.5;
    let cy = lh.y as f32 + lh.h as f32 * 0.5;
    let arm = (10.5 * s).clamp(7.0, 22.0);
    let bar = (7.2 * s).clamp(4.5, 14.0);
    let thick = (3.4 * s).clamp(2.4, 6.2);
    let build = |dy_off: f32| -> Option<tiny_skia::Path> {
        let mut pb = PathBuilder::new();
        let y = cy + dy_off;
        match kind {
            HandleKind::TopLeft => {
                pb.move_to(cx + arm, y);
                pb.line_to(cx, y);
                pb.line_to(cx, y + arm);
            }
            HandleKind::TopRight => {
                pb.move_to(cx - arm, y);
                pb.line_to(cx, y);
                pb.line_to(cx, y + arm);
            }
            HandleKind::BottomRight => {
                pb.move_to(cx - arm, y);
                pb.line_to(cx, y);
                pb.line_to(cx, y - arm);
            }
            HandleKind::BottomLeft => {
                pb.move_to(cx + arm, y);
                pb.line_to(cx, y);
                pb.line_to(cx, y - arm);
            }
            HandleKind::Top | HandleKind::Bottom => {
                pb.move_to(cx - bar, y);
                pb.line_to(cx + bar, y);
            }
            HandleKind::Left | HandleKind::Right => {
                pb.move_to(cx, y - bar);
                pb.line_to(cx, y + bar);
            }
        }
        pb.finish()
    };
    if let Some(sh) = build(0.75 * s) {
        stroke_solid_path(
            pm,
            &sh,
            [0, 0, 0, 128],
            &Stroke {
                width: thick + 1.8 * s,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            },
        );
    }
    if let Some(fg) = build(0.0) {
        stroke_solid_path(
            pm,
            &fg,
            [255, 255, 255, 252],
            &Stroke {
                width: thick,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            },
        );
    }
}

pub(super) fn draw_backdrop_swatch(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    style: BackdropStyle,
    active: bool,
    hovered: bool,
    scale: f32,
) {
    let rad = 5.0 * scale;
    let (c0, c1) = style.preview_colors();
    let mid = [
        ((u16::from(c0[0]) + u16::from(c1[0])) / 2) as u8,
        ((u16::from(c0[1]) + u16::from(c1[1])) / 2) as u8,
        ((u16::from(c0[2]) + u16::from(c1[2])) / 2) as u8,
        255,
    ];
    fill_rounded_rect(pm, rect, rad, mid);
    if style == BackdropStyle::None {
        let mut pb = PathBuilder::new();
        pb.move_to(
            rect.x as f32 + 3.0 * scale,
            (rect.y + rect.h as i32) as f32 - 3.0 * scale,
        );
        pb.line_to(
            (rect.x + rect.w as i32) as f32 - 3.0 * scale,
            rect.y as f32 + 3.0 * scale,
        );
        if let Some(p) = pb.finish() {
            stroke_solid_path(
                pm,
                &p,
                [215, 58, 52, 240],
                &Stroke {
                    width: 1.8 * scale,
                    line_cap: LineCap::Round,
                    ..Stroke::default()
                },
            );
        }
    } else if style == BackdropStyle::SelfBlur {
        let cx = rect.x as f32 + rect.w as f32 * 0.5;
        let cy = rect.y as f32 + rect.h as f32 * 0.5;
        draw_circle_stroke(pm, cx, cy, 4.8 * scale, [255, 255, 255, 210], 1.2 * scale);
        draw_circle(pm, cx, cy, 2.1 * scale, [255, 255, 255, 170]);
    }
    if active {
        stroke_rounded_rect(
            pm,
            rect.x as f32 - 1.0,
            rect.y as f32 - 1.0,
            rect.w as f32 + 2.0,
            rect.h as f32 + 2.0,
            rad + 1.0,
            [255, 255, 255, 245],
            1.8 * scale,
        );
    } else if hovered {
        stroke_rounded_rect(
            pm,
            rect.x as f32,
            rect.y as f32,
            rect.w as f32,
            rect.h as f32,
            rad,
            [255, 255, 255, 160],
            1.2 * scale,
        );
    }
}

pub(super) fn draw_aspect_chrome(
    pm: &mut PixmapMut<'_>,
    state: &OverlayRenderState<'_>,
    scale: f32,
    theme: &PlatformTheme,
    origin: PhysicalPx,
) {
    let shift = |r: PhysicalRect| PhysicalRect {
        x: r.x - origin.x,
        y: r.y - origin.y,
        w: r.w,
        h: r.h,
    };
    if let Some(ab_r) = state.toolbar.aspect_bar_rect.map(shift) {
        draw_panel_chrome(pm, ab_r, theme.sub_radius_pt * scale, theme, true);
        for &div in &state.toolbar.aspect_dividers_x {
            draw_toolbar_divider(pm, origin, div, scale, theme);
        }
        if let Some(w_box) = state
            .toolbar
            .boxes
            .iter()
            .find(|b| b.hit == ToolbarHit::AspectWidthField)
        {
            let xr = PhysicalRect {
                x: w_box.rect.x - origin.x + i32::try_from(w_box.rect.w).unwrap_or(0),
                y: w_box.rect.y - origin.y,
                w: (14.0 * scale).round().max(8.0) as u32,
                h: w_box.rect.h,
            };
            draw_centered_text(pm, xr, "×", 11.0 * scale, [195, 198, 208, 220], true);
        }
    }
    if let Some(am_r) = state.toolbar.aspect_menu_rect.map(shift) {
        draw_panel_chrome(pm, am_r, theme.sub_radius_pt * scale, theme, true);
        for &sep_y in &state.toolbar.aspect_sep_lines_y {
            let ly = sep_y - origin.y;
            let mut pb = PathBuilder::new();
            pb.move_to(am_r.x as f32 + 10.0 * scale, ly as f32);
            pb.line_to(
                (am_r.x + i32::try_from(am_r.w).unwrap_or(0)) as f32 - 10.0 * scale,
                ly as f32,
            );
            if let Some(p) = pb.finish() {
                stroke_solid_path(
                    pm,
                    &p,
                    theme.divider,
                    &Stroke {
                        width: (1.0 * scale).max(1.0),
                        ..Stroke::default()
                    },
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_aspect_hit_item(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    hit: ToolbarHit,
    state: &OverlayRenderState<'_>,
    is_hovered: bool,
    scale: f32,
    theme: &PlatformTheme,
) {
    match hit {
        ToolbarHit::AspectWidthField | ToolbarHit::AspectHeightField => {
            let is_w = hit == ToolbarHit::AspectWidthField;
            let active = if is_w {
                state.aspect_editing_w
            } else {
                state.aspect_editing_h
            };
            let bg = if active {
                [255, 255, 255, 36]
            } else if is_hovered {
                [255, 255, 255, 24]
            } else {
                [0, 0, 0, 56]
            };
            fill_rounded_rect(pm, rect, 6.0 * scale, bg);
            if active {
                stroke_rounded_rect(
                    pm,
                    rect.x as f32,
                    rect.y as f32,
                    rect.w as f32,
                    rect.h as f32,
                    6.0 * scale,
                    theme.accent,
                    1.3 * scale,
                );
            }
            let sel_w = state.selection.map_or(0, |s| s.w);
            let sel_h = state.selection.map_or(0, |s| s.h);
            let shown = if active {
                let raw = if is_w {
                    state.aspect_width_input
                } else {
                    state.aspect_height_input
                };
                format!("{raw}|")
            } else {
                format!("{}", if is_w { sel_w } else { sel_h })
            };
            draw_centered_text(pm, rect, &shown, 11.5 * scale, theme.icon_fg, true);
        }
        ToolbarHit::AspectSwap => {
            let bg = if is_hovered {
                theme.hover_fill
            } else {
                [255, 255, 255, 16]
            };
            fill_rounded_rect(pm, rect, 6.0 * scale, bg);
            stroke_rounded_rect(
                pm,
                rect.x as f32 + 3.0 * scale,
                rect.y as f32 + 3.0 * scale,
                rect.w as f32 - 6.0 * scale,
                rect.h as f32 - 6.0 * scale,
                4.0 * scale,
                [220, 224, 232, 165],
                1.1 * scale,
            );
            let cx = rect.x as f32 + rect.w as f32 * 0.5;
            let cy = rect.y as f32 + rect.h as f32 * 0.5;
            let d = 3.5 * scale;
            let mut pb = PathBuilder::new();
            pb.move_to(cx - d, cy - d);
            pb.line_to(cx + d, cy + d);
            pb.move_to(cx - d, cy - d * 0.1);
            pb.line_to(cx - d, cy - d);
            pb.line_to(cx - d * 0.1, cy - d);
            pb.move_to(cx + d, cy + d * 0.1);
            pb.line_to(cx + d, cy + d);
            pb.line_to(cx + d * 0.1, cy + d);
            if let Some(p) = pb.finish() {
                stroke_solid_path(
                    pm,
                    &p,
                    theme.icon_fg,
                    &Stroke {
                        width: (1.4 * scale).max(1.2),
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        ..Stroke::default()
                    },
                );
            }
        }
        ToolbarHit::AspectDropdownToggle => {
            let locked = state.aspect_preset != AspectRatioPreset::Freeform;
            if let Some(bg) = pill_state_color(locked || state.aspect_menu_open, is_hovered, theme)
            {
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
            }
            // 裁切标尺图标 + 下拉箭头
            let cx = rect.x as f32 + rect.w as f32 * 0.38;
            let cy = rect.y as f32 + rect.h as f32 * 0.5;
            let d = 5.4 * scale;
            let mut pb = PathBuilder::new();
            pb.move_to(cx - d * 0.65, cy - d * 0.95);
            pb.line_to(cx - d * 0.65, cy + d * 0.65);
            pb.line_to(cx + d * 0.95, cy + d * 0.65);
            pb.move_to(cx - d * 0.95, cy - d * 0.55);
            pb.line_to(cx + d * 0.55, cy - d * 0.55);
            pb.line_to(cx + d * 0.55, cy + d * 0.95);
            let ch_x = rect.x as f32 + rect.w as f32 * 0.78;
            let cd = 2.6 * scale;
            pb.move_to(ch_x - cd, cy - cd * 0.45);
            pb.line_to(ch_x, cy + cd * 0.55);
            pb.line_to(ch_x + cd, cy - cd * 0.45);
            if let Some(p) = pb.finish() {
                stroke_solid_path(
                    pm,
                    &p,
                    theme.icon_fg,
                    &Stroke {
                        width: (1.5 * scale).max(1.2),
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        ..Stroke::default()
                    },
                );
            }
        }
        ToolbarHit::AspectPresetItem(preset) => {
            let active = state.aspect_preset == preset;
            if is_hovered {
                fill_rounded_rect(pm, rect, 5.0 * scale, theme.hover_fill);
            }
            if active {
                let cx = rect.x as f32 + 12.0 * scale;
                let cy = rect.y as f32 + rect.h as f32 * 0.5;
                let mut pb = PathBuilder::new();
                pb.move_to(cx - 3.6 * scale, cy + 0.2 * scale);
                pb.line_to(cx - 1.0 * scale, cy + 3.0 * scale);
                pb.line_to(cx + 4.2 * scale, cy - 3.0 * scale);
                if let Some(p) = pb.finish() {
                    stroke_solid_path(
                        pm,
                        &p,
                        theme.icon_fg,
                        &Stroke {
                            width: (1.6 * scale).max(1.3),
                            line_cap: LineCap::Round,
                            line_join: LineJoin::Round,
                            ..Stroke::default()
                        },
                    );
                }
            }
            let lbl = preset.localized_label(state.locale);
            let tx = rect.x as f32 + 24.0 * scale;
            let ty = rect.y as f32 + (rect.h as f32 - 11.0 * scale * 1.15) * 0.5;
            TextEngine::global().draw(pm, lbl, tx, ty, 11.0 * scale, theme.icon_fg, false);
        }
        _ => {}
    }
}

pub(super) fn draw_marker_style_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    style: MarkerStyle,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    match style {
        MarkerStyle::Highlight => {
            let bw = 13.6 * scale;
            let bh = 6.2 * scale;
            if let Some(bar) = rounded_rect_path(cx - bw * 0.5, cy - bh * 0.5, bw, bh, 2.0 * scale)
            {
                fill_solid_path(pm, &bar, [fg[0], fg[1], fg[2], 145]);
            }
            let mut pb = PathBuilder::new();
            pb.move_to(cx - 5.2 * scale, cy + 4.4 * scale);
            pb.line_to(cx + 5.2 * scale, cy + 4.4 * scale);
            if let Some(p) = pb.finish() {
                stroke_solid_path(pm, &p, fg, &sub_icon_stroke(scale));
            }
        }
        MarkerStyle::Wave => {
            let mut pb = PathBuilder::new();
            let x0 = cx - 6.6 * scale;
            let seg = 3.3 * scale;
            let amp = 2.6 * scale;
            pb.move_to(x0, cy + 1.0 * scale);
            pb.quad_to(x0 + seg * 0.5, cy - amp * 1.1, x0 + seg, cy + 1.0 * scale);
            pb.quad_to(
                x0 + seg * 1.5,
                cy + 1.0 * scale + amp * 1.25,
                x0 + seg * 2.0,
                cy + 1.0 * scale,
            );
            pb.quad_to(
                x0 + seg * 2.5,
                cy - amp * 1.1,
                x0 + seg * 3.0,
                cy + 1.0 * scale,
            );
            pb.quad_to(
                x0 + seg * 3.5,
                cy + 1.0 * scale + amp * 1.25,
                x0 + seg * 4.0,
                cy + 1.0 * scale,
            );
            if let Some(p) = pb.finish() {
                stroke_solid_path(pm, &p, fg, &sub_icon_stroke(scale));
            }
        }
        MarkerStyle::Underline => {
            let mut pb = PathBuilder::new();
            pb.move_to(cx - 6.2 * scale, cy + 1.8 * scale);
            pb.cubic_to(
                cx - 2.0 * scale,
                cy - 0.6 * scale,
                cx + 2.0 * scale,
                cy + 3.0 * scale,
                cx + 6.2 * scale,
                cy + 1.0 * scale,
            );
            if let Some(p) = pb.finish() {
                stroke_solid_path(pm, &p, fg, &sub_icon_stroke(scale));
            }
        }
    }
}

pub(super) fn draw_text_style_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    style: TextStyle,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let build_t = |top_y: f32, bot_y: f32, half_w: f32| -> Option<tiny_skia::Path> {
        let mut pb = PathBuilder::new();
        pb.move_to(cx - half_w, top_y);
        pb.line_to(cx + half_w, top_y);
        pb.move_to(cx, top_y);
        pb.line_to(cx, bot_y);
        pb.finish()
    };
    match style {
        TextStyle::Badge => {
            let bw = 14.0 * scale;
            let bh = 10.0 * scale;
            if let Some(pill) = rounded_rect_path(cx - bw * 0.5, cy - bh * 0.5, bw, bh, 3.0 * scale)
            {
                fill_solid_path(pm, &pill, fg);
            }
            if let Some(t) = build_t(cy - 2.0 * scale, cy + 2.6 * scale, 2.9 * scale) {
                stroke_solid_path(
                    pm,
                    &t,
                    [20, 24, 32, 235],
                    &Stroke {
                        width: (1.5 * scale).max(1.2),
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        ..Stroke::default()
                    },
                );
            }
        }
        TextStyle::Sticker => {
            if let Some(t) = build_t(cy - 4.0 * scale, cy + 4.4 * scale, 4.4 * scale) {
                stroke_solid_path(
                    pm,
                    &t,
                    [fg[0], fg[1], fg[2], 125],
                    &Stroke {
                        width: (4.4 * scale).max(3.2),
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        ..Stroke::default()
                    },
                );
                stroke_solid_path(
                    pm,
                    &t,
                    [18, 20, 28, 235],
                    &Stroke {
                        width: (2.8 * scale).max(2.1),
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        ..Stroke::default()
                    },
                );
                stroke_solid_path(
                    pm,
                    &t,
                    fg,
                    &Stroke {
                        width: (1.4 * scale).max(1.15),
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        ..Stroke::default()
                    },
                );
            }
        }
    }
}

pub(super) fn draw_text_size_a_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    idx: usize,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let h = match idx {
        0 => 3.6 * scale,
        1 => 5.0 * scale,
        _ => 6.6 * scale,
    };
    let w = h * 0.78;
    let mut pb = PathBuilder::new();
    pb.move_to(cx - w, cy + h);
    pb.line_to(cx, cy - h);
    pb.line_to(cx + w, cy + h);
    pb.move_to(cx - w * 0.55, cy + h * 0.25);
    pb.line_to(cx + w * 0.55, cy + h * 0.25);
    if let Some(p) = pb.finish() {
        stroke_solid_path(pm, &p, fg, &sub_icon_stroke(scale));
    }
}

pub(super) fn draw_callout_badge_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    kind: StickerKind,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let r = 6.2 * scale;
    let stroke = Stroke {
        width: (1.5 * scale).max(1.25),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    let mut pb = PathBuilder::new();
    match kind {
        StickerKind::Exclamation => {
            draw_circle_stroke(pm, cx, cy, r, fg, (1.35 * scale).max(1.2));
            pb.move_to(cx, cy - r * 0.52);
            pb.line_to(cx, cy + r * 0.14);
            draw_circle(pm, cx, cy + r * 0.48, (1.05 * scale).max(1.0), fg);
        }
        StickerKind::Question => {
            draw_circle_stroke(pm, cx, cy, r, fg, (1.35 * scale).max(1.2));
            pb.move_to(cx - r * 0.28, cy - r * 0.26);
            pb.cubic_to(
                cx - r * 0.28,
                cy - r * 0.62,
                cx + r * 0.34,
                cy - r * 0.60,
                cx + r * 0.30,
                cy - r * 0.20,
            );
            pb.cubic_to(
                cx + r * 0.28,
                cy - r * 0.02,
                cx,
                cy + r * 0.04,
                cx,
                cy + r * 0.22,
            );
            draw_circle(pm, cx, cy + r * 0.50, (1.05 * scale).max(1.0), fg);
        }
        StickerKind::Check => {
            draw_circle_stroke(pm, cx, cy, r, fg, (1.35 * scale).max(1.2));
            pb.move_to(cx - r * 0.42, cy + r * 0.02);
            pb.line_to(cx - r * 0.10, cy + r * 0.36);
            pb.line_to(cx + r * 0.48, cy - r * 0.34);
        }
        StickerKind::Cross => {
            draw_circle_stroke(pm, cx, cy, r, fg, (1.35 * scale).max(1.2));
            pb.move_to(cx - r * 0.36, cy - r * 0.36);
            pb.line_to(cx + r * 0.36, cy + r * 0.36);
            pb.move_to(cx + r * 0.36, cy - r * 0.36);
            pb.line_to(cx - r * 0.36, cy + r * 0.36);
        }
        StickerKind::Star => {
            for i in 0..10 {
                let rad = if i % 2 == 0 { r * 0.98 } else { r * 0.44 };
                let ang =
                    -std::f32::consts::FRAC_PI_2 + (i as f32) * (std::f32::consts::TAU / 10.0);
                let px = cx + rad * ang.cos();
                let py = cy + rad * ang.sin();
                if i == 0 {
                    pb.move_to(px, py);
                } else {
                    pb.line_to(px, py);
                }
            }
            pb.close();
            if let Some(p) = pb.finish() {
                fill_solid_path(pm, &p, fg);
            }
            return;
        }
    }
    if let Some(p) = pb.finish() {
        stroke_solid_path(pm, &p, fg, &stroke);
    }
}

pub(super) fn draw_mosaic_mode_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    mode: MosaicMode,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    match mode {
        MosaicMode::Rect => {
            // 虚线选区方框图标 (代表矩形框选马赛克)
            let d = 5.4 * scale;
            if let Some(r) = tiny_skia::Rect::from_xywh(cx - d, cy - d, d * 2.0, d * 2.0) {
                let p = PathBuilder::from_rect(r);
                let stroke = Stroke {
                    width: (1.5 * scale).max(1.2),
                    dash: StrokeDash::new(vec![2.8 * scale, 2.2 * scale], 0.0),
                    ..Stroke::default()
                };
                stroke_solid_path(pm, &p, fg, &stroke);
            }
        }
        MosaicMode::Brush => {
            // 斜向画笔图标 (代表自由涂抹马赛克)
            let d = 5.6 * scale;
            let mut pb = PathBuilder::new();
            pb.move_to(cx + d * 0.8, cy - d * 0.85);
            pb.line_to(cx - d * 0.25, cy + d * 0.22);
            if let Some(p) = pb.finish() {
                stroke_solid_path(
                    pm,
                    &p,
                    fg,
                    &Stroke {
                        width: (2.2 * scale).max(1.8),
                        line_cap: LineCap::Round,
                        ..Stroke::default()
                    },
                );
            }
            let mut tip = PathBuilder::new();
            tip.move_to(cx - d * 0.28, cy + d * 0.25);
            tip.line_to(cx - d * 0.85, cy + d * 0.82);
            tip.line_to(cx - d * 0.10, cy + d * 0.65);
            tip.close();
            if let Some(p) = tip.finish() {
                fill_solid_path(pm, &p, fg);
            }
        }
    }
}

pub(super) fn draw_mosaic_size_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    idx: usize,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let cell = match idx {
        0 => 2.2 * scale,
        1 => 3.3 * scale,
        _ => 4.6 * scale,
    };
    let gap = 1.2 * scale;
    let total = cell * 2.0 + gap;
    let x0 = cx - total * 0.5;
    let y0 = cy - total * 0.5;
    for r in 0..2 {
        for c in 0..2 {
            let alpha = if (r + c) % 2 == 0 {
                fg
            } else {
                [fg[0], fg[1], fg[2], 140]
            };
            draw_rect_solid(
                pm,
                x0 + (c as f32) * (cell + gap),
                y0 + (r as f32) * (cell + gap),
                cell,
                cell,
                alpha,
            );
        }
    }
}

pub(super) fn draw_loupe_mode_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    mode: LoupeDragMode,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let stroke = sub_icon_stroke(scale);
    match mode {
        LoupeDragMode::Lens => {
            // 移镜框: 外圈虚线/实线圆 + 十字移动指向
            draw_circle_stroke(pm, cx, cy, 5.4 * scale, fg, (1.4 * scale).max(1.2));
            let mut pb = PathBuilder::new();
            pb.move_to(cx - 2.6 * scale, cy);
            pb.line_to(cx + 2.6 * scale, cy);
            pb.move_to(cx, cy - 2.6 * scale);
            pb.line_to(cx, cy + 2.6 * scale);
            if let Some(p) = pb.finish() {
                stroke_solid_path(pm, &p, fg, &stroke);
            }
        }
        LoupeDragMode::Content => {
            // 移内容: 镜框静止外环 + 内部斜向双向取景箭头
            draw_circle_stroke(
                pm,
                cx,
                cy,
                5.8 * scale,
                [fg[0], fg[1], fg[2], 145],
                (1.25 * scale).max(1.1),
            );
            let d = 3.0 * scale;
            let mut pb = PathBuilder::new();
            pb.move_to(cx - d, cy);
            pb.line_to(cx + d, cy);
            pb.move_to(cx + d - 1.5 * scale, cy - 1.4 * scale);
            pb.line_to(cx + d, cy);
            pb.line_to(cx + d - 1.5 * scale, cy + 1.4 * scale);
            pb.move_to(cx - d + 1.5 * scale, cy - 1.4 * scale);
            pb.line_to(cx - d, cy);
            pb.line_to(cx - d + 1.5 * scale, cy + 1.4 * scale);
            if let Some(p) = pb.finish() {
                stroke_solid_path(pm, &p, fg, &stroke);
            }
        }
    }
}

pub(super) fn draw_crop_shape_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    idx: usize,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let w = (1.45 * scale).max(1.2);
    let shape = match idx {
        0 => {
            if let Some(r) = tiny_skia::Rect::from_xywh(
                cx - 5.6 * scale,
                cy - 4.4 * scale,
                11.2 * scale,
                8.8 * scale,
            ) {
                stroke_solid_path(
                    pm,
                    &PathBuilder::from_rect(r),
                    fg,
                    &Stroke {
                        width: w,
                        ..Stroke::default()
                    },
                );
            }
            return;
        }
        1 => {
            stroke_rounded_rect(
                pm,
                cx - 5.6 * scale,
                cy - 4.4 * scale,
                11.2 * scale,
                8.8 * scale,
                3.0 * scale,
                fg,
                w,
            );
            return;
        }
        2 => SelectionShape::Ellipse,
        3 => SelectionShape::Cloud,
        4 => SelectionShape::Stamp,
        _ => {
            draw_text_size_a_icon(pm, rect, 1, fg, scale);
            return;
        }
    };
    if let Some(path) = build_shape_path(&shape, 12.0 * scale, 9.6 * scale, scale) {
        let stroke = Stroke {
            width: w,
            ..Stroke::default()
        };
        let xform = Transform::from_translate(cx - 6.0 * scale, cy - 4.8 * scale);
        pm.stroke_path(&path, &solid_paint(fg, true), &stroke, xform, None);
    }
}

pub(super) fn draw_highlight_corner_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    rounded: bool,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let rad = if rounded { 4.2 * scale } else { 0.4 * scale };
    stroke_rounded_rect(
        pm,
        cx - 6.0 * scale,
        cy - 4.8 * scale,
        12.0 * scale,
        9.6 * scale,
        rad,
        fg,
        (1.55 * scale).max(1.3),
    );
}

pub(super) fn draw_highlight_radius_slider(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    radius_pt: f32,
    hovered: bool,
    scale: f32,
    theme: &PlatformTheme,
) {
    let pad = 7.0 * scale;
    let tx = rect.x as f32 + pad;
    let tw = (rect.w as f32 - pad * 2.0).max(16.0);
    let track_h = (3.4 * scale).max(2.0);
    let ty = rect.y as f32 + (rect.h as f32 - track_h) * 0.5;
    let span = (MAX_HIGHLIGHT_CORNER_RADIUS_PT - MIN_HIGHLIGHT_CORNER_RADIUS_PT).max(1.0);
    let frac = ((radius_pt - MIN_HIGHLIGHT_CORNER_RADIUS_PT) / span).clamp(0.0, 1.0);
    if let Some(bg_path) = rounded_rect_path(tx, ty, tw, track_h, track_h * 0.5) {
        fill_solid_path(pm, &bg_path, [255, 255, 255, 62]);
    }
    let active_w = (tw * frac).max(track_h);
    if frac > 0.015
        && let Some(act_path) = rounded_rect_path(tx, ty, active_w, track_h, track_h * 0.5)
    {
        fill_solid_path(pm, &act_path, theme.accent);
    }
    let knob_x = tx + tw * frac;
    let knob_y = rect.y as f32 + rect.h as f32 * 0.5;
    let knob_r = if hovered { 5.2 * scale } else { 4.6 * scale };
    draw_circle(
        pm,
        knob_x,
        knob_y + 0.75 * scale,
        knob_r + 1.0 * scale,
        [0, 0, 0, 110],
    );
    draw_circle(pm, knob_x, knob_y, knob_r, [255, 255, 255, 255]);
    if hovered {
        draw_circle_stroke(pm, knob_x, knob_y, knob_r, theme.accent, 1.15 * scale);
    }
}

pub(super) fn draw_sticker_pointer_toggle_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.45;
    let cy = rect.y as f32 + rect.h as f32 * 0.54;
    let r = 4.9 * scale;
    draw_circle_stroke(pm, cx, cy, r, fg, (1.45 * scale).max(1.2));
    // 右上三角形指针预览图标
    let tip_x = cx + r * 1.45;
    let tip_y = cy - r * 1.35;
    let mut pb = PathBuilder::new();
    pb.move_to(cx + r * 0.35, cy - r * 0.90);
    pb.line_to(tip_x, tip_y);
    pb.line_to(cx + r * 0.90, cy - r * 0.35);
    pb.close();
    if let Some(tri) = pb.finish() {
        fill_solid_path(pm, &tri, fg);
    }
}

pub(super) fn draw_highlight_outline_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    stroke_rounded_rect(
        pm,
        cx - 6.2 * scale,
        cy - 5.0 * scale,
        12.4 * scale,
        10.0 * scale,
        3.2 * scale,
        [fg[0], fg[1], fg[2], 125],
        (1.1 * scale).max(1.0),
    );
    fill_rounded_rect(
        pm,
        PhysicalRect {
            x: (cx - 4.0 * scale).round() as i32,
            y: (cy - 3.0 * scale).round() as i32,
            w: (8.0 * scale).round().max(3.0) as u32,
            h: (6.0 * scale).round().max(3.0) as u32,
        },
        2.0 * scale,
        fg,
    );
}

pub(super) fn draw_dim_level_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    idx: usize,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let r = 5.4 * scale;
    draw_circle_stroke(pm, cx, cy, r, fg, (1.35 * scale).max(1.2));
    // 用圆形高亮遮罩密度直观代表周边压暗轻/中/深三档
    let inner_r = match idx {
        0 => 1.8 * scale,
        1 => 3.1 * scale,
        _ => 4.3 * scale,
    };
    draw_circle(pm, cx, cy, inner_r, fg);
}

pub(super) fn draw_emoji_category_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    group_idx: usize,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let r = 5.4 * scale;
    let stroke = Stroke {
        width: (1.35 * scale).max(1.15),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    let mut pb = PathBuilder::new();
    match group_idx {
        0 => {
            // Smileys
            draw_circle_stroke(pm, cx, cy, r, fg, stroke.width);
            draw_circle(
                pm,
                cx - r * 0.34,
                cy - r * 0.18,
                (0.95 * scale).max(0.9),
                fg,
            );
            draw_circle(
                pm,
                cx + r * 0.34,
                cy - r * 0.18,
                (0.95 * scale).max(0.9),
                fg,
            );
            pb.move_to(cx - r * 0.44, cy + r * 0.18);
            pb.quad_to(cx, cy + r * 0.68, cx + r * 0.44, cy + r * 0.18);
        }
        1 => {
            // People
            draw_circle_stroke(pm, cx, cy - r * 0.36, r * 0.34, fg, stroke.width);
            pb.move_to(cx - r * 0.72, cy + r * 0.85);
            pb.cubic_to(
                cx - r * 0.72,
                cy + r * 0.2,
                cx + r * 0.72,
                cy + r * 0.2,
                cx + r * 0.72,
                cy + r * 0.85,
            );
        }
        2 => {
            // Animals (paw)
            draw_circle(pm, cx, cy + r * 0.28, r * 0.38, fg);
            draw_circle(pm, cx - r * 0.56, cy - r * 0.16, r * 0.19, fg);
            draw_circle(pm, cx - r * 0.20, cy - r * 0.46, r * 0.19, fg);
            draw_circle(pm, cx + r * 0.20, cy - r * 0.46, r * 0.19, fg);
            draw_circle(pm, cx + r * 0.56, cy - r * 0.16, r * 0.19, fg);
            return;
        }
        3 => {
            // Food (cup)
            pb.move_to(cx - r * 0.62, cy - r * 0.25);
            pb.line_to(cx - r * 0.48, cy + r * 0.68);
            pb.line_to(cx + r * 0.38, cy + r * 0.68);
            pb.line_to(cx + r * 0.52, cy - r * 0.25);
            pb.close();
            pb.move_to(cx + r * 0.48, cy - r * 0.05);
            pb.cubic_to(
                cx + r * 0.92,
                cy - r * 0.05,
                cx + r * 0.92,
                cy + r * 0.45,
                cx + r * 0.42,
                cy + r * 0.45,
            );
        }
        4 => {
            // Travel (globe)
            draw_circle_stroke(pm, cx, cy, r, fg, stroke.width);
            pb.move_to(cx - r, cy);
            pb.line_to(cx + r, cy);
            pb.move_to(cx, cy - r);
            pb.line_to(cx, cy + r);
        }
        5 => {
            // Activities (star/trophy)
            draw_circle_stroke(pm, cx, cy, r, fg, stroke.width);
            pb.move_to(cx - r * 0.72, cy - r * 0.66);
            pb.quad_to(cx, cy, cx - r * 0.72, cy + r * 0.66);
            pb.move_to(cx + r * 0.72, cy - r * 0.66);
            pb.quad_to(cx, cy, cx + r * 0.72, cy + r * 0.66);
        }
        6 => {
            // Objects (lightbulb)
            draw_circle_stroke(pm, cx, cy - r * 0.16, r * 0.56, fg, stroke.width);
            pb.move_to(cx - r * 0.26, cy + r * 0.58);
            pb.line_to(cx + r * 0.26, cy + r * 0.58);
            pb.move_to(cx - r * 0.20, cy + r * 0.85);
            pb.line_to(cx + r * 0.20, cy + r * 0.85);
        }
        7 => {
            // Symbols (#)
            pb.move_to(cx - r * 0.28, cy - r * 0.72);
            pb.line_to(cx - r * 0.42, cy + r * 0.72);
            pb.move_to(cx + r * 0.36, cy - r * 0.72);
            pb.line_to(cx + r * 0.22, cy + r * 0.72);
            pb.move_to(cx - r * 0.72, cy - r * 0.24);
            pb.line_to(cx + r * 0.72, cy - r * 0.24);
            pb.move_to(cx - r * 0.72, cy + r * 0.28);
            pb.line_to(cx + r * 0.72, cy + r * 0.28);
        }
        _ => {
            // Flags
            pb.move_to(cx - r * 0.55, cy + r * 0.85);
            pb.line_to(cx - r * 0.55, cy - r * 0.78);
            pb.line_to(cx + r * 0.68, cy - r * 0.55);
            pb.line_to(cx + r * 0.42, cy - r * 0.10);
            pb.line_to(cx - r * 0.55, cy + r * 0.05);
        }
    }
    if let Some(p) = pb.finish() {
        stroke_solid_path(pm, &p, fg, &stroke);
    }
}

pub(super) fn draw_color_swatch(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    color: [u8; 4],
    is_selected: bool,
    is_hovered: bool,
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let r = (rect.w as f32) * 0.35;
    let luma =
        0.299 * f32::from(color[0]) + 0.587 * f32::from(color[1]) + 0.114 * f32::from(color[2]);

    draw_circle(pm, cx, cy, r, color);
    // 深/炭黑等低亮度色块始终自带半透白细边, 防止与深色半透明面板融为一体
    let inner_rim = if luma < 72.0 {
        [255, 255, 255, 190]
    } else {
        [255, 255, 255, 72]
    };
    draw_circle_stroke(pm, cx, cy, r, inner_rim, 1.25 * scale);

    if is_selected {
        draw_circle_stroke(
            pm,
            cx,
            cy,
            r + 2.6 * scale,
            [255, 255, 255, 245],
            1.6 * scale,
        );
    } else if is_hovered {
        draw_circle_stroke(
            pm,
            cx,
            cy,
            r + 2.4 * scale,
            [255, 255, 255, 125],
            1.2 * scale,
        );
    }
}

pub(super) fn draw_toolbar_divider(
    pm: &mut PixmapMut<'_>,
    origin: PhysicalPx,
    (dx, y1, y2): (i32, i32, i32),
    scale: f32,
    theme: &PlatformTheme,
) {
    fill_rect(
        pm,
        PhysicalRect {
            x: dx - origin.x,
            y: y1 - origin.y,
            w: (scale.round() as u32).max(1),
            h: u32::try_from((y2 - y1).max(1)).unwrap_or(1),
        },
        theme.divider,
    );
}

pub(super) fn pill_state_color(
    active: bool,
    is_hovered: bool,
    theme: &PlatformTheme,
) -> Option<[u8; 4]> {
    if active {
        Some(theme.accent)
    } else if is_hovered {
        Some(theme.hover_fill)
    } else {
        None
    }
}

pub(super) fn draw_popover_notch(
    pm: &mut PixmapMut<'_>,
    sub_rect: PhysicalRect,
    anchor_cx: i32,
    sub_below: bool,
    scale: f32,
    theme: &PlatformTheme,
) {
    let half_base = 5.5 * scale;
    let tip_h = 5.0 * scale;
    let cx = (anchor_cx as f32).clamp(
        sub_rect.x as f32 + half_base + 10.0 * scale,
        (sub_rect.x + i32::try_from(sub_rect.w).unwrap_or(0)) as f32 - half_base - 10.0 * scale,
    );
    let mut pb = PathBuilder::new();
    if sub_below {
        let base_y = sub_rect.y as f32 + 0.5;
        pb.move_to(cx - half_base, base_y);
        pb.line_to(cx, base_y - tip_h);
        pb.line_to(cx + half_base, base_y);
    } else {
        let base_y = (sub_rect.y + i32::try_from(sub_rect.h).unwrap_or(0)) as f32 - 0.5;
        pb.move_to(cx - half_base, base_y);
        pb.line_to(cx, base_y + tip_h);
        pb.line_to(cx + half_base, base_y);
    }
    pb.close();
    if let Some(path) = pb.finish() {
        let notch_color = [
            theme.sub_panel_tint[0],
            theme.sub_panel_tint[1],
            theme.sub_panel_tint[2],
            235,
        ];
        fill_solid_path(pm, &path, notch_color);
    }
}

pub(super) fn draw_button_icon(
    pm: &mut PixmapMut<'_>,
    r: PhysicalRect,
    btn: ToolbarButton,
    fg: [u8; 4],
    scale: f32,
    external_names: &[String],
) {
    let cx = r.x as f32 + r.w as f32 * 0.5;
    let cy = r.y as f32 + r.h as f32 * 0.5;
    if btn == ToolbarButton::Mosaic {
        let cell = (3.6 * scale).round().max(3.0) as u32;
        let gap = (1.6 * scale).round().max(1.0) as i32;
        let ci = i32::try_from(cell).unwrap_or(3);
        let total = ci * 3 + gap * 2;
        let x0 = (cx - total as f32 * 0.5).round() as i32;
        let y0 = (cy - total as f32 * 0.5).round() as i32;
        for row in 0..3_i32 {
            for col in 0..3_i32 {
                let c = if (row + col) % 2 == 0 {
                    fg
                } else {
                    [fg[0], fg[1], fg[2], 96]
                };
                fill_rounded_rect(
                    pm,
                    PhysicalRect {
                        x: x0 + col * (ci + gap),
                        y: y0 + row * (ci + gap),
                        w: cell,
                        h: cell,
                    },
                    (0.9 * scale).max(0.5),
                    c,
                );
            }
        }
        return;
    }

    if let ToolbarButton::External(idx) = btn {
        let badge_r = PhysicalRect {
            x: r.x + (6.0 * scale).round() as i32,
            y: r.y + (5.0 * scale).round() as i32,
            w: r.w.saturating_sub((12.0 * scale).round() as u32),
            h: r.h.saturating_sub((10.0 * scale).round() as u32),
        };
        stroke_rounded_rect(
            pm,
            badge_r.x as f32,
            badge_r.y as f32,
            badge_r.w as f32,
            badge_r.h as f32,
            4.5 * scale,
            [fg[0], fg[1], fg[2], 145],
            1.3 * scale,
        );
        let glyph = external_names
            .get(idx)
            .and_then(|s| s.chars().next())
            .unwrap_or('P')
            .to_ascii_uppercase()
            .to_string();
        draw_centered_text(pm, badge_r, &glyph, 11.0 * scale, fg, true);
        return;
    }

    let d = 6.5 * scale;
    let stroke = Stroke {
        width: (1.75 * scale).max(1.5),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    let mut pb = PathBuilder::new();
    match btn {
        ToolbarButton::Select => {
            // 经典斜向选择指针图标
            pb.move_to(cx - d * 0.55, cy - d * 0.85);
            pb.line_to(cx - d * 0.55, cy + d * 0.72);
            pb.line_to(cx - d * 0.08, cy + d * 0.28);
            pb.line_to(cx + d * 0.25, cy + d * 0.88);
            pb.line_to(cx + d * 0.48, cy + d * 0.76);
            pb.line_to(cx + d * 0.14, cy + d * 0.18);
            pb.line_to(cx + d * 0.68, cy + d * 0.18);
            pb.close();
        }
        ToolbarButton::Shape => {
            // 几何叠层图标 (方 + 圆重叠轮廓, 代表多形状透明裁剪)
            if let Some(r_path) = rounded_rect_path(
                cx - d * 0.85,
                cy - d * 0.85,
                d * 1.05,
                d * 1.05,
                2.2 * scale,
            ) {
                stroke_solid_path(pm, &r_path, fg, &stroke);
            }
            draw_circle_stroke(
                pm,
                cx + d * 0.28,
                cy + d * 0.28,
                d * 0.56,
                fg,
                (1.75 * scale).max(1.5),
            );
            return;
        }
        ToolbarButton::Highlight => {
            // 聚光太阳图标 (中心亮点 + 8 向射线)
            draw_circle(pm, cx, cy, d * 0.36, fg);
            for i in 0..8 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_4;
                let (sa, ca) = ang.sin_cos();
                pb.move_to(cx + ca * d * 0.58, cy + sa * d * 0.58);
                pb.line_to(cx + ca * d * 0.88, cy + sa * d * 0.88);
            }
        }
        ToolbarButton::Arrow => {
            let sx = cx - d * 0.85;
            let sy = cy + d * 0.85;
            let ex = cx + d * 0.85;
            let ey = cy - d * 0.85;
            pb.move_to(sx, sy);
            pb.line_to(ex, ey);
            pb.move_to(ex - d * 0.72, ey);
            pb.line_to(ex, ey);
            pb.line_to(ex, ey + d * 0.72);
        }
        ToolbarButton::ShapeAnnotate => {
            if let Some(r_path) = rounded_rect_path(
                cx - d * 0.78,
                cy - d * 0.62,
                d * 1.56,
                d * 1.24,
                2.0 * scale,
            ) {
                stroke_solid_path(pm, &r_path, fg, &stroke);
            }
            return;
        }
        ToolbarButton::Marker => {
            // 荧光马克笔斜切笔头 + 底部高亮彩带轮廓
            pb.move_to(cx - d * 0.52, cy + d * 0.28);
            pb.line_to(cx + d * 0.22, cy - d * 0.72);
            pb.line_to(cx + d * 0.68, cy - d * 0.36);
            pb.line_to(cx - d * 0.06, cy + d * 0.62);
            pb.close();
            pb.move_to(cx - d * 0.80, cy + d * 0.78);
            pb.line_to(cx + d * 0.76, cy + d * 0.78);
        }
        ToolbarButton::Counter => {
            draw_circle_stroke(pm, cx, cy, d * 0.82, fg, (1.65 * scale).max(1.4));
            let ch_rect = PhysicalRect {
                x: r.x,
                y: r.y + (0.5 * scale).round() as i32,
                w: r.w,
                h: r.h,
            };
            draw_centered_text(pm, ch_rect, "1", 9.8 * scale, fg, true);
            return;
        }
        ToolbarButton::Backdrop => {
            if let Some(outer) = rounded_rect_path(
                cx - d * 0.86,
                cy - d * 0.78,
                d * 1.72,
                d * 1.56,
                2.6 * scale,
            ) {
                stroke_solid_path(pm, &outer, [fg[0], fg[1], fg[2], 145], &stroke);
            }
            if let Some(inner) = rounded_rect_path(
                cx - d * 0.46,
                cy - d * 0.40,
                d * 0.92,
                d * 0.80,
                1.6 * scale,
            ) {
                fill_solid_path(pm, &inner, fg);
            }
            return;
        }
        ToolbarButton::Aspect => {
            // 裁切/宽高比互锁折角图标
            pb.move_to(cx - d * 0.58, cy - d * 0.90);
            pb.line_to(cx - d * 0.58, cy + d * 0.58);
            pb.line_to(cx + d * 0.90, cy + d * 0.58);
            pb.move_to(cx - d * 0.90, cy - d * 0.52);
            pb.line_to(cx + d * 0.52, cy - d * 0.52);
            pb.line_to(cx + d * 0.52, cy + d * 0.90);
        }
        ToolbarButton::PixelSnap => {
            // 四角向内吸附箭头瞄准中心小图标
            if let Some(core) = rounded_rect_path(
                cx - d * 0.28,
                cy - d * 0.28,
                d * 0.56,
                d * 0.56,
                1.4 * scale,
            ) {
                fill_solid_path(pm, &core, fg);
            }
            pb.move_to(cx, cy - d * 0.94);
            pb.line_to(cx, cy - d * 0.52);
            pb.move_to(cx, cy + d * 0.94);
            pb.line_to(cx, cy + d * 0.52);
            pb.move_to(cx - d * 0.94, cy);
            pb.line_to(cx - d * 0.52, cy);
            pb.move_to(cx + d * 0.94, cy);
            pb.line_to(cx + d * 0.52, cy);
        }
        ToolbarButton::Text => {
            pb.move_to(cx - d * 0.66, cy - d * 0.72);
            pb.line_to(cx + d * 0.66, cy - d * 0.72);
            pb.move_to(cx, cy - d * 0.72);
            pb.line_to(cx, cy + d * 0.78);
            pb.move_to(cx - d * 0.28, cy + d * 0.78);
            pb.line_to(cx + d * 0.28, cy + d * 0.78);
        }
        ToolbarButton::Sticker => {
            draw_circle_stroke(pm, cx, cy, d * 0.78, fg, (1.65 * scale).max(1.4));
            draw_circle(pm, cx, cy + d * 0.36, (1.1 * scale).max(1.1), fg);
            pb.move_to(cx, cy - d * 0.42);
            pb.line_to(cx, cy + d * 0.08);
        }
        ToolbarButton::Emoji => {
            draw_circle_stroke(pm, cx, cy, d * 0.80, fg, (1.65 * scale).max(1.4));
            draw_circle(
                pm,
                cx - d * 0.28,
                cy - d * 0.16,
                (1.15 * scale).max(1.1),
                fg,
            );
            draw_circle(
                pm,
                cx + d * 0.28,
                cy - d * 0.16,
                (1.15 * scale).max(1.1),
                fg,
            );
            pb.move_to(cx - d * 0.36, cy + d * 0.16);
            pb.quad_to(cx, cy + d * 0.60, cx + d * 0.36, cy + d * 0.16);
        }
        ToolbarButton::Loupe => {
            let lc = cx - d * 0.16;
            let lcy = cy - d * 0.16;
            let lr = d * 0.62;
            draw_circle_stroke(pm, lc, lcy, lr, fg, (1.75 * scale).max(1.5));
            let diag = lr * 0.707;
            pb.move_to(lc + diag, lcy + diag);
            pb.line_to(cx + d * 0.86, cy + d * 0.86);
            pb.move_to(lc - lr * 0.42, lcy);
            pb.line_to(lc + lr * 0.42, lcy);
            pb.move_to(lc, lcy - lr * 0.42);
            pb.line_to(lc, lcy + lr * 0.42);
        }
        ToolbarButton::Ocr => {
            // 四角取景框 + 居中识别字形 T (类似 Apple text.viewfinder)
            let b = d * 0.82;
            let arm = d * 0.34;
            pb.move_to(cx - b, cy - b + arm);
            pb.line_to(cx - b, cy - b);
            pb.line_to(cx - b + arm, cy - b);
            pb.move_to(cx + b - arm, cy - b);
            pb.line_to(cx + b, cy - b);
            pb.line_to(cx + b, cy - b + arm);
            pb.move_to(cx - b, cy + b - arm);
            pb.line_to(cx - b, cy + b);
            pb.line_to(cx - b + arm, cy + b);
            pb.move_to(cx + b - arm, cy + b);
            pb.line_to(cx + b, cy + b);
            pb.line_to(cx + b, cy + b - arm);
            pb.move_to(cx - d * 0.34, cy - d * 0.28);
            pb.line_to(cx + d * 0.34, cy - d * 0.28);
            pb.move_to(cx, cy - d * 0.28);
            pb.line_to(cx, cy + d * 0.36);
        }
        ToolbarButton::Scroll => {
            // 纵向双向长图滚动指示: 上下箭头 + 居中长页条纹
            pb.move_to(cx - d * 0.34, cy - d * 0.52);
            pb.line_to(cx, cy - d * 0.88);
            pb.line_to(cx + d * 0.34, cy - d * 0.52);
            pb.move_to(cx, cy - d * 0.86);
            pb.line_to(cx, cy + d * 0.86);
            pb.move_to(cx - d * 0.34, cy + d * 0.52);
            pb.line_to(cx, cy + d * 0.88);
            pb.line_to(cx + d * 0.34, cy + d * 0.52);
            pb.move_to(cx - d * 0.55, cy - d * 0.14);
            pb.line_to(cx + d * 0.55, cy - d * 0.14);
            pb.move_to(cx - d * 0.42, cy + d * 0.16);
            pb.line_to(cx + d * 0.42, cy + d * 0.16);
        }
        ToolbarButton::Pin => {
            pb.move_to(cx - d * 0.2, cy - d * 0.85);
            pb.line_to(cx + d * 0.82, cy + d * 0.17);
            pb.move_to(cx - d * 0.05, cy - d * 0.68);
            pb.line_to(cx - d * 0.42, cy - d * 0.05);
            pb.line_to(cx - d * 0.78, cy + d * 0.05);
            pb.line_to(cx - d * 0.05, cy + d * 0.78);
            pb.line_to(cx + d * 0.05, cy + d * 0.42);
            pb.line_to(cx + d * 0.68, cy + d * 0.05);
            pb.move_to(cx - d * 0.42, cy + d * 0.42);
            pb.line_to(cx - d * 0.88, cy + d * 0.88);
        }
        ToolbarButton::Undo => {
            pb.move_to(cx - d * 0.85, cy - d * 0.15);
            pb.line_to(cx + d * 0.3, cy - d * 0.15);
            pb.quad_to(cx + d * 0.9, cy - d * 0.15, cx + d * 0.9, cy + d * 0.42);
            pb.quad_to(cx + d * 0.9, cy + d * 0.88, cx + d * 0.15, cy + d * 0.88);
            pb.move_to(cx - d * 0.35, cy - d * 0.6);
            pb.line_to(cx - d * 0.88, cy - d * 0.15);
            pb.line_to(cx - d * 0.35, cy + d * 0.3);
        }
        ToolbarButton::Redo => {
            pb.move_to(cx + d * 0.85, cy - d * 0.15);
            pb.line_to(cx - d * 0.3, cy - d * 0.15);
            pb.quad_to(cx - d * 0.9, cy - d * 0.15, cx - d * 0.9, cy + d * 0.42);
            pb.quad_to(cx - d * 0.9, cy + d * 0.88, cx - d * 0.15, cy + d * 0.88);
            pb.move_to(cx + d * 0.35, cy - d * 0.6);
            pb.line_to(cx + d * 0.88, cy - d * 0.15);
            pb.line_to(cx + d * 0.35, cy + d * 0.3);
        }
        ToolbarButton::Save => {
            pb.move_to(cx, cy - d * 0.85);
            pb.line_to(cx, cy + d * 0.3);
            pb.move_to(cx - d * 0.45, cy - d * 0.12);
            pb.line_to(cx, cy + d * 0.35);
            pb.line_to(cx + d * 0.45, cy - d * 0.12);
            pb.move_to(cx - d * 0.88, cy + d * 0.35);
            pb.line_to(cx - d * 0.88, cy + d * 0.8);
            pb.line_to(cx + d * 0.88, cy + d * 0.8);
            pb.line_to(cx + d * 0.88, cy + d * 0.35);
        }
        ToolbarButton::SaveOptimized => {
            // 向内挤压双箭头 + 中心压扁平面: 直观表意无损压缩优化后保存
            pb.move_to(cx - d * 0.78, cy);
            pb.line_to(cx + d * 0.78, cy);
            pb.move_to(cx, cy - d * 0.88);
            pb.line_to(cx, cy - d * 0.24);
            pb.move_to(cx - d * 0.34, cy - d * 0.56);
            pb.line_to(cx, cy - d * 0.22);
            pb.line_to(cx + d * 0.34, cy - d * 0.56);
            pb.move_to(cx, cy + d * 0.88);
            pb.line_to(cx, cy + d * 0.24);
            pb.move_to(cx - d * 0.34, cy + d * 0.56);
            pb.line_to(cx, cy + d * 0.22);
            pb.line_to(cx + d * 0.34, cy + d * 0.56);
        }
        ToolbarButton::Cancel => {
            pb.move_to(cx - d * 0.62, cy - d * 0.62);
            pb.line_to(cx + d * 0.62, cy + d * 0.62);
            pb.move_to(cx + d * 0.62, cy - d * 0.62);
            pb.line_to(cx - d * 0.62, cy + d * 0.62);
        }
        ToolbarButton::Copy => {
            pb.move_to(cx - d * 0.72, cy + d * 0.05);
            pb.line_to(cx - d * 0.15, cy + d * 0.62);
            pb.line_to(cx + d * 0.82, cy - d * 0.55);
        }
        ToolbarButton::Mosaic | ToolbarButton::External(_) => unreachable!(),
    }
    if let Some(p) = pb.finish() {
        stroke_solid_path(pm, &p, fg, &stroke);
    }
}

pub(super) fn draw_marker_text_snap_icon(
    pm: &mut PixmapMut<'_>,
    rect: PhysicalRect,
    marker_color: [u8; 4],
    active: bool,
    fg: [u8; 4],
    scale: f32,
) {
    let cx = rect.x as f32 + rect.w as f32 * 0.5;
    let cy = rect.y as f32 + rect.h as f32 * 0.5;
    let bar_w = 15.0 * scale;
    let bar_h = 7.5 * scale;
    let bar_x = cx - bar_w * 0.5;
    let bar_y = cy - bar_h * 0.5 + 0.6 * scale;
    let bar_alpha = if active { 145 } else { 68 };
    if let Some(path) = rounded_rect_path(bar_x, bar_y, bar_w, bar_h, (2.2 * scale).max(1.5)) {
        fill_solid_path(
            pm,
            &path,
            [marker_color[0], marker_color[1], marker_color[2], bar_alpha],
        );
    }

    let mut pb = PathBuilder::new();
    let dx = 3.6 * scale;
    let top_y = cy - 4.4 * scale;
    let bot_y = cy + 4.0 * scale;
    let bar_mid_y = cy + 1.0 * scale;
    pb.move_to(cx - dx, bot_y);
    pb.line_to(cx, top_y);
    pb.line_to(cx + dx, bot_y);
    pb.move_to(cx - dx * 0.58, bar_mid_y);
    pb.line_to(cx + dx * 0.58, bar_mid_y);
    if let Some(path) = pb.finish() {
        let stroke = Stroke {
            width: (1.5 * scale).max(1.2),
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        stroke_solid_path(pm, &path, fg, &stroke);
    }
}

pub(super) fn draw_circle(pm: &mut PixmapMut<'_>, cx: f32, cy: f32, r: f32, color: [u8; 4]) {
    if let Some(path) = PathBuilder::from_circle(cx, cy, r) {
        fill_solid_path(pm, &path, color);
    }
}

pub(super) fn draw_circle_stroke(
    pm: &mut PixmapMut<'_>,
    cx: f32,
    cy: f32,
    r: f32,
    color: [u8; 4],
    width: f32,
) {
    if let Some(path) = PathBuilder::from_circle(cx, cy, r) {
        let stroke = Stroke {
            width,
            ..Stroke::default()
        };
        stroke_solid_path(pm, &path, color, &stroke);
    }
}
