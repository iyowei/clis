use super::*;

/// 悬停吸附检测粒度: 整窗 vs 桌面 UI 元素.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SnapDetectMode {
    #[default]
    Window,
    Element,
}

/// 渲染一帧所需的叠加层状态快照.
pub struct OverlayRenderState<'a> {
    pub locale: Locale,
    pub is_live_preview: bool,
    pub is_hovering: bool,
    pub show_crosshair: bool,
    pub show_magnifier: bool,
    pub magnifier_focus: Option<PhysicalPx>,
    pub magnifier_zoom_idx: usize,
    pub show_tooltip: bool,
    pub show_hover_settings_hint: bool,
    pub show_shortcut_hud: bool,
    pub snap_detect_mode: SnapDetectMode,
    pub ax_trusted: bool,
    pub captured_cursor_px: Option<PhysicalPx>,
    pub history_indicator: Option<(usize, usize)>,
    pub snapped_window: Option<PhysicalRect>,
    pub snapped_app_name: Option<&'a str>,
    pub selection: Option<PhysicalRect>,
    pub selection_shape: &'a SelectionShape,
    pub shape_text_editing: bool,
    pub cursor_px: Option<PhysicalPx>,
    pub scale: f64,
    pub display_corner_radius_pt: f32,
    pub safe_area_top_pt: f32,
    pub items: &'a [AnnotationItem],
    pub selected_ids: &'a [u64],
    pub marquee_local: Option<CanvasBounds>,
    pub preview: &'a [DrawPrimitive],
    pub active_tool: Option<ActiveTool>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub arrow_style: ArrowStyle,
    pub arrow_color_idx: usize,
    pub arrow_width_idx: Option<usize>,
    pub arrow_stroke_pt: f32,
    pub shape_kind_box: AnnotateShapeKind,
    pub shape_color_idx: usize,
    pub shape_width_idx: Option<usize>,
    pub shape_stroke_pt: f32,
    pub text_color_idx: usize,
    pub text_size_idx: Option<usize>,
    pub text_font_pt: f32,
    pub text_style: TextStyle,
    pub active_text_edit: Option<(CanvasLocalPt, &'a str, [u8; 4], f32, usize)>,
    pub active_text_preedit: Option<&'a str>,
    /// 正在内联重编辑的既有 `TextSticker` ID (渲染时跳过底层的旧文字副本, 防止叠画导致退格不可见).
    pub editing_text_item_id: Option<u64>,
    pub sticker_kind: StickerKind,
    pub sticker_color_idx: usize,
    pub sticker_pointer_mode: bool,
    pub emoji_selected: &'a str,
    pub emoji_size_idx: Option<usize>,
    pub emoji_size_pt: f32,
    pub emoji_search_query: &'a str,
    pub emoji_search_preedit: &'a str,
    pub emoji_search_focused: bool,
    pub emoji_picker_open: bool,
    pub mosaic_mode: MosaicMode,
    pub mosaic_block_idx: Option<usize>,
    pub mosaic_block_pt: u32,
    pub mosaic_brush_radius_pt: f32,
    pub highlight_rounded: bool,
    pub highlight_corner_radius_pt: f32,
    pub highlight_outline: bool,
    pub highlight_outline_color_idx: usize,
    pub highlight_outline_width_idx: Option<usize>,
    pub highlight_outline_width_pt: f32,
    pub highlight_dim_alpha: u8,
    pub loupe_drag_mode: LoupeDragMode,
    pub loupe_zoom_idx: Option<usize>,
    pub loupe_zoom: f32,
    pub loupe_radius_pt: f32,
    pub loupe_border_idx: Option<usize>,
    pub loupe_border_pt: f32,
    pub shape_filled: bool,
    pub marker_style: MarkerStyle,
    pub marker_color_idx: usize,
    pub marker_width_idx: Option<usize>,
    pub marker_width_pt: f32,
    pub marker_text_snap: bool,
    pub marker_hover_line: Option<CanvasBounds>,
    pub counter_next_number: u32,
    pub counter_color_idx: usize,
    pub counter_size_idx: Option<usize>,
    pub backdrop_style: BackdropStyle,
    pub backdrop_padding_pt: f32,
    pub backdrop_corner_radius_pt: f32,
    pub aspect_preset: AspectRatioPreset,
    pub aspect_menu_open: bool,
    pub aspect_editing_w: bool,
    pub aspect_editing_h: bool,
    pub aspect_width_input: &'a str,
    pub aspect_height_input: &'a str,
    pub external_names: &'a [String],
    pub hovered_toolbar: Option<ToolbarHit>,
    pub toolbar: &'a ToolbarLayout,
}

