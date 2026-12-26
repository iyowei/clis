use super::*;

#[allow(clippy::too_many_lines)]
pub(super) fn draw_toolbar(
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
    let Some(main_rect) = state.toolbar.main_rect.map(shift) else {
        return;
    };
    draw_panel_chrome(pm, main_rect, theme.toolbar_radius_pt * scale, theme, true);

    for &div in &state.toolbar.dividers_x {
        draw_toolbar_divider(pm, origin, div, scale, theme);
    }

    if let Some(sub_rect) = state.toolbar.sub_rect.map(shift) {
        draw_panel_chrome(pm, sub_rect, theme.sub_radius_pt * scale, theme, true);
        draw_popover_notch(
            pm,
            sub_rect,
            state.toolbar.anchor_center_x - origin.x,
            state.toolbar.sub_placed_below,
            scale,
            theme,
        );
        for &div in &state.toolbar.sub_dividers_x {
            draw_toolbar_divider(pm, origin, div, scale, theme);
        }
    }

    draw_aspect_chrome(pm, state, scale, theme, origin);

    let v3 = V3UiStrings::for_locale(state.locale);

    for item in &state.toolbar.boxes {
        let is_hovered = state.hovered_toolbar == Some(item.hit);
        let rect = shift(item.rect);
        match item.hit {
            ToolbarHit::Button(btn) => {
                let is_active = matches!(
                    (btn, state.active_tool),
                    (ToolbarButton::Select, Some(ActiveTool::Select))
                        | (ToolbarButton::Shape, Some(ActiveTool::Shape))
                        | (ToolbarButton::Arrow, Some(ActiveTool::Arrow))
                        | (
                            ToolbarButton::ShapeAnnotate,
                            Some(ActiveTool::ShapeAnnotate)
                        )
                        | (ToolbarButton::Marker, Some(ActiveTool::Marker))
                        | (ToolbarButton::Counter, Some(ActiveTool::Counter))
                        | (ToolbarButton::Text, Some(ActiveTool::Text))
                        | (ToolbarButton::Sticker, Some(ActiveTool::Sticker))
                        | (ToolbarButton::Emoji, Some(ActiveTool::Emoji))
                        | (ToolbarButton::Mosaic, Some(ActiveTool::Mosaic))
                        | (ToolbarButton::Highlight, Some(ActiveTool::Highlight))
                        | (ToolbarButton::Loupe, Some(ActiveTool::Loupe))
                        | (ToolbarButton::Backdrop, Some(ActiveTool::Backdrop))
                        | (ToolbarButton::Aspect, Some(ActiveTool::Aspect))
                ) || (btn == ToolbarButton::Backdrop
                    && state.backdrop_style != BackdropStyle::None)
                    || (btn == ToolbarButton::Aspect
                        && state.aspect_preset != AspectRatioPreset::Freeform);
                let enabled = match btn {
                    ToolbarButton::Undo => state.can_undo,
                    ToolbarButton::Redo => state.can_redo,
                    _ => true,
                };
                if is_active {
                    fill_rounded_rect(pm, rect, theme.button_radius_pt * scale, theme.accent);
                } else if btn == ToolbarButton::Copy {
                    let c = if is_hovered {
                        [52, 219, 98, 255]
                    } else {
                        theme.confirm
                    };
                    fill_rounded_rect(pm, rect, theme.button_radius_pt * scale, c);
                } else if is_hovered && enabled {
                    fill_rounded_rect(pm, rect, theme.button_radius_pt * scale, theme.hover_fill);
                }
                let fg = if !enabled {
                    theme.icon_disabled
                } else if btn == ToolbarButton::Cancel && is_hovered {
                    theme.danger
                } else {
                    theme.icon_fg
                };
                draw_button_icon(pm, rect, btn, fg, scale, state.external_names);
            }
            ToolbarHit::ArrowStyleKind(st) => {
                if let Some(bg) = pill_state_color(state.arrow_style == st, is_hovered, theme) {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_arrow_style_icon(pm, rect, st, theme.icon_fg, scale);
            }
            ToolbarHit::ArrowColor(idx) | ToolbarHit::ToolColor(idx) => {
                let active_idx = match item.hit {
                    ToolbarHit::ArrowColor(_) => state.arrow_color_idx,
                    _ => match state.active_tool {
                        Some(ActiveTool::ShapeAnnotate) => state.shape_color_idx,
                        Some(ActiveTool::Marker) => state.marker_color_idx,
                        Some(ActiveTool::Counter) => state.counter_color_idx,
                        Some(ActiveTool::Text) => state.text_color_idx,
                        Some(ActiveTool::Sticker) => state.sticker_color_idx,
                        _ => state.arrow_color_idx,
                    },
                };
                if let Some(&c) = ARROW_PALETTE.get(idx) {
                    draw_color_swatch(pm, rect, c, idx == active_idx, is_hovered, scale);
                }
            }
            ToolbarHit::ArrowWidth(idx)
            | ToolbarHit::ShapeBoxWidth(idx)
            | ToolbarHit::MarkerWidth(idx) => {
                let active_w = match item.hit {
                    ToolbarHit::ArrowWidth(_) => state.arrow_width_idx,
                    ToolbarHit::ShapeBoxWidth(_) => state.shape_width_idx,
                    _ => state.marker_width_idx,
                };
                if let Some(bg) = pill_state_color(active_w == Some(idx), is_hovered, theme) {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                let cx = rect.x as f32 + rect.w as f32 * 0.5;
                let cy = rect.y as f32 + rect.h as f32 * 0.5;
                let dot_r = ((idx + 1) as f32 * 1.8 * scale).round().max(2.0);
                draw_circle(pm, cx, cy, dot_r, theme.icon_fg);
            }
            ToolbarHit::ArrowFreeWidth
            | ToolbarHit::ShapeBoxFreeWidth
            | ToolbarHit::MarkerFreeWidth => {
                let (is_free, stroke_pt, max_pt) = match item.hit {
                    ToolbarHit::ArrowFreeWidth => {
                        (state.arrow_width_idx.is_none(), state.arrow_stroke_pt, 18.0)
                    }
                    ToolbarHit::ShapeBoxFreeWidth => {
                        (state.shape_width_idx.is_none(), state.shape_stroke_pt, 18.0)
                    }
                    _ => (
                        state.marker_width_idx.is_none(),
                        state.marker_width_pt,
                        48.0,
                    ),
                };
                let bg =
                    pill_state_color(is_free, is_hovered, theme).unwrap_or([255, 255, 255, 16]);
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let dot_cx = rect.x as f32 + 12.0 * scale;
                let dot_cy = rect.y as f32 + rect.h as f32 * 0.5;
                let dot_r = ((stroke_pt / max_pt).clamp(0.14, 1.0) * 6.8 * scale).max(1.8);
                draw_circle(pm, dot_cx, dot_cy, dot_r, theme.icon_fg);
                let num = format_compact_pt(stroke_pt);
                let num_rect = PhysicalRect {
                    x: rect.x + (20.0 * scale).round() as i32,
                    y: rect.y,
                    w: rect.w.saturating_sub((22.0 * scale).round() as u32),
                    h: rect.h,
                };
                draw_centered_text(pm, num_rect, &num, 10.0 * scale, theme.icon_fg, true);
            }
            ToolbarHit::MarkerStyleMode(st) => {
                if let Some(bg) = pill_state_color(state.marker_style == st, is_hovered, theme) {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_marker_style_icon(pm, rect, st, theme.icon_fg, scale);
            }
            ToolbarHit::MarkerTextSnap => {
                let bg = pill_state_color(state.marker_text_snap, is_hovered, theme)
                    .unwrap_or([255, 255, 255, 16]);
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let marker_col = ARROW_PALETTE
                    .get(state.marker_color_idx)
                    .copied()
                    .unwrap_or(ARROW_PALETTE[0]);
                draw_marker_text_snap_icon(
                    pm,
                    rect,
                    marker_col,
                    state.marker_text_snap,
                    theme.icon_fg,
                    scale,
                );
            }
            ToolbarHit::ShapeBoxKind(kind) => {
                if let Some(bg) = pill_state_color(state.shape_kind_box == kind, is_hovered, theme)
                {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_shape_box_kind_icon(pm, rect, kind, theme.icon_fg, scale);
            }
            ToolbarHit::ShapeBoxFilled(filled) => {
                if let Some(bg) = pill_state_color(state.shape_filled == filled, is_hovered, theme)
                {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_shape_fill_toggle_icon(pm, rect, filled, theme.icon_fg, scale);
            }
            ToolbarHit::CounterDec | ToolbarHit::CounterInc => {
                let bg = if is_hovered {
                    theme.hover_fill
                } else {
                    [255, 255, 255, 16]
                };
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let sym = if item.hit == ToolbarHit::CounterDec {
                    "−"
                } else {
                    "+"
                };
                draw_centered_text(pm, rect, sym, 12.0 * scale, theme.icon_fg, true);
            }
            ToolbarHit::CounterValuePill => {
                let bg = pill_state_color(true, is_hovered, theme).unwrap_or([255, 255, 255, 24]);
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let txt = format!("#{}", state.counter_next_number);
                draw_centered_text(pm, rect, &txt, 10.5 * scale, theme.icon_fg, true);
            }
            ToolbarHit::CounterSize(idx) => {
                if let Some(bg) =
                    pill_state_color(state.counter_size_idx == Some(idx), is_hovered, theme)
                {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                let cx = rect.x as f32 + rect.w as f32 * 0.5;
                let cy = rect.y as f32 + rect.h as f32 * 0.5;
                let r = ((idx + 1) as f32 * 2.0 * scale).clamp(2.4, 7.2);
                draw_circle(pm, cx, cy, r, theme.icon_fg);
            }
            ToolbarHit::BackdropStyle(st) => {
                draw_backdrop_swatch(pm, rect, st, state.backdrop_style == st, is_hovered, scale);
            }
            ToolbarHit::BackdropPadStep(delta) => {
                let bg = if is_hovered {
                    theme.hover_fill
                } else {
                    [255, 255, 255, 16]
                };
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let sym = if delta < 0 { "−" } else { "+" };
                draw_centered_text(pm, rect, sym, 12.0 * scale, theme.icon_fg, true);
            }
            ToolbarHit::BackdropRadiusToggle => {
                let active = state.backdrop_corner_radius_pt >= 1.0;
                if let Some(bg) = pill_state_color(active, is_hovered, theme) {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_highlight_corner_icon(pm, rect, active, theme.icon_fg, scale);
            }
            ToolbarHit::AspectWidthField
            | ToolbarHit::AspectHeightField
            | ToolbarHit::AspectSwap
            | ToolbarHit::AspectDropdownToggle
            | ToolbarHit::AspectPresetItem(_) => {
                draw_aspect_hit_item(pm, rect, item.hit, state, is_hovered, scale, theme);
            }
            ToolbarHit::TextStyleMode(st) => {
                if let Some(bg) = pill_state_color(state.text_style == st, is_hovered, theme) {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_text_style_icon(pm, rect, st, theme.icon_fg, scale);
            }
            ToolbarHit::TextFontSize(idx) => {
                if let Some(bg) =
                    pill_state_color(state.text_size_idx == Some(idx), is_hovered, theme)
                {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_text_size_a_icon(pm, rect, idx, theme.icon_fg, scale);
            }
            ToolbarHit::TextFreeSize => {
                let bg = pill_state_color(state.text_size_idx.is_none(), is_hovered, theme)
                    .unwrap_or([255, 255, 255, 16]);
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let num = format!("{}pt", state.text_font_pt.round() as i32);
                draw_centered_text(pm, rect, &num, 10.0 * scale, theme.icon_fg, true);
            }
            ToolbarHit::StickerCallout(kind) => {
                let active = state.sticker_kind == kind;
                if let Some(bg) = pill_state_color(active, is_hovered, theme) {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_callout_badge_icon(pm, rect, kind, theme.icon_fg, scale);
            }
            ToolbarHit::StickerPointerToggle => {
                if let Some(bg) = pill_state_color(state.sticker_pointer_mode, is_hovered, theme) {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_sticker_pointer_toggle_icon(pm, rect, theme.icon_fg, scale);
            }
            ToolbarHit::EmojiPickerToggle => {
                let bg = pill_state_color(state.emoji_picker_open, is_hovered, theme)
                    .unwrap_or([255, 255, 255, 20]);
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let em_cx = rect.x as f32 + (rect.w as f32) * 0.36;
                let em_cy = rect.y as f32 + (rect.h as f32) * 0.5;
                render_emoji_sticker(
                    pm,
                    CanvasLocalPt { x: em_cx, y: em_cy },
                    (rect.h as f32) * 0.82,
                    state.emoji_selected,
                );
                // 向下小三角指示器 (表明点击可展开/收起全部 Unicode Emoji 选择器)
                let ch_x = rect.x as f32 + (rect.w as f32) * 0.76;
                let ch_y = rect.y as f32 + (rect.h as f32) * 0.52;
                let d = 2.6 * scale;
                let mut pb = PathBuilder::new();
                pb.move_to(ch_x - d, ch_y - d * 0.5);
                pb.line_to(ch_x, ch_y + d * 0.6);
                pb.line_to(ch_x + d, ch_y - d * 0.5);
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
            ToolbarHit::EmojiSize(idx) => {
                if let Some(bg) =
                    pill_state_color(state.emoji_size_idx == Some(idx), is_hovered, theme)
                {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                let cx = rect.x as f32 + rect.w as f32 * 0.5;
                let cy = rect.y as f32 + rect.h as f32 * 0.5;
                let r = ((idx + 1) as f32 * 1.9 * scale).clamp(2.4, 7.2);
                draw_circle_stroke(pm, cx, cy, r, theme.icon_fg, (1.5 * scale).max(1.3));
            }
            ToolbarHit::EmojiFreeSize => {
                let bg = pill_state_color(state.emoji_size_idx.is_none(), is_hovered, theme)
                    .unwrap_or([255, 255, 255, 16]);
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let num = format!("{}pt", state.emoji_size_pt.round() as i32);
                draw_centered_text(pm, rect, &num, 10.0 * scale, theme.icon_fg, true);
            }
            ToolbarHit::MosaicMode(m) => {
                if let Some(bg) = pill_state_color(m == state.mosaic_mode, is_hovered, theme) {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_mosaic_mode_icon(pm, rect, m, theme.icon_fg, scale);
            }
            ToolbarHit::MosaicBlock(idx) => {
                if let Some(bg) =
                    pill_state_color(state.mosaic_block_idx == Some(idx), is_hovered, theme)
                {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_mosaic_size_icon(pm, rect, idx, theme.icon_fg, scale);
            }
            ToolbarHit::MosaicFreeSize => {
                let bg = pill_state_color(state.mosaic_block_idx.is_none(), is_hovered, theme)
                    .unwrap_or([255, 255, 255, 16]);
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let cx = rect.x as f32 + 12.0 * scale;
                let cy = rect.y as f32 + rect.h as f32 * 0.5;
                let val_txt = if state.mosaic_mode == MosaicMode::Brush {
                    let dot_r =
                        ((state.mosaic_brush_radius_pt / 52.0).clamp(0.14, 1.0) * 6.8 * scale)
                            .max(1.8);
                    draw_circle(pm, cx, cy, dot_r, theme.icon_fg);
                    format!("{}", state.mosaic_brush_radius_pt.round() as i32)
                } else {
                    let side =
                        ((state.mosaic_block_pt as f32 / 36.0).clamp(0.18, 1.0) * 12.0 * scale)
                            .max(3.5);
                    let su = side.round().max(3.0) as u32;
                    let half = (su as i32) / 2;
                    fill_rounded_rect(
                        pm,
                        PhysicalRect {
                            x: (cx.round() as i32) - half,
                            y: (cy.round() as i32) - half,
                            w: su,
                            h: su,
                        },
                        1.2 * scale,
                        theme.icon_fg,
                    );
                    format!("{}", state.mosaic_block_pt)
                };
                let num_rect = PhysicalRect {
                    x: rect.x + (21.0 * scale).round() as i32,
                    y: rect.y,
                    w: rect.w.saturating_sub((23.0 * scale).round() as u32),
                    h: rect.h,
                };
                draw_centered_text(pm, num_rect, &val_txt, 10.0 * scale, theme.icon_fg, true);
            }
            ToolbarHit::LoupeDragToggle(mode) => {
                if let Some(bg) = pill_state_color(state.loupe_drag_mode == mode, is_hovered, theme)
                {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_loupe_mode_icon(pm, rect, mode, theme.icon_fg, scale);
            }
            ToolbarHit::LoupeZoom(idx) => {
                if let Some(bg) =
                    pill_state_color(state.loupe_zoom_idx == Some(idx), is_hovered, theme)
                {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                if let Some(&z) = LOUPE_ZOOMS.get(idx) {
                    let txt = format!("{z:.1}×");
                    draw_centered_text(pm, rect, &txt, 10.5 * scale, theme.icon_fg, true);
                }
            }
            ToolbarHit::LoupeBorder(idx) => {
                if let Some(bg) =
                    pill_state_color(state.loupe_border_idx == Some(idx), is_hovered, theme)
                {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                let cx = rect.x as f32 + rect.w as f32 * 0.5;
                let cy = rect.y as f32 + rect.h as f32 * 0.5;
                let stroke_w = ((idx + 1) as f32 * 1.1 * scale).clamp(1.2, 4.2);
                draw_circle_stroke(pm, cx, cy, 5.2 * scale, theme.icon_fg, stroke_w);
            }
            ToolbarHit::LoupeFreeBorder => {
                let bg = pill_state_color(state.loupe_border_idx.is_none(), is_hovered, theme)
                    .unwrap_or([255, 255, 255, 16]);
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let num = format!("{}px", format_compact_pt(state.loupe_border_pt));
                draw_centered_text(pm, rect, &num, 10.0 * scale, theme.icon_fg, true);
            }
            ToolbarHit::LoupeFreeRadius => {
                let bg = pill_state_color(state.loupe_zoom_idx.is_none(), is_hovered, theme)
                    .unwrap_or([255, 255, 255, 16]);
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let cx = rect.x as f32 + 13.0 * scale;
                let cy = rect.y as f32 + rect.h as f32 * 0.5;
                let r = ((state.loupe_radius_pt / 140.0).clamp(0.22, 1.0) * 6.5 * scale).max(2.2);
                draw_circle_stroke(pm, cx, cy, r, theme.icon_fg, 1.4 * scale);
                let num = format!("{}", state.loupe_radius_pt.round() as i32);
                let num_rect = PhysicalRect {
                    x: rect.x + (22.0 * scale).round() as i32,
                    y: rect.y,
                    w: rect.w.saturating_sub((24.0 * scale).round() as u32),
                    h: rect.h,
                };
                draw_centered_text(pm, num_rect, &num, 10.0 * scale, theme.icon_fg, true);
            }
            ToolbarHit::ShapeKind(idx) => {
                if let Some(bg) =
                    pill_state_color(state.selection_shape.kind_index() == idx, is_hovered, theme)
                {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_crop_shape_icon(pm, rect, idx, theme.icon_fg, scale);
            }
            ToolbarHit::ShapeTextBox => {
                let is_text_mode = matches!(state.selection_shape, SelectionShape::Text(_));
                let bg = if state.shape_text_editing {
                    [255, 255, 255, 36]
                } else if is_hovered || is_text_mode {
                    [255, 255, 255, 24]
                } else {
                    [255, 255, 255, 14]
                };
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                if state.shape_text_editing || is_text_mode {
                    stroke_rounded_rect(
                        pm,
                        rect.x as f32,
                        rect.y as f32,
                        rect.w as f32,
                        rect.h as f32,
                        6.0 * scale,
                        if state.shape_text_editing {
                            theme.accent
                        } else {
                            theme.panel_inner_rim
                        },
                        1.2 * scale,
                    );
                }
                let (txt, color): (Cow<'_, str>, [u8; 4]) = match state.selection_shape {
                    SelectionShape::Text(t) => {
                        let shown = if state.shape_text_editing {
                            format!("{t}|")
                        } else if t.trim().is_empty() {
                            v3.shape_text_placeholder.to_string()
                        } else {
                            t.clone()
                        };
                        (Cow::Owned(shown), theme.icon_fg)
                    }
                    _ => (Cow::Borrowed("Aa"), [200, 200, 208, 180]),
                };
                draw_centered_text(pm, rect, &txt, 10.5 * scale, color, false);
            }
            ToolbarHit::HighlightRounded(rounded) => {
                if let Some(bg) =
                    pill_state_color(state.highlight_rounded == rounded, is_hovered, theme)
                {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_highlight_corner_icon(pm, rect, rounded, theme.icon_fg, scale);
            }
            ToolbarHit::HighlightRadiusSlider => {
                if is_hovered {
                    fill_rounded_rect(pm, rect, 6.0 * scale, [255, 255, 255, 16]);
                }
                draw_highlight_radius_slider(
                    pm,
                    rect,
                    state.highlight_corner_radius_pt,
                    is_hovered,
                    scale,
                    theme,
                );
            }
            ToolbarHit::HighlightOutline => {
                if let Some(bg) = pill_state_color(state.highlight_outline, is_hovered, theme) {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_highlight_outline_icon(pm, rect, theme.icon_fg, scale);
            }
            ToolbarHit::HighlightOutlineColor(idx) => {
                if let Some(&c) = HIGHLIGHT_OUTLINE_PALETTE.get(idx) {
                    draw_color_swatch(
                        pm,
                        rect,
                        c,
                        idx == state.highlight_outline_color_idx,
                        is_hovered,
                        scale,
                    );
                }
            }
            ToolbarHit::HighlightOutlineWidth(idx) => {
                if let Some(bg) = pill_state_color(
                    state.highlight_outline_width_idx == Some(idx),
                    is_hovered,
                    theme,
                ) {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                let cx = rect.x as f32 + rect.w as f32 * 0.5;
                let cy = rect.y as f32 + rect.h as f32 * 0.5;
                let dot_r = ((idx + 1) as f32 * 1.65 * scale).round().max(2.0);
                draw_circle(pm, cx, cy, dot_r, theme.icon_fg);
            }
            ToolbarHit::HighlightOutlineFreeWidth => {
                let bg = pill_state_color(
                    state.highlight_outline_width_idx.is_none(),
                    is_hovered,
                    theme,
                )
                .unwrap_or([255, 255, 255, 16]);
                fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                let num = format!("{}px", format_compact_pt(state.highlight_outline_width_pt));
                draw_centered_text(pm, rect, &num, 9.6 * scale, theme.icon_fg, true);
            }
            ToolbarHit::HighlightDimPreset(idx) => {
                let target_alpha = HIGHLIGHT_DIM_PRESETS.get(idx).copied().unwrap_or(136);
                let active = state.highlight_dim_alpha.abs_diff(target_alpha) <= 10;
                if let Some(bg) = pill_state_color(active, is_hovered, theme) {
                    fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                }
                draw_dim_level_icon(pm, rect, idx, theme.icon_fg, scale);
            }
            ToolbarHit::EmojiSearchBox
            | ToolbarHit::EmojiSearchClear
            | ToolbarHit::EmojiGroup(_)
            | ToolbarHit::EmojiPickerItem(_)
            | ToolbarHit::Variant(_)
            | ToolbarHit::HoverSettings
            | ToolbarHit::PanelBackground => {}
        }
    }
}

pub(super) fn draw_element_variant_bar(
    pm: &mut PixmapMut<'_>,
    state: &OverlayRenderState<'_>,
    vb: &ElementVariantBarLayout,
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
    let bar_r = shift(vb.bar_rect);
    draw_panel_chrome(pm, bar_r, theme.sub_radius_pt * scale, theme, true);

    for &(dx, y1, y2) in &vb.dividers_x {
        let lx = (dx - origin.x) as f32;
        draw_rect_solid(
            pm,
            lx,
            (y1 - origin.y) as f32,
            (1.0 * scale).max(1.0),
            (y2 - y1).max(1) as f32,
            [255, 255, 255, 42],
        );
    }

    for (hb, active) in &vb.items {
        let is_hovered = state.hovered_toolbar == Some(hb.hit);
        let rect = shift(hb.rect);
        let ToolbarHit::Variant(v) = hb.hit else {
            continue;
        };
        if let Some(bg) = pill_state_color(*active, is_hovered, theme) {
            fill_rounded_rect(pm, rect, 5.5 * scale, bg);
        } else if matches!(
            v,
            ElementVariantHit::CounterStep(-1 | 1)
                | ElementVariantHit::HighlightRadiusStep(-1 | 1)
                | ElementVariantHit::EmojiSwap
        ) {
            fill_rounded_rect(pm, rect, 5.5 * scale, [255, 255, 255, 16]);
        }
        match v {
            ElementVariantHit::ArrowStyle(st) => {
                draw_arrow_style_icon(pm, rect, st, theme.icon_fg, scale);
            }
            ElementVariantHit::ShapeKind(k) => {
                draw_shape_box_kind_icon(pm, rect, k, theme.icon_fg, scale);
            }
            ElementVariantHit::ShapeFilled(filled) => {
                draw_shape_fill_toggle_icon(pm, rect, filled, theme.icon_fg, scale);
            }
            ElementVariantHit::StickerKind(k) => {
                draw_callout_badge_icon(pm, rect, k, theme.icon_fg, scale);
            }
            ElementVariantHit::StickerPointer => {
                draw_sticker_pointer_toggle_icon(pm, rect, theme.icon_fg, scale);
            }
            ElementVariantHit::TextStyle(st) => {
                draw_text_style_icon(pm, rect, st, theme.icon_fg, scale);
            }
            ElementVariantHit::HighlightRounded(rounded) => {
                draw_highlight_corner_icon(pm, rect, rounded, theme.icon_fg, scale);
            }
            ElementVariantHit::HighlightRadiusStep(delta) => {
                if delta == 0 {
                    let txt = vb.radius_label.as_deref().unwrap_or("R8");
                    draw_centered_text(pm, rect, txt, 9.8 * scale, theme.icon_fg, true);
                } else {
                    let sym = if delta < 0 { "−" } else { "+" };
                    draw_centered_text(pm, rect, sym, 12.0 * scale, theme.icon_fg, true);
                }
            }
            ElementVariantHit::HighlightOutline => {
                draw_highlight_outline_icon(pm, rect, theme.icon_fg, scale);
            }
            ElementVariantHit::HighlightOutlineColor(idx) => {
                if let Some(&c) = HIGHLIGHT_OUTLINE_PALETTE.get(idx) {
                    let sw_sz = ((rect.w.min(rect.h)) as f32 - 6.0 * scale).max(10.0) as u32;
                    let sw_r = PhysicalRect {
                        x: rect.x
                            + (i32::try_from(rect.w).unwrap_or(0)
                                - i32::try_from(sw_sz).unwrap_or(0))
                                / 2,
                        y: rect.y
                            + (i32::try_from(rect.h).unwrap_or(0)
                                - i32::try_from(sw_sz).unwrap_or(0))
                                / 2,
                        w: sw_sz,
                        h: sw_sz,
                    };
                    draw_color_swatch(pm, sw_r, c, *active, is_hovered, scale);
                }
            }
            ElementVariantHit::HighlightOutlineWidth(idx) => {
                let cx = rect.x as f32 + rect.w as f32 * 0.5;
                let cy = rect.y as f32 + rect.h as f32 * 0.5;
                let dot_r = ((idx + 1) as f32 * 1.65 * scale).round().max(2.0);
                draw_circle(pm, cx, cy, dot_r, theme.icon_fg);
            }
            ElementVariantHit::MarkerStyle(st) => {
                draw_marker_style_icon(pm, rect, st, theme.icon_fg, scale);
            }
            ElementVariantHit::HighlightDim(idx) => {
                draw_dim_level_icon(pm, rect, idx, theme.icon_fg, scale);
            }
            ElementVariantHit::LoupeDrag(mode) => {
                draw_loupe_mode_icon(pm, rect, mode, theme.icon_fg, scale);
            }
            ElementVariantHit::LoupeZoom(idx) => {
                if let Some(&z) = LOUPE_ZOOMS.get(idx) {
                    let txt = format!("{z:.1}×");
                    draw_centered_text(pm, rect, &txt, 10.0 * scale, theme.icon_fg, true);
                }
            }
            ElementVariantHit::MosaicBlock(idx) => {
                draw_mosaic_size_icon(pm, rect, idx, theme.icon_fg, scale);
            }
            ElementVariantHit::CounterStep(delta) => {
                if delta == 0 {
                    let txt = vb.counter_label.as_deref().unwrap_or("#1");
                    draw_centered_text(pm, rect, txt, 10.0 * scale, theme.icon_fg, true);
                } else {
                    let sym = if delta < 0 { "−" } else { "+" };
                    draw_centered_text(pm, rect, sym, 12.0 * scale, theme.icon_fg, true);
                }
            }
            ElementVariantHit::EmojiSwap => {
                let em = vb.emoji_glyph.as_deref().unwrap_or(state.emoji_selected);
                let em_cx = rect.x as f32 + (rect.w as f32) * 0.36;
                let em_cy = rect.y as f32 + (rect.h as f32) * 0.5;
                render_emoji_sticker(
                    pm,
                    CanvasLocalPt { x: em_cx, y: em_cy },
                    (rect.h as f32) * 0.80,
                    em,
                );
                let ch_x = rect.x as f32 + (rect.w as f32) * 0.76;
                let ch_y = rect.y as f32 + (rect.h as f32) * 0.52;
                let d = 2.5 * scale;
                let mut pb = PathBuilder::new();
                pb.move_to(ch_x - d, ch_y - d * 0.5);
                pb.line_to(ch_x, ch_y + d * 0.6);
                pb.line_to(ch_x + d, ch_y - d * 0.5);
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
        }
    }
}

#[allow(clippy::too_many_lines)]
pub(super) fn draw_emoji_picker_popover(
    pm: &mut PixmapMut<'_>,
    state: &OverlayRenderState<'_>,
    ep: &EmojiPickerLayout,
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
    let Some(pop_r) = ep.popover_rect.map(shift) else {
        return;
    };
    draw_panel_chrome(pm, pop_r, theme.toolbar_radius_pt * scale, theme, true);

    if let Some(sr) = ep.search_rect.map(shift) {
        let sr_bg = if state.emoji_search_focused {
            [255, 255, 255, 26]
        } else {
            [255, 255, 255, 16]
        };
        fill_rounded_rect(pm, sr, 7.0 * scale, sr_bg);
        if state.emoji_search_focused {
            stroke_rounded_rect(
                pm,
                sr.x as f32,
                sr.y as f32,
                sr.w as f32,
                sr.h as f32,
                7.0 * scale,
                theme.accent,
                1.2 * scale,
            );
        }
        // 搜索放大镜图标
        let mx = sr.x as f32 + 12.0 * scale;
        let my = sr.y as f32 + (sr.h as f32) * 0.46;
        let mr = 4.2 * scale;
        draw_circle_stroke(pm, mx, my, mr, [200, 202, 210, 220], 1.4 * scale);
        let mut pb = PathBuilder::new();
        pb.move_to(mx + mr * 0.72, my + mr * 0.72);
        pb.line_to(mx + mr * 1.45, my + mr * 1.45);
        if let Some(p) = pb.finish() {
            stroke_solid_path(
                pm,
                &p,
                [200, 202, 210, 220],
                &Stroke {
                    width: 1.4 * scale,
                    line_cap: LineCap::Round,
                    ..Stroke::default()
                },
            );
        }

        let v4 = V4UiStrings::for_locale(state.locale);
        let combined = format!("{}{}", state.emoji_search_query, state.emoji_search_preedit);
        let text_x = sr.x as f32 + 24.0 * scale;
        let clear_reserve = if ep.search_clear_rect.is_some() {
            24.0 * scale
        } else {
            8.0 * scale
        };
        let max_text_w = ((sr.w as f32) - 24.0 * scale - clear_reserve).max(16.0 * scale);
        let font_px = 11.5 * scale;
        let ty = sr.y as f32 + ((sr.h as f32 - font_px * 1.15) * 0.5).max(1.0);
        if combined.is_empty() {
            let ph = v4.emoji_search_hint;
            TextEngine::global().draw(pm, ph, text_x, ty, font_px, [175, 178, 188, 180], false);
            if state.emoji_search_focused {
                draw_rect_solid(
                    pm,
                    text_x,
                    sr.y as f32 + 5.0 * scale,
                    1.5 * scale,
                    sr.h as f32 - 10.0 * scale,
                    theme.accent,
                );
            }
        } else {
            // 超长搜索词仅展示靠近光标的末尾可见子串, 防止覆盖右侧 `×` 清除按钮或溢出弹窗边界
            let mut shown: &str = &combined;
            let (mut tw, _) = TextEngine::global().measure(shown, font_px, false);
            if tw > max_text_w {
                for (byte_idx, _) in combined.char_indices() {
                    let cand = &combined[byte_idx..];
                    let (cw, _) = TextEngine::global().measure(cand, font_px, false);
                    if cw <= max_text_w {
                        shown = cand;
                        tw = cw;
                        break;
                    }
                }
            }
            TextEngine::global().draw(pm, shown, text_x, ty, font_px, theme.icon_fg, false);
            if state.emoji_search_focused {
                let cursor_x = (text_x + tw + 1.5 * scale).min(text_x + max_text_w);
                draw_rect_solid(
                    pm,
                    cursor_x,
                    sr.y as f32 + 5.0 * scale,
                    1.5 * scale,
                    sr.h as f32 - 10.0 * scale,
                    theme.accent,
                );
            }
        }
    }

    if let Some(cr) = ep.search_clear_rect.map(shift) {
        let cx = cr.x as f32 + cr.w as f32 * 0.5;
        let cy = cr.y as f32 + cr.h as f32 * 0.5;
        draw_circle(pm, cx, cy, 6.5 * scale, [255, 255, 255, 40]);
        let r = 2.6 * scale;
        let mut pb = PathBuilder::new();
        pb.move_to(cx - r, cy - r);
        pb.line_to(cx + r, cy + r);
        pb.move_to(cx + r, cy - r);
        pb.line_to(cx - r, cy + r);
        if let Some(p) = pb.finish() {
            stroke_solid_path(
                pm,
                &p,
                theme.icon_fg,
                &Stroke {
                    width: 1.3 * scale,
                    line_cap: LineCap::Round,
                    ..Stroke::default()
                },
            );
        }
    }

    for item in &ep.boxes {
        let is_hovered = state.hovered_toolbar == Some(item.hit);
        let rect = shift(item.rect);
        match item.hit {
            ToolbarHit::EmojiGroup(g) => {
                let active = state.emoji_search_query.trim().is_empty() && g == ep.active_group;
                if let Some(bg) = pill_state_color(active, is_hovered, theme) {
                    fill_rounded_rect(pm, rect, 5.5 * scale, bg);
                }
                draw_emoji_category_icon(pm, rect, g, theme.icon_fg, scale);
            }
            ToolbarHit::EmojiPickerItem(rel_idx) => {
                if let Some(&em) = ep.visible_emojis.get(rel_idx) {
                    let selected = em == state.emoji_selected;
                    if let Some(bg) = pill_state_color(selected, is_hovered, theme) {
                        fill_rounded_rect(pm, rect, 6.0 * scale, bg);
                    }
                    let cx = rect.x as f32 + rect.w as f32 * 0.5;
                    let cy = rect.y as f32 + rect.h as f32 * 0.5;
                    render_emoji_sticker(
                        pm,
                        CanvasLocalPt { x: cx, y: cy },
                        (rect.h as f32) * 0.80,
                        em,
                    );
                }
            }
            _ => {}
        }
    }

    if let Some(track) = ep.scrollbar_track.map(shift) {
        fill_rounded_rect(pm, track, (track.w as f32) * 0.5, [255, 255, 255, 20]);
    }
    if let Some(thumb) = ep.scrollbar_thumb.map(shift) {
        fill_rounded_rect(pm, thumb, (thumb.w as f32) * 0.5, [255, 255, 255, 118]);
    }
}