/// 8 个选区拉伸手柄 (返回手柄矩形列表, 供角 L 括号与边药丸绘制及拖拽点击测试共用).
#[must_use]
pub fn selection_handles(sel: PhysicalRect, scale: f64) -> [(HandleKind, PhysicalRect); 8] {
    let r = (7.5 * scale.clamp(1.0, 3.0)).round() as i32;
    let d = u32::try_from(r * 2 + 1).unwrap_or(15);
    let x1 = sel.x;
    let y1 = sel.y;
    let x2 = sel.x + i32::try_from(sel.w).unwrap_or(0);
    let y2 = sel.y + i32::try_from(sel.h).unwrap_or(0);
    let xm = (x1 + x2) / 2;
    let ym = (y1 + y2) / 2;
    let box_at = |cx: i32, cy: i32| PhysicalRect {
        x: cx - r,
        y: cy - r,
        w: d,
        h: d,
    };
    [
        (HandleKind::TopLeft, box_at(x1, y1)),
        (HandleKind::Top, box_at(xm, y1)),
        (HandleKind::TopRight, box_at(x2, y1)),
        (HandleKind::Right, box_at(x2, ym)),
        (HandleKind::BottomRight, box_at(x2, y2)),
        (HandleKind::Bottom, box_at(xm, y2)),
        (HandleKind::BottomLeft, box_at(x1, y2)),
        (HandleKind::Left, box_at(x1, ym)),
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandleKind {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

/// 将整个显示器的冻结画布渲染进 `softbuffer` 的 `0x00RRGGBB` 缓冲中.
pub fn render_overlay_frame(
    buf: &mut [u32],
    cache: &MonitorCanvasCache,
    state: &OverlayRenderState<'_>,
    scratch: &mut OverlayScratch,
) {
    let theme = PlatformTheme::native();
    let mon_w = cache.width_px;
    let mon_h = cache.height_px;
    let len = if state.is_live_preview {
        buf.len()
    } else {
        buf.len().min(cache.orig_argb.len())
    };
    let s = state.scale.clamp(1.0, 3.0) as f32;
    scratch.live_alpha_mode = state.is_live_preview;

    let reveal_rect = if state.is_hovering {
        state.snapped_window
    } else {
        state.selection
    }
    .map(|r| r.clamp_to_bounds(mon_w, mon_h))
    .filter(|r| r.w > 0 && r.h > 0);

    let has_nonrect_mask =
        !state.is_live_preview && !state.is_hovering && !state.selection_shape.is_rect();
    if has_nonrect_mask && let Some(c) = reveal_rect {
        let _ = scratch.get_shape_mask(state.selection_shape, c.w, c.h, s);
    }
    let active_shape_mask: Option<&[u8]> = if has_nonrect_mask {
        scratch
            .cached_shape_mask
            .as_ref()
            .filter(|m| {
                reveal_rect.is_some_and(|c| {
                    m.width == c.w && m.height == c.h && &m.shape == state.selection_shape
                })
            })
            .map(|m| m.alpha.as_slice())
    } else {
        None
    };

    let has_loupe = !state.is_hovering
        && state
            .items
            .iter()
            .map(|it| &it.primitive)
            .chain(state.preview.iter())
            .any(|p| matches!(p, DrawPrimitive::MagnifierLoupe { .. }));
    let has_selection_effects = state.selection.is_some()
        && (!state.items.is_empty()
            || !state.preview.is_empty()
            || state.backdrop_style != BackdropStyle::None);

    let buf_ptr = buf.as_ptr() as usize;
    let cache_ptr = if state.is_live_preview {
        0
    } else {
        cache.orig_argb.as_ptr() as usize
    };
    scratch.active_cache_ptr = cache_ptr;
    scratch.cur_overlay_rects.clear();

    // 120Hz 增量局部脏区底板刷新: 当持久缓冲 `buf` 已存有上一帧且 8 点哨兵一致时,
    // 仅对上一帧叠加脏区 + 选区变化差集 (prev XOR cur) 局部恢复暗幕/亮区, 避免每帧全屏 4K 89 MB R/W 拷贝.
    let sentinel_now = sample_buf_sentinel(&buf[..len], mon_w, mon_h);
    let prev_state_idx = scratch.buf_states.iter().position(|st| {
        st.buf_ptr == buf_ptr
            && st.cache_ptr == cache_ptr
            && st.mon_w == mon_w
            && st.mon_h == mon_h
            && st.had_live_preview == state.is_live_preview
            && st.sentinel == sentinel_now
    });

    let mut did_incremental = false;
    let mut restored_for_gpu = Vec::new();
    if let Some(st_idx) = prev_state_idx {
        let prev = &scratch.buf_states[st_idx];
        let mut restore_rects: Vec<PhysicalRect> =
            Vec::with_capacity(prev.overlay_rects.len() + 12);
        restore_rects.extend_from_slice(&prev.overlay_rects);

        let needs_full_reveal_repaint = has_nonrect_mask
            || prev.had_nonrect_mask
            || has_selection_effects
            || prev.had_selection_effects;

        match (prev.reveal_rect, reveal_rect) {
            (Some(pr), Some(cr)) => {
                if needs_full_reveal_repaint {
                    if pr != cr {
                        push_rect_diff(&mut restore_rects, pr, cr);
                    }
                    restore_rects.push(cr);
                } else if pr != cr {
                    push_rect_diff(&mut restore_rects, pr, cr);
                    push_rect_diff(&mut restore_rects, cr, pr);
                }
            }
            (Some(pr), None) => restore_rects.push(pr),
            (None, Some(cr)) => restore_rects.push(cr),
            (None, None) => {}
        }

        let total_px = (mon_w as u64).saturating_mul(mon_h as u64);
        let dirty_px: u64 = restore_rects
            .iter()
            .map(|r| (r.w as u64).saturating_mul(r.h as u64))
            .sum();
        if total_px > 0 && dirty_px.saturating_mul(100) <= total_px.saturating_mul(65) {
            for &clip in &restore_rects {
                if state.is_live_preview {
                    blit_live_mask_with_reveal_subrect(
                        &mut buf[..len],
                        mon_w,
                        mon_h,
                        clip,
                        reveal_rect,
                    );
                } else {
                    blit_dimmed_with_reveal_subrect(
                        &mut buf[..len],
                        &cache.orig_argb[..len],
                        mon_w,
                        mon_h,
                        clip,
                        reveal_rect,
                        active_shape_mask,
                    );
                }
            }
            restored_for_gpu = restore_rects;
            did_incremental = true;
        }
    }

    if !did_incremental {
        if state.is_live_preview {
            blit_live_mask_with_reveal_parallel(&mut buf[..len], mon_w, reveal_rect);
        } else {
            // 多核单遍纯黑半透明暗幕 (50% 亮度, 零蓝偏) + 选区/异形蒙版/吸附窗原图无损揭示
            blit_dimmed_with_reveal_parallel(
                &mut buf[..len],
                &cache.orig_argb[..len],
                mon_w,
                reveal_rect,
                active_shape_mask,
            );
        }
    }

    // 对选区执行马赛克像素块下采样 -> 局部聚光高亮 -> 局部聚光放大镜 (仅冻结帧具备像素源)
    if !state.is_live_preview
        && let Some(sel) = state.selection
    {
        let clamped_sel = sel.clamp_to_bounds(mon_w, mon_h);
        if clamped_sel.w > 0 && clamped_sel.h > 0 {
            for prim in state
                .items
                .iter()
                .map(|it| &it.primitive)
                .chain(state.preview.iter())
            {
                apply_mosaic_to_argb(buf, &cache.orig_argb, mon_w, mon_h, clamped_sel, prim);
            }

            let has_highlight = state
                .items
                .iter()
                .map(|it| &it.primitive)
                .chain(state.preview.iter())
                .any(|p| matches!(p, DrawPrimitive::SpotlightHighlight { .. }));
            if has_highlight {
                let highlights: Vec<HighlightBox> = state
                    .items
                    .iter()
                    .map(|it| &it.primitive)
                    .chain(state.preview.iter())
                    .filter_map(|p| match *p {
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
                if !highlights.is_empty() {
                    apply_spotlight_highlights_argb_parallel(
                        buf,
                        mon_w,
                        clamped_sel,
                        &highlights,
                        active_shape_mask,
                    );
                }
            }

            if has_loupe {
                apply_spotlight_loupes_argb(
                    buf,
                    mon_w,
                    clamped_sel,
                    state.items,
                    state.preview,
                    s,
                    &mut scratch.loupe_src,
                    active_shape_mask,
                );
            }
        }
    }

    // 预计算悬浮毛玻璃面板位置 (选区靠顶时向内右下双轴退让, 永不遮挡边框与左上角手柄)
    let hud_strings = ShortcutHudStrings::for_locale(state.locale);
    let badge_info = if state.is_hovering {
        state.snapped_window.map(|win| {
            let base = match state.snapped_app_name {
                Some(name) if !name.trim().is_empty() => {
                    format!("{} · {} × {}", truncate_name(name.trim(), 22), win.w, win.h)
                }
                _ => format!("{} × {}", win.w, win.h),
            };
            let label = if state.snap_detect_mode == SnapDetectMode::Element {
                let tag = if state.ax_trusted {
                    hud_strings.mode_element
                } else {
                    hud_strings.mode_element_need_ax
                };
                format!("{tag} · {base}")
            } else {
                base
            };
            (win, label, false)
        })
    } else {
        state.selection.map(|sel| {
            let label = if let Some((idx1, total)) = state.history_indicator {
                format!(
                    "{} {idx1}/{total} · {} × {}",
                    hud_strings.history_prefix, sel.w, sel.h
                )
            } else {
                format!("{} × {}", sel.w, sel.h)
            };
            (sel, label, true)
        })
    };

    let badge_layout = badge_info.as_ref().map(|(rect, label, mono)| {
        let font_px = 11.5 * s;
        let (tw, th) = TextEngine::global().measure(label, font_px, *mono);
        let pad_x = 10.0 * s;
        let pad_y = 5.0 * s;
        let bw = (tw + pad_x * 2.0).ceil() as u32;
        let bh = (th + pad_y * 2.0).ceil() as u32;
        let min_by = ((state.safe_area_top_pt.max(0.0) * s).ceil() as i32 + 6).max(6);
        let max_bx =
            (i32::try_from(mon_w).unwrap_or(0) - i32::try_from(bw).unwrap_or(0) - 6).max(6);
        let max_by =
            (i32::try_from(mon_h).unwrap_or(0) - i32::try_from(bh).unwrap_or(0) - 6).max(min_by);
        let above_y = rect.y - i32::try_from(bh).unwrap_or(0) - (10.0 * s) as i32;
        let (bx, by) = if above_y >= min_by {
            (rect.x.clamp(6, max_bx), above_y)
        } else {
            (
                (rect.x + (12.0 * s) as i32).clamp(6, max_bx),
                (rect.y + (10.0 * s) as i32).clamp(min_by, max_by),
            )
        };
        (
            PhysicalRect {
                x: bx,
                y: by,
                w: bw,
                h: bh,
            },
            label.as_str(),
            *mono,
            font_px,
        )
    });

    let mag_focus = state.magnifier_focus.or(state.cursor_px);
    let magnifier_box = if state.show_magnifier && !state.is_live_preview {
        mag_focus.and_then(|c| {
            compute_magnifier_card(mon_w, mon_h, c, state.scale, state.magnifier_zoom_idx)
        })
    } else {
        None
    };

    let tooltip_layout = if !state.is_hovering && state.show_tooltip {
        compute_tooltip_layout(state, mon_w, mon_h, s)
    } else {
        None
    };

    let blur_r = (theme.blur_radius_pt * s).round() as i32;

    // 1. 选区矢量图元 + 实时虚线预览 + 多选标注编辑框 + 实时输入中文字 (仅在最小脏矩形 Subrect 内光栅化, 消除 4K 全屏重绘开销)
    if let Some(sel) = state.selection
        && let Some(dirty_rect) = compute_annotation_dirty_rect(sel, state, s)
    {
        let pad = (24.0 * s).ceil() as i32;
        let v4 = V4UiStrings::for_locale(state.locale);
        scratch.render_subrect(buf, mon_w, mon_h, dirty_rect, pad, |sel_pm, local_dirty| {
            let local_sel = PhysicalRect {
                x: sel.x - (dirty_rect.x - local_dirty.x),
                y: sel.y - (dirty_rect.y - local_dirty.y),
                w: sel.w,
                h: sel.h,
            };
            if let Some(hb) = state.marker_hover_line {
                let c = ARROW_PALETTE
                    .get(state.marker_color_idx)
                    .copied()
                    .unwrap_or(ARROW_PALETTE[0]);
                let hx = local_sel.x as f32 + hb.min_x;
                let hy = local_sel.y as f32 + hb.min_y;
                let hw = hb.width().max(4.0);
                let hh = hb.height().max(4.0);
                match state.marker_style {
                    MarkerStyle::Highlight => {
                        let r = (hh * 0.20).clamp(2.5, 10.0);
                        if let Some(path) = rounded_rect_path(hx, hy, hw, hh, r) {
                            fill_solid_path(sel_pm, &path, [c[0], c[1], c[2], 30]);
                        }
                        stroke_rounded_rect(
                            sel_pm,
                            hx,
                            hy,
                            hw,
                            hh,
                            r,
                            [c[0], c[1], c[2], 145],
                            (1.25 * s).max(1.0),
                        );
                    }
                    MarkerStyle::Wave | MarkerStyle::Underline => {
                        let mid_y = hy + hh * 0.5;
                        draw_marker_stroke(
                            sel_pm,
                            &[
                                CanvasLocalPt { x: hx, y: mid_y },
                                CanvasLocalPt {
                                    x: hx + hw,
                                    y: mid_y,
                                },
                            ],
                            [c[0], c[1], c[2], 165],
                            hh,
                            true,
                            state.marker_style,
                        );
                    }
                }
            }
            for item in state.items {
                if state.editing_text_item_id == Some(item.id) {
                    continue;
                }
                draw_vector_primitive(sel_pm, local_sel, &item.primitive);
            }
            for prim in state.preview {
                draw_vector_primitive(sel_pm, local_sel, prim);
                draw_mosaic_live_preview_outline(sel_pm, local_sel, prim, s, &theme);
                draw_highlight_live_preview_outline(sel_pm, local_sel, prim, s);
            }
            if let Some((tpos, tstr, tcol, tfpx, tcur)) = state.active_text_edit {
                draw_text_sticker(
                    sel_pm,
                    CanvasLocalPt {
                        x: local_sel.x as f32 + tpos.x,
                        y: local_sel.y as f32 + tpos.y,
                    },
                    tstr,
                    state.active_text_preedit,
                    tcol,
                    tfpx,
                    state.text_style,
                    true,
                    Some(tcur),
                    Some(v4.text_placeholder),
                );
            }
            // 将标注与编辑中占位文本严格裁切到选区边界内 (与导出所见即所得一致)
            clip_pixmap_to_rect(sel_pm, local_sel);
            if state.backdrop_style == BackdropStyle::None {
                draw_selected_annotation_overlays(
                    sel_pm,
                    local_sel,
                    state.items,
                    state.selected_ids,
                    state.editing_text_item_id,
                    state.marquee_local,
                    s,
                    &theme,
                );
            }
        });
    }

    // 1b. 若开启「显示捕获的鼠标指针」, 所见即所得叠加冻结帧捕获光标箭头
    if let Some(c_px) = state.captured_cursor_px
        && c_px.x >= 0
        && c_px.y >= 0
        && c_px.x < i32::try_from(mon_w).unwrap_or(0)
        && c_px.y < i32::try_from(mon_h).unwrap_or(0)
    {
        let cw = (24.0 * s).ceil() as u32;
        let ch = (28.0 * s).ceil() as u32;
        let c_rect = PhysicalRect {
            x: c_px.x,
            y: c_px.y,
            w: cw,
            h: ch,
        };
        scratch.render_subrect(
            buf,
            mon_w,
            mon_h,
            c_rect,
            (6.0 * s).ceil() as i32,
            |pm, lr| {
                draw_captured_cursor_arrow(pm, lr.x as f32, lr.y as f32, s);
            },
        );
    }

    // 1c. 若启用背景美化 (`Backdrop`), 所见即所得实时渲染外扩背景、柔和投影与前景圆角/异形合成
    let live_backdrop_rect = if !state.is_hovering
        && state.backdrop_style != BackdropStyle::None
        && let Some(sel) = state.selection
    {
        let clamped_sel = sel.clamp_to_bounds(mon_w, mon_h);
        let bd_cfg = crate::plugin::backdrop::BackdropConfig {
            style: state.backdrop_style,
            padding_pt: state.backdrop_padding_pt,
            corner_radius_pt: state.backdrop_corner_radius_pt,
            scale: s,
        };
        let fg_need = (clamped_sel.w as usize).saturating_mul(clamped_sel.h as usize);
        scratch.backdrop_fg.ensure_len(fg_need);
        let OverlayScratch {
            backdrop_fg,
            cached_shape_mask,
            cur_overlay_rects,
            ..
        } = scratch;
        let backdrop_shape_mask: Option<&[u8]> = if has_nonrect_mask {
            cached_shape_mask
                .as_ref()
                .filter(|m| {
                    m.width == clamped_sel.w
                        && m.height == clamped_sel.h
                        && &m.shape == state.selection_shape
                })
                .map(|m| m.alpha.as_slice())
        } else {
            None
        };
        let vis = crate::plugin::backdrop::render_backdrop_preview_argb(
            buf,
            mon_w,
            mon_h,
            clamped_sel,
            &bd_cfg,
            backdrop_shape_mask,
            backdrop_fg.as_mut_slice(),
        );
        if let Some(vr) = vis
            && vr.w > 0
            && vr.h > 0
        {
            cur_overlay_rects.push(vr);
        }
        vis
    } else {
        None
    };

    // 1d. 若背景美化已绘制, 将选中标注虚线框与操作手柄叠绘于背景卡之上避免被遮挡
    if live_backdrop_rect.is_some()
        && let Some(sel) = state.selection
        && (!state.selected_ids.is_empty() || state.marquee_local.is_some())
        && let Some(dirty_rect) = compute_annotation_dirty_rect(sel, state, s)
    {
        let pad = (24.0 * s).ceil() as i32;
        scratch.render_subrect(buf, mon_w, mon_h, dirty_rect, pad, |sel_pm, local_dirty| {
            let local_sel = PhysicalRect {
                x: sel.x - (dirty_rect.x - local_dirty.x),
                y: sel.y - (dirty_rect.y - local_dirty.y),
                w: sel.w,
                h: sel.h,
            };
            draw_selected_annotation_overlays(
                sel_pm,
                local_sel,
                state.items,
                state.selected_ids,
                state.editing_text_item_id,
                state.marquee_local,
                s,
                &theme,
            );
        });
    }

    // 2. macOS 原生黑白交替 4pt 虚线选区轮廓 / 异形矢量描边 / 区分物理屏幕形状的窗口吸附边框
    if state.is_hovering {
        if let Some(win) = state.snapped_window {
            draw_window_snap_highlight(
                buf,
                &cache.orig_argb,
                scratch,
                mon_w,
                mon_h,
                win,
                s,
                state.display_corner_radius_pt,
                state.snap_detect_mode == SnapDetectMode::Element,
                &theme,
            );
            let outer_pad = (6.0 * s).ceil() as i32;
            let inner_pad = (6.0 * s).ceil() as i32;
            push_rect_border_strips(
                &mut scratch.cur_overlay_rects,
                win.clamp_to_bounds(mon_w, mon_h),
                outer_pad,
                inner_pad,
                mon_w,
                mon_h,
            );
            // 记录四角圆弧外暗角补丁方块, 确保退出悬停或切换窗口时四角零残影
            let c_sz = (36.0 * s).ceil() as u32;
            let w_clamped = win.clamp_to_bounds(mon_w, mon_h);
            let wx2 = w_clamped
                .x
                .saturating_add(i32::try_from(w_clamped.w).unwrap_or(0));
            let wy2 = w_clamped
                .y
                .saturating_add(i32::try_from(w_clamped.h).unwrap_or(0));
            let c_i = i32::try_from(c_sz).unwrap_or(0);
            for corner in [
                PhysicalRect {
                    x: w_clamped.x,
                    y: w_clamped.y,
                    w: c_sz,
                    h: c_sz,
                },
                PhysicalRect {
                    x: wx2 - c_i,
                    y: w_clamped.y,
                    w: c_sz,
                    h: c_sz,
                },
                PhysicalRect {
                    x: w_clamped.x,
                    y: wy2 - c_i,
                    w: c_sz,
                    h: c_sz,
                },
                PhysicalRect {
                    x: wx2 - c_i,
                    y: wy2 - c_i,
                    w: c_sz,
                    h: c_sz,
                },
            ] {
                let cc = corner.clamp_to_bounds(mon_w, mon_h);
                scratch.record_overlay_rect(cc);
            }
        }
    } else if let Some(sel) = state.selection {
        if let Some(bd_r) = live_backdrop_rect {
            // 背景美化预览开启时, 虚线框标记最终导出画布外框, 保持内部截图卡片圆角/异形与投影清晰无遮挡
            draw_dashed_rect_direct(buf, mon_w, mon_h, bd_r, s, state.is_live_preview);
            let bpad = (4.0 * s).ceil() as i32;
            push_rect_border_strips(
                &mut scratch.cur_overlay_rects,
                bd_r.clamp_to_bounds(mon_w, mon_h),
                bpad,
                bpad,
                mon_w,
                mon_h,
            );
        } else {
            match state.selection_shape {
                SelectionShape::Rect | SelectionShape::Text(_) => {
                    draw_dashed_rect_direct(buf, mon_w, mon_h, sel, s, state.is_live_preview);
                    let bpad = (4.0 * s).ceil() as i32;
                    push_rect_border_strips(
                        &mut scratch.cur_overlay_rects,
                        sel.clamp_to_bounds(mon_w, mon_h),
                        bpad,
                        bpad,
                        mon_w,
                        mon_h,
                    );
                }
                _ => {
                    draw_dashed_shape_outline(
                        buf,
                        scratch,
                        mon_w,
                        mon_h,
                        sel,
                        state.selection_shape,
                        s,
                    );
                    let exp = expand_rect_clamped(sel, (8.0 * s).ceil() as i32, mon_w, mon_h);
                    scratch.record_overlay_rect(exp);
                }
            }
        }

        // 未激活画图工具 (或切换形状/比例) 时绘制现代圆角 L 形角标与侧边药丸手柄
        if state.active_tool.is_none()
            || matches!(
                state.active_tool,
                Some(ActiveTool::Shape | ActiveTool::Aspect)
            )
        {
            let pad = (10.0 * s).ceil() as i32;
            for (kind, handle) in selection_handles(sel, state.scale) {
                scratch.render_subrect(buf, mon_w, mon_h, handle, pad, |h_pm, lh| {
                    draw_selection_handle_glyph(h_pm, lh, kind, s);
                });
            }
        }

        // 马赛克笔刷悬停圆环提示 (有界圆环 subrect)
        if state.active_tool == Some(ActiveTool::Mosaic)
            && state.mosaic_mode == MosaicMode::Brush
            && let Some(cursor) = state.cursor_px
            && sel.contains(cursor)
        {
            let r = (state.mosaic_brush_radius_pt * s).max(4.0);
            let ri = r.ceil() as i32 + (4.0 * s).ceil() as i32;
            let ring_rect = PhysicalRect {
                x: cursor.x - ri,
                y: cursor.y - ri,
                w: u32::try_from(ri * 2 + 1).unwrap_or(1),
                h: u32::try_from(ri * 2 + 1).unwrap_or(1),
            };
            scratch.render_subrect(buf, mon_w, mon_h, ring_rect, 2, |r_pm, lr| {
                let cx = lr.x as f32 + ri as f32 + 0.5;
                let cy = lr.y as f32 + ri as f32 + 0.5;
                draw_circle_stroke(r_pm, cx, cy, r, [0, 0, 0, 160], 2.2 * s);
                draw_circle_stroke(r_pm, cx, cy, r, [255, 255, 255, 235], 1.2 * s);
            });
        }

        // 3. 主/次工具栏: 毛玻璃背板 + 有界合集 subrect 光栅化
        if let Some(main_r) = state.toolbar.main_rect {
            apply_frosted_backdrop(
                buf,
                mon_w,
                mon_h,
                main_r,
                theme.toolbar_radius_pt * s,
                blur_r,
                theme.panel_tint,
                scratch,
            );
            if let Some(sub_r) = state.toolbar.sub_rect {
                apply_frosted_backdrop(
                    buf,
                    mon_w,
                    mon_h,
                    sub_r,
                    theme.sub_radius_pt * s,
                    blur_r,
                    theme.sub_panel_tint,
                    scratch,
                );
            }
            if let Some(ab_r) = state.toolbar.aspect_bar_rect {
                apply_frosted_backdrop(
                    buf,
                    mon_w,
                    mon_h,
                    ab_r,
                    theme.sub_radius_pt * s,
                    blur_r,
                    theme.sub_panel_tint,
                    scratch,
                );
            }
            if let Some(am_r) = state.toolbar.aspect_menu_rect {
                apply_frosted_backdrop(
                    buf,
                    mon_w,
                    mon_h,
                    am_r,
                    theme.sub_radius_pt * s,
                    blur_r,
                    theme.sub_panel_tint,
                    scratch,
                );
            }
            let merge_rect = |a: PhysicalRect, b: PhysicalRect| -> PhysicalRect {
                let x1 = a.x.min(b.x);
                let y1 = a.y.min(b.y);
                let x2 = (a.x + i32::try_from(a.w).unwrap_or(0))
                    .max(b.x + i32::try_from(b.w).unwrap_or(0));
                let y2 = (a.y + i32::try_from(a.h).unwrap_or(0))
                    .max(b.y + i32::try_from(b.h).unwrap_or(0));
                PhysicalRect {
                    x: x1,
                    y: y1,
                    w: u32::try_from((x2 - x1).max(1)).unwrap_or(1),
                    h: u32::try_from((y2 - y1).max(1)).unwrap_or(1),
                }
            };
            let mut union_r = main_r;
            if let Some(sub_r) = state.toolbar.sub_rect {
                union_r = merge_rect(union_r, sub_r);
            }
            if let Some(ab_r) = state.toolbar.aspect_bar_rect {
                union_r = merge_rect(union_r, ab_r);
            }
            if let Some(am_r) = state.toolbar.aspect_menu_rect {
                union_r = merge_rect(union_r, am_r);
            }
            scratch.render_subrect(
                buf,
                mon_w,
                mon_h,
                union_r,
                (12.0 * s).ceil() as i32,
                |tb_pm, local_union| {
                    let origin = PhysicalPx {
                        x: union_r.x - local_union.x,
                        y: union_r.y - local_union.y,
                    };
                    draw_toolbar(tb_pm, state, s, &theme, origin);
                },
            );
            if let Some(ep) = &state.toolbar.emoji_picker
                && let Some(pop_r) = ep.popover_rect
            {
                apply_frosted_backdrop(
                    buf,
                    mon_w,
                    mon_h,
                    pop_r,
                    theme.toolbar_radius_pt * s,
                    blur_r,
                    theme.panel_tint,
                    scratch,
                );
                scratch.render_subrect(
                    buf,
                    mon_w,
                    mon_h,
                    pop_r,
                    (12.0 * s).ceil() as i32,
                    |ep_pm, local_pop| {
                        let origin = PhysicalPx {
                            x: pop_r.x - local_pop.x,
                            y: pop_r.y - local_pop.y,
                        };
                        draw_emoji_picker_popover(ep_pm, state, ep, s, &theme, origin);
                    },
                );
            }
            if let Some(vb) = &state.toolbar.variant_bar {
                apply_frosted_backdrop(
                    buf,
                    mon_w,
                    mon_h,
                    vb.bar_rect,
                    theme.sub_radius_pt * s,
                    blur_r,
                    theme.sub_panel_tint,
                    scratch,
                );
                scratch.render_subrect(
                    buf,
                    mon_w,
                    mon_h,
                    vb.bar_rect,
                    (10.0 * s).ceil() as i32,
                    |vb_pm, local_bar| {
                        let vb_origin = PhysicalPx {
                            x: vb.bar_rect.x - local_bar.x,
                            y: vb.bar_rect.y - local_bar.y,
                        };
                        draw_element_variant_bar(vb_pm, state, vb, s, &theme, vb_origin);
                    },
                );
            }
        }
    }

    // 4. 全屏十字准星直写 (`O(W + H)`)
    if state.show_crosshair
        && let Some(cursor) = state.cursor_px
    {
        draw_crosshair_direct(buf, cursor, mon_w, mon_h, s, state.is_live_preview);
        let ch_pad = (4.0 * s).ceil() as i32;
        let ch_span = u32::try_from(ch_pad * 2 + 1).unwrap_or(1);
        scratch.record_overlay_rect(
            PhysicalRect {
                x: 0,
                y: cursor.y.saturating_sub(ch_pad),
                w: mon_w,
                h: ch_span,
            }
            .clamp_to_bounds(mon_w, mon_h),
        );
        scratch.record_overlay_rect(
            PhysicalRect {
                x: cursor.x.saturating_sub(ch_pad),
                y: 0,
                w: ch_span,
                h: mon_h,
            }
            .clamp_to_bounds(mon_w, mon_h),
        );
    }

    // 5. 悬停角落 `⌘, 设置` 入口胶囊与智能避让辅助快捷键悬浮卡片
    let settings_rect_opt = if state.is_hovering {
        compute_hover_settings_rect(
            state.locale,
            mon_w,
            mon_h,
            state.scale,
            state.display_corner_radius_pt,
            state.show_hover_settings_hint,
        )
    } else {
        None
    };

    if state.is_hovering
        && state.show_shortcut_hud
        && let Some(hud_layout) = compute_shortcut_hud_layout(
            state,
            mon_w,
            mon_h,
            s,
            hud_strings,
            magnifier_box.as_ref().map(|m| m.card_rect),
            badge_layout.as_ref().map(|b| b.0),
            settings_rect_opt,
        )
    {
        apply_frosted_backdrop(
            buf,
            mon_w,
            mon_h,
            hud_layout.rect,
            10.0 * s,
            blur_r,
            [16, 16, 20, 206],
            scratch,
        );
        scratch.render_subrect(
            buf,
            mon_w,
            mon_h,
            hud_layout.rect,
            (8.0 * s).ceil() as i32,
            |hud_pm, local_r| {
                draw_shortcut_hud_card(hud_pm, local_r, &hud_layout, s, &theme);
            },
        );
    }

    if let Some(settings_r) = settings_rect_opt {
        let hovered = state.hovered_toolbar == Some(ToolbarHit::HoverSettings);
        let tint = if hovered {
            [52, 54, 62, 224]
        } else {
            [26, 26, 30, 198]
        };
        let rad = 9.0 * s;
        apply_frosted_backdrop(
            buf,
            mon_w,
            mon_h,
            settings_r,
            rad,
            (blur_r / 2).max(3),
            tint,
            scratch,
        );
        scratch.render_subrect(
            buf,
            mon_w,
            mon_h,
            settings_r,
            (8.0 * s).ceil() as i32,
            |top_pm, local_rect| {
                draw_panel_chrome(top_pm, local_rect, rad, &theme, true);
                let txt = UiStrings::for_locale(state.locale).hover_settings_chip;
                draw_centered_text(
                    top_pm,
                    local_rect,
                    txt,
                    11.0 * s,
                    [240, 242, 246, 255],
                    false,
                );
            },
        );
    }

    // 5. 顶层浮动 HUD Pass: 尺寸/应用名徽章、Tooltip、放大镜全部位于选区框线与十字准星之上
    if let Some((b_rect, label, mono, font_px)) = &badge_layout {
        apply_frosted_backdrop(
            buf,
            mon_w,
            mon_h,
            *b_rect,
            theme.badge_radius_pt * s,
            blur_r,
            [24, 24, 28, 200],
            scratch,
        );
        scratch.render_subrect(
            buf,
            mon_w,
            mon_h,
            *b_rect,
            (8.0 * s).ceil() as i32,
            |top_pm, local_rect| {
                draw_panel_chrome(top_pm, local_rect, theme.badge_radius_pt * s, &theme, false);
                draw_centered_text(
                    top_pm,
                    local_rect,
                    label,
                    *font_px,
                    [245, 245, 247, 255],
                    *mono,
                );
            },
        );
    }

    if !state.is_hovering
        && state.selection.is_some()
        && let Some((tt_rect, tt_text)) = &tooltip_layout
    {
        apply_frosted_backdrop(
            buf,
            mon_w,
            mon_h,
            *tt_rect,
            6.5 * s,
            (blur_r / 2).max(2),
            theme.tooltip_tint,
            scratch,
        );
        scratch.render_subrect(
            buf,
            mon_w,
            mon_h,
            *tt_rect,
            (12.0 * s).ceil() as i32,
            |top_pm, local_rect| {
                draw_panel_chrome(top_pm, local_rect, 6.5 * s, &theme, true);
                draw_centered_text(
                    top_pm,
                    local_rect,
                    tt_text,
                    11.0 * s,
                    [245, 245, 247, 255],
                    false,
                );
            },
        );
    }

    if let Some(mag) = &magnifier_box
        && let Some(cursor) = mag_focus
    {
        apply_frosted_backdrop(
            buf,
            mon_w,
            mon_h,
            mag.card_rect,
            theme.magnifier_radius_pt * s,
            blur_r,
            [22, 22, 26, 214],
            scratch,
        );
        draw_magnifier_pixels(buf, &cache.orig_argb, mon_w, mon_h, cursor, mag);

        let mw = i32::try_from(mon_w).unwrap_or(0);
        let mh = i32::try_from(mon_h).unwrap_or(0);
        let sample = if cursor.x >= 0 && cursor.x < mw && cursor.y >= 0 && cursor.y < mh {
            cache.orig_argb[(cursor.y as usize) * (mon_w as usize) + (cursor.x as usize)]
        } else {
            0
        };
        let sample_rgb = [
            ((sample >> 16) & 0xff) as u8,
            ((sample >> 8) & 0xff) as u8,
            (sample & 0xff) as u8,
        ];
        let grid_dx = mag.grid_rect.x - mag.card_rect.x;
        let grid_dy = mag.grid_rect.y - mag.card_rect.y;
        scratch.render_subrect(
            buf,
            mon_w,
            mon_h,
            mag.card_rect,
            (12.0 * s).ceil() as i32,
            |top_pm, local_card_rect| {
                let local_grid_rect = PhysicalRect {
                    x: local_card_rect.x + grid_dx,
                    y: local_card_rect.y + grid_dy,
                    w: mag.grid_rect.w,
                    h: mag.grid_rect.h,
                };
                draw_magnifier_overlay(
                    top_pm,
                    cursor,
                    sample_rgb,
                    local_card_rect,
                    local_grid_rect,
                    mag.fov_label,
                    s,
                    &theme,
                );
            },
        );
    }

    // 记录本帧持久缓冲状态与 8 点哨兵, 供下一帧 120Hz 增量局部刷新复用
    let next_sentinel = sample_buf_sentinel(&buf[..len], mon_w, mon_h);
    let recorded_rects = std::mem::take(&mut scratch.cur_overlay_rects);
    let mut dirty_batch = crate::render::DirtyRectBatch::full();
    if did_incremental {
        let mut candidate = crate::render::DirtyRectBatch::empty();
        candidate.extend_from_slice(&restored_for_gpu, mon_w, mon_h);
        candidate.extend_from_slice(&recorded_rects, mon_w, mon_h);
        let total_px = (mon_w as u64).saturating_mul(mon_h as u64);
        if !candidate.full
            && total_px > 0
            && candidate.total_area().saturating_mul(100) <= total_px.saturating_mul(65)
        {
            dirty_batch = candidate;
        }
    }
    scratch.last_dirty_batch = dirty_batch;
    if let Some(slot) = scratch
        .buf_states
        .iter_mut()
        .find(|st| st.buf_ptr == buf_ptr)
    {
        slot.cache_ptr = cache_ptr;
        slot.mon_w = mon_w;
        slot.mon_h = mon_h;
        slot.reveal_rect = reveal_rect;
        slot.had_live_preview = state.is_live_preview;
        slot.had_nonrect_mask = has_nonrect_mask;
        slot.had_selection_effects = has_selection_effects;
        slot.overlay_rects = recorded_rects;
        slot.sentinel = next_sentinel;
    } else {
        if scratch.buf_states.len() >= 4 {
            scratch.buf_states.remove(0);
        }
        scratch.buf_states.push(BufBaseState {
            buf_ptr,
            cache_ptr,
            mon_w,
            mon_h,
            reveal_rect,
            had_live_preview: state.is_live_preview,
            had_nonrect_mask: has_nonrect_mask,
            had_selection_effects: has_selection_effects,
            overlay_rects: recorded_rects,
            sentinel: next_sentinel,
        });
    }
}
