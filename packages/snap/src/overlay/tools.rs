use super::*;

impl OverlayApp {
    pub(super) fn reset_tool_state(&mut self) {
        self.commit_active_text_session();
        if let Some(p) = self.plugins.arrow.as_mut() {
            p.reset();
        }
        if let Some(p) = self.plugins.shape_annotate.as_mut() {
            p.reset();
        }
        if let Some(p) = self.plugins.marker.as_mut() {
            p.reset();
        }
        if let Some(p) = self.plugins.counter.as_mut() {
            p.reset();
        }
        if let Some(p) = self.plugins.text.as_mut() {
            p.reset();
        }
        if let Some(p) = self.plugins.sticker.as_mut() {
            p.reset();
        }
        if let Some(p) = self.plugins.emoji.as_mut() {
            p.reset();
        }
        if let Some(p) = self.plugins.mosaic.as_mut() {
            p.reset();
        }
        if let Some(p) = self.plugins.highlight.as_mut() {
            p.reset();
        }
        if let Some(p) = self.plugins.loupe.as_mut() {
            p.reset();
        }
        self.select_drag = None;
        self.shape_text_editing = false;
        self.shape_text_preedit.clear();
        self.aspect_editing_w = false;
        self.aspect_editing_h = false;
        if self.active_tool != Some(ActiveTool::Aspect) {
            self.aspect_menu_open = false;
        }
        self.emoji_picker.search_focused = false;
        self.emoji_picker.search_preedit.clear();
        if self.active_tool != Some(ActiveTool::Emoji) {
            self.emoji_picker.open = false;
            self.emoji_picker.anchor_rect = None;
        }
        self.preview_prims.clear();
    }

    pub(super) fn commit_active_text_session(&mut self) {
        let Some(ts) = self.active_text_session.take() else {
            return;
        };
        let Some(tp) = self.plugins.text.as_ref() else {
            return;
        };
        let clean = ts.text.trim_end_matches('\n').to_string();
        if let Some(item_id) = ts.item_id {
            if clean.trim().is_empty() {
                self.history.delete_ids(&[item_id]);
                self.history.retain_existing(&mut self.selected_ids);
            } else if let Some(existing) = self.history.items().iter().find(|i| i.id == item_id) {
                let before = existing.primitive.clone();
                let after = tp.build_primitive(ts.pos, clean);
                if before != after {
                    self.history.commit_replace(vec![(item_id, before, after)]);
                }
                self.selected_ids = vec![item_id];
            }
        } else if !clean.trim().is_empty() {
            let prim = tp.build_primitive(ts.pos, clean);
            let op = crate::plugin::AnnotationOp {
                tool_id: "builtin.text",
                primitives: vec![prim],
            };
            crate::telemetry::track(crate::telemetry::TelemetryEvent::ToolCommitted {
                tool_id: op.tool_id,
            });
            let new_ids = self.history.push_op(op);
            self.selected_ids = new_ids;
        }
    }

    pub(super) fn deactivate_tool(&mut self) {
        self.active_tool = None;
        self.selected_ids.clear();
        self.reset_tool_state();
    }

    pub(super) fn reset_to_hovering(&mut self) {
        self.mode = InteractionMode::Hovering;
        self.locked_isolated_window = None;
        self.set_hovered_toolbar(None);
        self.deactivate_tool();
        self.history = SceneHistory::new();
        self.history_cursor = None;
        self.invalidate_marker_ocr();
        self.space_held = false;
        self.drag_move_last_px = None;
        for layout in &mut self.toolbar_layouts {
            *layout = ToolbarLayout::default();
        }
        self.toolbar_keys.fill(None);
    }

    pub(super) fn toggle_tool(&mut self, tool: ActiveTool) {
        self.commit_active_text_session();
        self.commit_aspect_field_edit();
        let allowed = match tool {
            ActiveTool::Select | ActiveTool::Shape => true,
            ActiveTool::Arrow => self.plugins.arrow.is_some(),
            ActiveTool::ShapeAnnotate => self.plugins.shape_annotate.is_some(),
            ActiveTool::Marker => self.plugins.marker.is_some(),
            ActiveTool::Counter => self.plugins.counter.is_some(),
            ActiveTool::Text => self.plugins.text.is_some(),
            ActiveTool::Sticker => self.plugins.sticker.is_some(),
            ActiveTool::Emoji => self.plugins.emoji.is_some(),
            ActiveTool::Mosaic => self.plugins.mosaic.is_some(),
            ActiveTool::Highlight => self.plugins.highlight.is_some(),
            ActiveTool::Loupe => self.plugins.loupe.is_some(),
            ActiveTool::Backdrop => self.plugins.backdrop.is_some(),
            ActiveTool::Aspect => self.plugins.aspect_enabled,
        };
        if !allowed {
            return;
        }
        self.emoji_picker.anchor_rect = None;
        if self.active_tool == Some(tool) {
            self.active_tool = None;
            self.emoji_picker.open = false;
            self.aspect_menu_open = false;
        } else {
            self.active_tool = Some(tool);
            self.emoji_picker.open = tool == ActiveTool::Emoji;
            if tool != ActiveTool::Aspect {
                self.aspect_menu_open = false;
            }
        }
        if self.active_tool != Some(ActiveTool::Select) {
            self.selected_ids.clear();
        }
        self.reset_tool_state();
        if let Some((idx, _)) = self.selected_monitor_and_rect() {
            self.sync_tool_scale(idx);
            if self.active_tool == Some(ActiveTool::Marker) {
                self.ensure_marker_text_lines();
            }
        }
    }

    pub(super) fn restyle_selected_arrows(&mut self) {
        let Some(arrow) = self.plugins.arrow.as_ref() else {
            return;
        };
        if self.selected_ids.is_empty() {
            return;
        }
        let color = arrow.color;
        let stroke_px = arrow.stroke_px();
        let style = arrow.style;
        let mut edits = Vec::new();
        for item in self.history.items() {
            if self.selected_ids.contains(&item.id)
                && let DrawPrimitive::Arrow { start, end, .. } = item.primitive
            {
                let after = DrawPrimitive::Arrow {
                    start,
                    end,
                    color,
                    stroke_px,
                    style,
                };
                edits.push((item.id, item.primitive.clone(), after));
            }
        }
        self.history.commit_replace(edits);
    }

    pub(super) fn restyle_selected_shapes(&mut self) {
        let Some(shape) = self.plugins.shape_annotate.as_ref() else {
            return;
        };
        if self.selected_ids.is_empty() {
            return;
        }
        let color = shape.color;
        let stroke_px = shape.stroke_px();
        let kind = shape.kind;
        let filled = shape.filled;
        let mut edits = Vec::new();
        for item in self.history.items() {
            if self.selected_ids.contains(&item.id)
                && let DrawPrimitive::ShapeAnnotate { x, y, w, h, .. } = item.primitive
            {
                let after = DrawPrimitive::ShapeAnnotate {
                    kind,
                    filled,
                    x,
                    y,
                    w,
                    h,
                    color,
                    stroke_px,
                };
                edits.push((item.id, item.primitive.clone(), after));
            }
        }
        self.history.commit_replace(edits);
    }

    pub(super) fn restyle_selected_texts(&mut self) {
        let Some(tp) = self.plugins.text.as_ref() else {
            return;
        };
        if self.selected_ids.is_empty() {
            return;
        }
        let editing_id = self.active_text_session.as_ref().and_then(|ts| ts.item_id);
        let color = tp.color;
        let font_px = tp.font_px();
        let style = tp.style;
        let mut edits = Vec::new();
        for item in self.history.items() {
            if editing_id == Some(item.id) {
                continue;
            }
            if self.selected_ids.contains(&item.id)
                && let DrawPrimitive::TextSticker { pos, ref text, .. } = item.primitive
            {
                let after = DrawPrimitive::TextSticker {
                    pos,
                    text: text.clone(),
                    color,
                    font_px,
                    style,
                };
                edits.push((item.id, item.primitive.clone(), after));
            }
        }
        self.history.commit_replace(edits);
    }

    pub(super) fn hit_test_active_text(&self, local_pt: CanvasLocalPt, tol: f32) -> bool {
        let Some(ts) = self.active_text_session.as_ref() else {
            return false;
        };
        let (font_px, style) = self
            .plugins
            .text
            .as_ref()
            .map_or((24.0, TextStyle::Badge), |p| (p.font_px(), p.style));
        let (pad_x, pad_y) = match style {
            TextStyle::Badge => {
                let (bx, by) = text_badge_padding(font_px);
                let (ex, ey) = text_edit_box_padding(font_px);
                (bx.max(ex), by.max(ey))
            }
            TextStyle::Sticker => text_edit_box_padding(font_px),
        };
        let combined = compose_text_with_preedit(&ts.text, ts.cursor, &ts.preedit);
        let (tw, th) = if combined.is_empty() {
            let ph = V4UiStrings::for_locale(self.locale).text_placeholder;
            let (pw, ph_h) = measure_text_sticker_styled(ph, font_px, style);
            (pw.max(font_px * 3.0), ph_h)
        } else {
            measure_text_sticker_styled(&combined, font_px, style)
        };
        local_pt.x >= ts.pos.x - pad_x - tol
            && local_pt.x <= ts.pos.x + tw + pad_x + tol
            && local_pt.y >= ts.pos.y - pad_y - tol
            && local_pt.y <= ts.pos.y + th + pad_y + tol
    }

    pub(super) fn is_double_click_on_text(&mut self, item_id: u64, pos: PhysicalPx) -> bool {
        let now = Instant::now();
        if let Some((last_t, last_id, last_p)) = self.last_text_click
            && last_id == item_id
            && last_t.elapsed() < Duration::from_millis(380)
            && (pos.x - last_p.x).abs() <= 8
            && (pos.y - last_p.y).abs() <= 8
        {
            self.last_text_click = None;
            return true;
        }
        self.last_text_click = Some((now, item_id, pos));
        false
    }

    pub(super) fn open_text_item_for_editing(
        &mut self,
        item_id: u64,
        scale: f32,
        click_local: Option<CanvasLocalPt>,
    ) -> bool {
        let Some(item) = self.history.items().iter().find(|i| i.id == item_id) else {
            return false;
        };
        let DrawPrimitive::TextSticker {
            pos: tpos,
            text,
            color,
            font_px,
            style,
        } = &item.primitive
        else {
            return false;
        };
        let tpos = *tpos;
        let text = text.clone();
        let color = *color;
        let font_px = *font_px;
        let style = *style;
        let Some(tp) = self.plugins.text.as_mut() else {
            return false;
        };
        tp.font_pt = (font_px / scale.max(1.0)).clamp(12.0, 72.0);
        tp.color = color;
        tp.style = style;
        if let Some(c_idx) = ARROW_PALETTE.iter().position(|c| *c == color) {
            self.text_color_idx = c_idx;
        }
        let cursor = click_local.map_or(text.len(), |pt| {
            hit_test_text_cursor_styled(&text, tpos, font_px, pt, style == TextStyle::Badge)
        });
        self.active_tool = Some(ActiveTool::Text);
        self.selected_ids = vec![item_id];
        self.select_drag = None;
        self.active_text_session = Some(ActiveTextSession {
            item_id: Some(item_id),
            pos: tpos,
            text,
            cursor,
            preedit: String::new(),
        });
        true
    }

    pub(super) fn restyle_selected_callouts(&mut self) {
        let Some(sp) = self.plugins.sticker.as_ref() else {
            return;
        };
        if self.selected_ids.is_empty() {
            return;
        }
        let color = sp.color;
        let mut edits = Vec::new();
        for item in self.history.items() {
            if self.selected_ids.contains(&item.id)
                && let DrawPrimitive::CalloutSticker {
                    center,
                    size_px,
                    kind,
                    pointer_angle,
                    ..
                } = item.primitive
            {
                let after = DrawPrimitive::CalloutSticker {
                    center,
                    size_px,
                    kind,
                    color,
                    pointer_angle,
                };
                edits.push((item.id, item.primitive.clone(), after));
            }
        }
        self.history.commit_replace(edits);
    }

    pub(super) fn restyle_selected_emojis(&mut self) {
        let Some(ep) = self.plugins.emoji.as_ref() else {
            return;
        };
        if self.selected_ids.is_empty() {
            return;
        }
        let next_sz = ep.size_px();
        let mut edits = Vec::new();
        for item in self.history.items() {
            if self.selected_ids.contains(&item.id)
                && let DrawPrimitive::EmojiSticker {
                    center, ref emoji, ..
                } = item.primitive
            {
                let after = DrawPrimitive::EmojiSticker {
                    center,
                    size_px: next_sz,
                    emoji: emoji.clone(),
                };
                edits.push((item.id, item.primitive.clone(), after));
            }
        }
        self.history.commit_replace(edits);
    }

    pub(super) fn restyle_selected_emojis_glyph(&mut self, next_emoji: &str) {
        if self.selected_ids.is_empty() {
            return;
        }
        let mut edits = Vec::new();
        for item in self.history.items() {
            if self.selected_ids.contains(&item.id)
                && let DrawPrimitive::EmojiSticker {
                    center, size_px, ..
                } = item.primitive
            {
                let after = DrawPrimitive::EmojiSticker {
                    center,
                    size_px,
                    emoji: next_emoji.to_string(),
                };
                if after != item.primitive {
                    edits.push((item.id, item.primitive.clone(), after));
                }
            }
        }
        self.history.commit_replace(edits);
    }

    /// 响应选中元素旁浮现的衍生/变种形态条点击: 原地变更当前选中元素并支持 `Cmd+Z` 撤销, 同时同步对应工具预设.
    pub(super) fn apply_element_variant(&mut self, variant: ElementVariantHit) {
        let Some(&target_id) = self.selected_ids.first() else {
            return;
        };
        let Some(before) = self
            .history
            .items()
            .iter()
            .find(|i| i.id == target_id)
            .map(|i| i.primitive.clone())
        else {
            return;
        };
        let scale = self.selected_monitor_scale().max(1.0);
        let mut after = before.clone();

        match variant {
            ElementVariantHit::ArrowStyle(next_style) => {
                if let Some(arrow) = self.plugins.arrow.as_mut() {
                    arrow.style = next_style;
                }
                if let DrawPrimitive::Arrow { style, .. } = &mut after {
                    *style = next_style;
                }
            }
            ElementVariantHit::ShapeKind(next_kind) => {
                if let Some(shape) = self.plugins.shape_annotate.as_mut() {
                    shape.kind = next_kind;
                }
                if let DrawPrimitive::ShapeAnnotate { kind, .. } = &mut after {
                    *kind = next_kind;
                }
            }
            ElementVariantHit::ShapeFilled(next_filled) => {
                if let Some(shape) = self.plugins.shape_annotate.as_mut() {
                    shape.filled = next_filled;
                }
                if let DrawPrimitive::ShapeAnnotate { filled, .. } = &mut after {
                    *filled = next_filled;
                }
            }
            ElementVariantHit::StickerKind(next_kind) => {
                if let Some(sp) = self.plugins.sticker.as_mut() {
                    sp.kind = next_kind;
                }
                if let DrawPrimitive::CalloutSticker { kind, .. } = &mut after {
                    *kind = next_kind;
                }
            }
            ElementVariantHit::StickerPointer => {
                if let DrawPrimitive::CalloutSticker { pointer_angle, .. } = &mut after {
                    let next_on = pointer_angle.is_none();
                    *pointer_angle = next_on.then_some(-std::f32::consts::FRAC_PI_4);
                    if let Some(sp) = self.plugins.sticker.as_mut() {
                        sp.pointer_mode = next_on;
                    }
                }
            }
            ElementVariantHit::TextStyle(next_style) => {
                if let Some(tp) = self.plugins.text.as_mut() {
                    tp.style = next_style;
                }
                if let DrawPrimitive::TextSticker { style, .. } = &mut after {
                    *style = next_style;
                }
            }
            ElementVariantHit::HighlightRounded(rounded) => {
                if let Some(hl) = self.plugins.highlight.as_mut() {
                    hl.set_rounded(rounded);
                }
                if let DrawPrimitive::SpotlightHighlight {
                    w,
                    h,
                    corner_radius_px,
                    ..
                } = &mut after
                {
                    *corner_radius_px = self
                        .plugins
                        .highlight
                        .as_ref()
                        .map_or(if rounded { 12.0 * scale } else { 0.0 }, |hl| {
                            hl.corner_radius_px(*w, *h)
                        });
                }
            }
            ElementVariantHit::HighlightRadiusStep(delta) => {
                if let DrawPrimitive::SpotlightHighlight {
                    w,
                    h,
                    corner_radius_px,
                    ..
                } = &mut after
                {
                    let cur_pt = (*corner_radius_px / scale.max(1.0)).clamp(0.0, 36.0);
                    let next_pt = if delta == 0 {
                        if cur_pt >= 0.5 { 0.0 } else { 12.0 }
                    } else {
                        (cur_pt + f32::from(delta) * 4.0).clamp(0.0, 36.0)
                    };
                    if let Some(hl) = self.plugins.highlight.as_mut() {
                        hl.set_corner_radius_pt(next_pt);
                        *corner_radius_px = hl.corner_radius_px(*w, *h);
                    } else {
                        *corner_radius_px = if next_pt < 0.5 {
                            0.0
                        } else {
                            (next_pt * scale.max(1.0)).min(*w * 0.45).min(*h * 0.45)
                        };
                    }
                }
            }
            ElementVariantHit::HighlightOutline => {
                if let DrawPrimitive::SpotlightHighlight { show_outline, .. } = &mut after {
                    *show_outline = !*show_outline;
                    if let Some(hl) = self.plugins.highlight.as_mut() {
                        hl.show_outline = *show_outline;
                    }
                }
            }
            ElementVariantHit::HighlightOutlineColor(idx) => {
                if let Some(&c) = HIGHLIGHT_OUTLINE_PALETTE.get(idx) {
                    self.highlight_outline_color_idx = idx;
                    if let Some(hl) = self.plugins.highlight.as_mut() {
                        hl.outline_color = c;
                    }
                    if let DrawPrimitive::SpotlightHighlight { outline_color, .. } = &mut after {
                        *outline_color = c;
                    }
                }
            }
            ElementVariantHit::HighlightOutlineWidth(idx) => {
                if let Some(&w_pt) = HIGHLIGHT_OUTLINE_WIDTHS.get(idx) {
                    self.highlight_outline_width_idx = Some(idx);
                    if let Some(hl) = self.plugins.highlight.as_mut() {
                        hl.set_outline_width_pt(w_pt);
                    }
                    if let DrawPrimitive::SpotlightHighlight {
                        outline_width_px, ..
                    } = &mut after
                    {
                        *outline_width_px = (w_pt * scale.max(1.0)).clamp(
                            MIN_HIGHLIGHT_OUTLINE_PT * scale.max(1.0),
                            MAX_HIGHLIGHT_OUTLINE_PT * scale.max(1.0),
                        );
                    }
                }
            }
            ElementVariantHit::MarkerStyle(next_style) => {
                if let Some(marker) = self.plugins.marker.as_mut() {
                    marker.style = next_style;
                }
                if let DrawPrimitive::MarkerStroke { style, .. } = &mut after {
                    *style = next_style;
                }
            }
            ElementVariantHit::HighlightDim(idx) => {
                if let Some(&alpha) = HIGHLIGHT_DIM_PRESETS.get(idx) {
                    if let Some(hl) = self.plugins.highlight.as_mut() {
                        hl.dim_alpha = alpha;
                    }
                    if let DrawPrimitive::SpotlightHighlight { dim_alpha, .. } = &mut after {
                        *dim_alpha = alpha;
                    }
                }
            }
            ElementVariantHit::LoupeDrag(mode) => {
                if let Some(lp) = self.plugins.loupe.as_mut() {
                    lp.drag_mode = mode;
                }
                return;
            }
            ElementVariantHit::LoupeZoom(idx) => {
                if let Some(&z) = LOUPE_ZOOMS.get(idx) {
                    self.loupe_zoom_idx = Some(idx);
                    if let Some(lp) = self.plugins.loupe.as_mut() {
                        lp.zoom = z;
                    }
                    if let DrawPrimitive::MagnifierLoupe { zoom, .. } = &mut after {
                        *zoom = z;
                    }
                }
            }
            ElementVariantHit::MosaicBlock(idx) => {
                if let Some(&block_pt) = MOSAIC_BLOCK_SIZES.get(idx) {
                    self.mosaic_block_idx = Some(idx);
                    if let Some(m) = self.plugins.mosaic.as_mut() {
                        m.block_pt = block_pt;
                    }
                    let next_px = ((block_pt as f32) * scale).round().max(4.0) as u32;
                    match &mut after {
                        DrawPrimitive::PixelateRect { block_px, .. }
                        | DrawPrimitive::PixelateStroke { block_px, .. } => {
                            *block_px = next_px;
                        }
                        _ => {}
                    }
                }
            }
            ElementVariantHit::CounterStep(delta) => {
                if delta == 0 {
                    return;
                }
                if let DrawPrimitive::StepCounter { number, .. } = &mut after {
                    let next_num = if delta < 0 {
                        number.saturating_sub(1).max(1)
                    } else {
                        number.saturating_add(1).min(999)
                    };
                    *number = next_num;
                    if let Some(cp) = self.plugins.counter.as_mut() {
                        cp.next_number = next_num.saturating_add(1).min(999);
                    }
                }
            }
            ElementVariantHit::EmojiSwap => {
                if self.plugins.emoji.is_some() {
                    let anchor = self.selected_monitor_and_rect().map(|(mon_idx, sel)| {
                        self.toolbar_layouts
                            .get(mon_idx)
                            .and_then(|tl| tl.variant_bar.as_ref())
                            .map(|vb| vb.bar_rect)
                            .unwrap_or_else(|| {
                                let b = before.bounds();
                                PhysicalRect {
                                    x: sel.x + b.min_x.floor() as i32,
                                    y: sel.y + b.min_y.floor() as i32,
                                    w: b.width().ceil().max(1.0) as u32,
                                    h: b.height().ceil().max(1.0) as u32,
                                }
                            })
                    });
                    self.emoji_picker.anchor_rect = anchor;
                    self.emoji_picker.open = true;
                    self.emoji_picker.search_focused = false;
                    self.emoji_picker.search_preedit.clear();
                    self.selected_ids = vec![target_id];
                }
                return;
            }
        }

        if after != before {
            self.history
                .commit_replace(vec![(target_id, before, after)]);
        }
    }

    pub(super) fn restyle_selected_loupes(&mut self, update_zoom: bool, update_border: bool) {
        let Some(lp) = self.plugins.loupe.as_ref() else {
            return;
        };
        let target_ids: Vec<u64> = if !self.selected_ids.is_empty() {
            self.selected_ids.clone()
        } else if let Some(last) = self
            .history
            .items()
            .iter()
            .rev()
            .find(|it| matches!(it.primitive, DrawPrimitive::MagnifierLoupe { .. }))
        {
            vec![last.id]
        } else {
            return;
        };
        let next_zoom = lp.zoom.clamp(1.2, 6.0);
        let next_border = lp.border_px();
        let mut edits = Vec::new();
        for item in self.history.items() {
            if target_ids.contains(&item.id)
                && let DrawPrimitive::MagnifierLoupe {
                    center,
                    sample_center,
                    radius_px,
                    zoom,
                    border_px,
                } = item.primitive
            {
                let after = DrawPrimitive::MagnifierLoupe {
                    center,
                    sample_center,
                    radius_px,
                    zoom: if update_zoom { next_zoom } else { zoom },
                    border_px: if update_border {
                        next_border
                    } else {
                        border_px
                    },
                };
                edits.push((item.id, item.primitive.clone(), after));
            }
        }
        self.history.commit_replace(edits);
    }

    pub(super) fn restyle_selected_highlights(&mut self) {
        let Some(highlight) = self.plugins.highlight.as_ref() else {
            return;
        };
        if self.selected_ids.is_empty() {
            return;
        }
        let mut edits = Vec::new();
        for item in self.history.items() {
            if self.selected_ids.contains(&item.id)
                && let DrawPrimitive::SpotlightHighlight { x, y, w, h, .. } = item.primitive
            {
                let after = DrawPrimitive::SpotlightHighlight {
                    x,
                    y,
                    w,
                    h,
                    corner_radius_px: highlight.corner_radius_px(w, h),
                    dim_alpha: highlight.dim_alpha,
                    show_outline: highlight.show_outline,
                    outline_color: highlight.outline_color,
                    outline_width_px: highlight.outline_width_px(),
                };
                edits.push((item.id, item.primitive.clone(), after));
            }
        }
        self.history.commit_replace(edits);
    }

    pub(super) fn restyle_selected_markers(&mut self, update_width: bool) {
        let Some(marker) = self.plugins.marker.as_ref() else {
            return;
        };
        if self.selected_ids.is_empty() {
            return;
        }
        let color = marker.color;
        let next_width_px = marker.width_px();
        let style = marker.style;
        let mut edits = Vec::new();
        for item in self.history.items() {
            if self.selected_ids.contains(&item.id)
                && let DrawPrimitive::MarkerStroke {
                    ref points,
                    width_px,
                    snapped,
                    ..
                } = item.primitive
            {
                let after = DrawPrimitive::MarkerStroke {
                    points: points.clone(),
                    color,
                    width_px: if update_width && !snapped {
                        next_width_px
                    } else {
                        width_px
                    },
                    snapped,
                    style,
                };
                edits.push((item.id, item.primitive.clone(), after));
            }
        }
        self.history.commit_replace(edits);
    }

    pub(super) fn restyle_selected_counters(&mut self) {
        let Some(counter) = self.plugins.counter.as_ref() else {
            return;
        };
        if self.selected_ids.is_empty() {
            return;
        }
        let color = counter.color;
        let radius_px = counter.radius_px();
        let mut edits = Vec::new();
        for item in self.history.items() {
            if self.selected_ids.contains(&item.id)
                && let DrawPrimitive::StepCounter { center, number, .. } = item.primitive
            {
                let after = DrawPrimitive::StepCounter {
                    center,
                    number,
                    color,
                    radius_px,
                };
                edits.push((item.id, item.primitive.clone(), after));
            }
        }
        self.history.commit_replace(edits);
    }

    pub(super) fn apply_pixel_snap(&mut self) {
        if !self.plugins.pixel_snap_enabled {
            return;
        }
        let Some((mon_idx, sel)) = self.selected_monitor_and_rect() else {
            return;
        };
        let Some(surf) = self.surfaces.get(mon_idx) else {
            return;
        };
        let (clamped, crop_rgba) = crop_argb_rect_to_rgba(&surf.cache, sel);
        if clamped.w < 8 || clamped.h < 8 {
            return;
        }
        let local_sel = PhysicalRect {
            x: 0,
            y: 0,
            w: clamped.w,
            h: clamped.h,
        };
        let Some(tight) = compute_tight_content_bounds(&crop_rgba, clamped.w, clamped.h, local_sel)
        else {
            return;
        };
        let next = PhysicalRect {
            x: clamped.x + tight.x,
            y: clamped.y + tight.y,
            w: tight.w,
            h: tight.h,
        };
        self.selected_window_id = None;
        self.mode = InteractionMode::Selected {
            monitor_idx: mon_idx,
            rect: next,
        };
        self.sync_tool_scale(mon_idx);
        self.on_selection_changed();
    }

    pub(super) fn invalidate_marker_ocr(&mut self) {
        self.marker_ocr_generation.fetch_add(1, Ordering::AcqRel);
        self.marker_ocr_key = None;
        self.marker_ocr_pending = None;
        // 保留 marker_ocr_rx 作为单飞行哨兵: 仍在运行的旧 worker 结果到达后会被丢弃,
        // 期间新请求只排队最新选区, 不再并发 spawn 更多 Vision OCR 线程.
        if let Some(marker) = self.plugins.marker.as_mut() {
            marker.clear_text_lines();
        }
    }

    pub(super) fn on_selection_changed(&mut self) {
        self.invalidate_marker_ocr();
        if self.active_tool == Some(ActiveTool::Marker) {
            self.ensure_marker_text_lines();
        }
    }

    pub(super) fn ensure_marker_text_lines(&mut self) {
        if self.active_tool != Some(ActiveTool::Marker) {
            return;
        }
        if !self.plugins.marker.as_ref().is_some_and(|m| m.text_snap) {
            return;
        }
        let Some((mon_idx, sel)) = self.selected_monitor_and_rect() else {
            return;
        };
        let Some(surf) = self.surfaces.get(mon_idx) else {
            return;
        };
        let clamped = sel.clamp_to_bounds(surf.cache.width_px, surf.cache.height_px);
        if clamped.w < 16 || clamped.h < 16 {
            return;
        }
        let key = (mon_idx, clamped);
        if self.marker_ocr_key == Some(key) {
            return;
        }
        if let Some(marker) = self.plugins.marker.as_mut() {
            marker.clear_text_lines();
        }
        self.marker_ocr_key = Some(key);
        // 轻量去抖: 快速连续选中/缩放仅在停顿后启动一次最新选区 OCR; 单飞行限制由 marker_ocr_rx 保证.
        self.marker_ocr_pending = Some(MarkerOcrPending {
            key,
            due: Instant::now() + MARKER_OCR_DEBOUNCE,
        });
    }

    pub(super) fn start_marker_ocr_worker(&mut self) {
        let Some(pending) = self.marker_ocr_pending.take() else {
            return;
        };
        let key = pending.key;
        if self.marker_ocr_key != Some(key) || self.marker_ocr_rx.is_some() {
            return;
        }
        let Some(surf) = self.surfaces.get(key.0) else {
            self.marker_ocr_key = None;
            return;
        };
        let orig_argb = Arc::clone(&surf.cache.orig_argb);
        let stride_px = surf.cache.width_px;
        let locale = self.locale;
        let (tx, rx) = mpsc::channel();
        let generation = Arc::clone(&self.marker_ocr_generation);
        let token = generation.load(Ordering::Acquire);
        self.marker_ocr_rx = Some(rx);
        std::thread::spawn(move || {
            if generation.load(Ordering::Acquire) != token {
                return;
            }
            let ocr_started = Instant::now();
            let lines = detect_text_lines_from_argb_crop(&orig_argb, stride_px, key.1, locale);
            crate::telemetry::track(crate::telemetry::TelemetryEvent::MarkerOcrCompleted {
                lines: u64::try_from(lines.len()).unwrap_or(0),
                tiled: key.1.w > 1800 || key.1.h > 1800,
                duration_ms: u64::try_from(ocr_started.elapsed().as_millis()).unwrap_or(u64::MAX),
                ok: true,
            });
            if generation.load(Ordering::Acquire) != token {
                return;
            }
            let _ = tx.send((key, token, lines));
        });
    }

    pub(super) fn poll_marker_ocr(&mut self) {
        let recv_result = self.marker_ocr_rx.as_ref().map(|rx| rx.try_recv());
        match recv_result {
            Some(Ok((key, token, lines))) => {
                self.marker_ocr_rx = None;
                if self.marker_ocr_key == Some(key)
                    && self.marker_ocr_generation.load(Ordering::Acquire) == token
                {
                    if let Some(marker) = self.plugins.marker.as_mut() {
                        marker.set_text_lines(lines);
                    }
                    if self.active_tool == Some(ActiveTool::Marker)
                        && let Some(rect) = match self.mode {
                            InteractionMode::DrawingTool { monitor_idx, rect }
                                if monitor_idx == key.0 =>
                            {
                                Some(rect)
                            }
                            _ => None,
                        }
                        && let Some(pos) = self.cursor_px_per_mon.get(key.0).copied().flatten()
                    {
                        let mods = self.current_modifiers();
                        let _ = self.dispatch_tool_event(ToolEvent::PointerMove {
                            pos: clamp_to_canvas(rect, pos),
                            modifiers: mods,
                        });
                    }
                    self.update_cursor_icon(key.0);
                    if let Some(surf) = self.surfaces.get(key.0) {
                        surf.window.request_redraw();
                    }
                }
            }
            Some(Err(mpsc::TryRecvError::Empty)) => {}
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.marker_ocr_rx = None;
            }
            None => {}
        }
        if self.marker_ocr_rx.is_none()
            && let Some(pending) = self.marker_ocr_pending
            && Instant::now() >= pending.due
        {
            self.start_marker_ocr_worker();
        }
    }

    pub(super) fn hovered_marker_line_for_monitor(&self, idx: usize) -> Option<CanvasBounds> {
        if self.modifiers.alt_key() || self.active_tool != Some(ActiveTool::Marker) {
            return None;
        }
        let marker = self.plugins.marker.as_ref()?;
        let InteractionMode::Selected { monitor_idx, rect } = self.mode else {
            return None;
        };
        if monitor_idx != idx || self.select_drag.is_some() {
            return None;
        }
        let pos = self.cursor_px_per_mon[idx]?;
        if !rect.contains(pos) {
            return None;
        }
        if self
            .toolbar_layouts
            .get(idx)
            .is_some_and(|tb| tb.hit_test(pos).is_some())
        {
            return None;
        }
        let scale = self.surfaces.get(idx)?.meta.scale_factor as f32;
        let local = rect.to_canvas_local(pos);
        if self
            .hit_test_interactive_annotation(local, 8.0 * scale)
            .is_some()
        {
            return None;
        }
        marker.hovered_text_band(local, false)
    }

    pub(super) fn commit_aspect_field_edit(&mut self) {
        if !self.aspect_editing_w && !self.aspect_editing_h {
            return;
        }
        let editing_w = self.aspect_editing_w;
        let editing_h = self.aspect_editing_h;
        self.aspect_editing_w = false;
        self.aspect_editing_h = false;
        let Some((mon_idx, sel)) = self.selected_monitor_and_rect() else {
            return;
        };
        let Some(surf) = self.surfaces.get(mon_idx) else {
            return;
        };
        let target_w = if editing_w {
            self.aspect_width_input.trim().parse::<u32>().ok()
        } else {
            None
        };
        let target_h = if editing_h {
            self.aspect_height_input.trim().parse::<u32>().ok()
        } else {
            None
        };
        if target_w.is_some() || target_h.is_some() {
            let next = set_explicit_dimensions(
                sel,
                target_w,
                target_h,
                self.aspect_preset,
                surf.cache.width_px,
                surf.cache.height_px,
            );
            self.selected_window_id = None;
            self.mode = InteractionMode::Selected {
                monitor_idx: mon_idx,
                rect: next,
            };
            self.on_selection_changed();
        }
    }

    /// 跨工具统一元素命中检测: 无论当前激活哪个标注工具 (放大镜/箭头/文字/Emoji/马赛克/高亮/荧光笔等),
    /// 悬停或点击任意已有元素均优先响应对该元素的操作意图 (选中、拖拽、缩放、删除、双击编辑文字),
    /// 仅在空白画布区域才由当前工具新建标注.
    pub(super) fn hit_test_interactive_annotation(
        &self,
        local_pt: CanvasLocalPt,
        tol: f32,
    ) -> Option<u64> {
        let editing_id = self.active_text_session.as_ref().and_then(|ts| ts.item_id);
        let skip_mosaic_brush_stroke = self.active_tool == Some(ActiveTool::Mosaic)
            && self
                .plugins
                .mosaic
                .as_ref()
                .is_some_and(|p| p.mode == MosaicMode::Brush);
        let highlight_full_area = matches!(
            self.active_tool,
            None | Some(ActiveTool::Select | ActiveTool::Highlight)
        );
        let marker_tight_tol = if self.active_tool == Some(ActiveTool::Marker) {
            tol.min(4.0)
        } else {
            tol
        };
        hit_test_interactive_items(
            self.history.items(),
            local_pt,
            tol,
            marker_tight_tol,
            editing_id,
            skip_mosaic_brush_stroke,
            highlight_full_area,
        )
    }

    pub(super) fn keep_active_text_in_canvas(&mut self, include_placeholder: bool) {
        let Some((idx, rect)) = self.selected_monitor_and_rect() else {
            return;
        };
        let scale = self
            .surfaces
            .get(idx)
            .map_or(1.0, |s| s.meta.scale_factor as f32);
        let (font_px, style) = self
            .plugins
            .text
            .as_ref()
            .map_or((24.0 * scale.max(1.0), TextStyle::Badge), |p| {
                (p.font_px(), p.style)
            });
        let placeholder = if include_placeholder {
            V4UiStrings::for_locale(self.locale).text_placeholder
        } else {
            ""
        };
        if let Some(ts) = self.active_text_session.as_mut() {
            ts.pos = clamp_text_pos_in_canvas(
                ts.pos,
                &ts.text,
                ts.cursor,
                &ts.preedit,
                placeholder,
                font_px,
                style,
                rect.w as f32,
                rect.h as f32,
                scale,
            );
        }
    }

    pub(super) fn begin_annotation_selection(
        &mut self,
        idx: usize,
        rect: PhysicalRect,
        pos: PhysicalPx,
    ) -> bool {
        self.sync_tool_scale(idx);
        let scale = self.surfaces[idx].meta.scale_factor as f32;
        let local_pt = rect.to_canvas_local(pos);
        if let Some((item_id, is_start, origin)) = self.find_arrow_handle_at(local_pt, 13.0 * scale)
        {
            self.select_drag = Some(SelectDragMode::ArrowHandle {
                item_id,
                is_start,
                origin,
            });
            return true;
        }
        if let Some((item_id, origin)) = self.find_sticker_pointer_handle_at(local_pt, 13.0 * scale)
        {
            self.select_drag = Some(SelectDragMode::StickerPointerHandle { item_id, origin });
            return true;
        }
        if let Some((item_id, handle, origin)) =
            self.find_annotation_resize_handle_at(local_pt, 13.0 * scale)
        {
            self.select_drag = Some(SelectDragMode::ResizeAnnotation {
                item_id,
                handle,
                origin,
                canvas_w: rect.w as f32,
                canvas_h: rect.h as f32,
            });
            return true;
        }
        let Some(hit_id) = self.hit_test_interactive_annotation(local_pt, 8.0 * scale) else {
            return false;
        };
        if self.modifiers.shift_key() {
            if let Some(p) = self.selected_ids.iter().position(|id| *id == hit_id) {
                self.selected_ids.remove(p);
            } else {
                self.selected_ids.push(hit_id);
            }
            return true;
        }
        if !self.selected_ids.contains(&hit_id) {
            self.selected_ids.clear();
            self.selected_ids.push(hit_id);
        }

        // 若命中放大镜且开启了"移内容"模式或按住 Alt 键, 固定镜框位置仅拖拽内部采样画面
        let pan_loupe = self.modifiers.alt_key()
            || self
                .plugins
                .loupe
                .as_ref()
                .is_some_and(|l| l.drag_mode == LoupeDragMode::Content);
        if pan_loupe
            && let Some(it) = self.history.items().iter().find(|i| i.id == hit_id)
            && matches!(it.primitive, DrawPrimitive::MagnifierLoupe { .. })
        {
            self.select_drag = Some(SelectDragMode::PanningLoupeContent {
                item_id: hit_id,
                start_local: local_pt,
                origin: it.primitive.clone(),
                canvas_w: rect.w as f32,
                canvas_h: rect.h as f32,
            });
            return true;
        }

        let origins = self
            .history
            .items()
            .iter()
            .filter(|it| self.selected_ids.contains(&it.id))
            .map(|it| (it.id, it.primitive.clone()))
            .collect();
        self.select_drag = Some(SelectDragMode::MovingItems {
            start_local: local_pt,
            origins,
        });
        true
    }

    pub(super) fn handle_toolbar_hit(&mut self, hit: ToolbarHit, event_loop: &ActiveEventLoop) {
        if !matches!(
            hit,
            ToolbarHit::ToolColor(_)
                | ToolbarHit::TextStyleMode(_)
                | ToolbarHit::TextFontSize(_)
                | ToolbarHit::TextFreeSize
                | ToolbarHit::PanelBackground
        ) {
            self.commit_active_text_session();
        }
        if !matches!(
            hit,
            ToolbarHit::AspectWidthField | ToolbarHit::AspectHeightField
        ) {
            self.commit_aspect_field_edit();
        }
        if !matches!(
            hit,
            ToolbarHit::AspectDropdownToggle | ToolbarHit::PanelBackground
        ) {
            self.aspect_menu_open = false;
        }
        match hit {
            ToolbarHit::Button(ToolbarButton::Select) => self.toggle_tool(ActiveTool::Select),
            ToolbarHit::Button(ToolbarButton::Shape) => self.toggle_tool(ActiveTool::Shape),
            ToolbarHit::Button(ToolbarButton::PixelSnap) => self.apply_pixel_snap(),
            ToolbarHit::Button(ToolbarButton::Arrow) => self.toggle_tool(ActiveTool::Arrow),
            ToolbarHit::Button(ToolbarButton::ShapeAnnotate) => {
                self.toggle_tool(ActiveTool::ShapeAnnotate);
            }
            ToolbarHit::Button(ToolbarButton::Marker) => self.toggle_tool(ActiveTool::Marker),
            ToolbarHit::Button(ToolbarButton::Counter) => self.toggle_tool(ActiveTool::Counter),
            ToolbarHit::Button(ToolbarButton::Text) => self.toggle_tool(ActiveTool::Text),
            ToolbarHit::Button(ToolbarButton::Sticker) => self.toggle_tool(ActiveTool::Sticker),
            ToolbarHit::Button(ToolbarButton::Emoji) => self.toggle_tool(ActiveTool::Emoji),
            ToolbarHit::Button(ToolbarButton::Mosaic) => self.toggle_tool(ActiveTool::Mosaic),
            ToolbarHit::Button(ToolbarButton::Highlight) => {
                self.toggle_tool(ActiveTool::Highlight);
            }
            ToolbarHit::Button(ToolbarButton::Loupe) => self.toggle_tool(ActiveTool::Loupe),
            ToolbarHit::Button(ToolbarButton::Backdrop) => self.toggle_tool(ActiveTool::Backdrop),
            ToolbarHit::Button(ToolbarButton::Aspect) => self.toggle_tool(ActiveTool::Aspect),
            ToolbarHit::Button(ToolbarButton::Undo) => {
                self.history.undo();
                self.history.retain_existing(&mut self.selected_ids);
            }
            ToolbarHit::Button(ToolbarButton::Redo) => {
                self.history.redo();
                self.history.retain_existing(&mut self.selected_ids);
            }
            ToolbarHit::Button(ToolbarButton::Ocr) if self.plugins.ocr_enabled => {
                self.ocr_and_finish(event_loop);
            }
            ToolbarHit::Button(ToolbarButton::Scroll) if self.plugins.scroll_enabled => {
                self.scroll_and_finish(event_loop);
            }
            ToolbarHit::Button(ToolbarButton::Pin) if self.plugins.pin_enabled => {
                self.pin_and_finish(event_loop);
            }
            ToolbarHit::Button(ToolbarButton::External(idx)) => {
                self.external_and_finish(idx, event_loop);
            }
            ToolbarHit::Button(ToolbarButton::Save) => {
                self.export_and_finish(event_loop, true, false);
            }
            ToolbarHit::Button(ToolbarButton::SaveOptimized) if self.plugins.optimize.is_some() => {
                self.export_and_finish(event_loop, !self.modifiers.alt_key(), true);
            }
            ToolbarHit::Button(ToolbarButton::Cancel) => self.cancel_and_exit(event_loop),
            ToolbarHit::Button(ToolbarButton::Copy) => {
                self.export_and_finish(event_loop, false, false);
            }
            ToolbarHit::ShapeKind(idx) => {
                self.selection_shape =
                    SelectionShape::from_kind_index(idx, &self.custom_shape_text);
                self.shape_text_editing = idx == 5;
            }
            ToolbarHit::ShapeTextBox => {
                self.selection_shape = SelectionShape::Text(self.custom_shape_text.clone());
                self.shape_text_editing = true;
            }
            ToolbarHit::ArrowStyleKind(style) => {
                if let Some(arrow) = self.plugins.arrow.as_mut() {
                    arrow.style = style;
                    self.restyle_selected_arrows();
                }
            }
            ToolbarHit::ArrowColor(idx) => {
                if let Some(&c) = ARROW_PALETTE.get(idx)
                    && let Some(arrow) = self.plugins.arrow.as_mut()
                {
                    self.arrow_color_idx = idx;
                    arrow.color = c;
                    self.restyle_selected_arrows();
                }
            }
            ToolbarHit::ArrowWidth(idx) => {
                if let Some(&w) = ARROW_WIDTHS.get(idx)
                    && let Some(arrow) = self.plugins.arrow.as_mut()
                {
                    self.arrow_width_idx = Some(idx);
                    arrow.stroke_pt = w;
                    self.restyle_selected_arrows();
                }
            }
            ToolbarHit::ArrowFreeWidth => {
                self.arrow_width_idx = None;
            }
            ToolbarHit::ShapeBoxKind(kind) => {
                if let Some(shape) = self.plugins.shape_annotate.as_mut() {
                    shape.kind = kind;
                    self.restyle_selected_shapes();
                }
            }
            ToolbarHit::ShapeBoxFilled(filled) => {
                if let Some(shape) = self.plugins.shape_annotate.as_mut() {
                    shape.filled = filled;
                    self.restyle_selected_shapes();
                }
            }
            ToolbarHit::ShapeBoxWidth(idx) => {
                if let Some(&w) = ARROW_WIDTHS.get(idx)
                    && let Some(shape) = self.plugins.shape_annotate.as_mut()
                {
                    self.shape_width_idx = Some(idx);
                    shape.stroke_pt = w;
                    self.restyle_selected_shapes();
                }
            }
            ToolbarHit::ShapeBoxFreeWidth => {
                self.shape_width_idx = None;
            }
            ToolbarHit::MarkerStyleMode(st) => {
                if let Some(marker) = self.plugins.marker.as_mut() {
                    marker.style = st;
                    self.restyle_selected_markers(false);
                }
            }
            ToolbarHit::MarkerWidth(idx) => {
                if let Some(&w) = MARKER_WIDTHS.get(idx)
                    && let Some(marker) = self.plugins.marker.as_mut()
                {
                    self.marker_width_idx = Some(idx);
                    marker.width_pt = w;
                    self.restyle_selected_markers(true);
                }
            }
            ToolbarHit::MarkerFreeWidth => {
                self.marker_width_idx = None;
            }
            ToolbarHit::MarkerTextSnap => {
                if let Some(marker) = self.plugins.marker.as_mut() {
                    marker.text_snap = !marker.text_snap;
                    if marker.text_snap {
                        self.ensure_marker_text_lines();
                    } else {
                        self.invalidate_marker_ocr();
                    }
                }
            }
            ToolbarHit::CounterDec => {
                if let Some(counter) = self.plugins.counter.as_mut() {
                    counter.adjust_number(-1);
                }
            }
            ToolbarHit::CounterInc => {
                if let Some(counter) = self.plugins.counter.as_mut() {
                    counter.adjust_number(1);
                }
            }
            ToolbarHit::CounterValuePill => {
                if let Some(counter) = self.plugins.counter.as_mut() {
                    counter.set_number(1);
                }
            }
            ToolbarHit::CounterSize(idx) => {
                if let Some(&sz) = COUNTER_SIZES.get(idx)
                    && let Some(counter) = self.plugins.counter.as_mut()
                {
                    self.counter_size_idx = Some(idx);
                    counter.size_pt = sz;
                    self.restyle_selected_counters();
                }
            }
            ToolbarHit::TextStyleMode(st) => {
                if let Some(tp) = self.plugins.text.as_mut() {
                    tp.style = st;
                    self.restyle_selected_texts();
                    self.keep_active_text_in_canvas(
                        self.active_text_session
                            .as_ref()
                            .is_some_and(|ts| ts.text.is_empty()),
                    );
                }
            }
            ToolbarHit::TextFontSize(idx) => {
                if let Some(&sz) = TEXT_FONT_SIZES.get(idx)
                    && let Some(tp) = self.plugins.text.as_mut()
                {
                    self.text_size_idx = Some(idx);
                    tp.font_pt = sz;
                    self.restyle_selected_texts();
                }
            }
            ToolbarHit::TextFreeSize => {
                self.text_size_idx = None;
            }
            ToolbarHit::ToolColor(idx) => {
                if let Some(&c) = ARROW_PALETTE.get(idx) {
                    match self.active_tool {
                        Some(ActiveTool::ShapeAnnotate) => {
                            self.shape_color_idx = idx;
                            if let Some(s) = self.plugins.shape_annotate.as_mut() {
                                s.color = c;
                            }
                            self.restyle_selected_shapes();
                        }
                        Some(ActiveTool::Marker) => {
                            self.marker_color_idx = idx;
                            if let Some(m) = self.plugins.marker.as_mut() {
                                m.color = c;
                            }
                            self.restyle_selected_markers(false);
                        }
                        Some(ActiveTool::Counter) => {
                            self.counter_color_idx = idx;
                            if let Some(ctr) = self.plugins.counter.as_mut() {
                                ctr.color = c;
                            }
                            self.restyle_selected_counters();
                        }
                        Some(ActiveTool::Text) => {
                            self.text_color_idx = idx;
                            if let Some(tp) = self.plugins.text.as_mut() {
                                tp.color = c;
                            }
                            self.restyle_selected_texts();
                        }
                        Some(ActiveTool::Sticker) => {
                            self.sticker_color_idx = idx;
                            if let Some(sp) = self.plugins.sticker.as_mut() {
                                sp.color = c;
                            }
                            self.restyle_selected_callouts();
                        }
                        _ => {}
                    }
                }
            }
            ToolbarHit::StickerCallout(kind) => {
                if let Some(sp) = self.plugins.sticker.as_mut() {
                    sp.kind = kind;
                }
            }
            ToolbarHit::StickerPointerToggle => {
                if let Some(sp) = self.plugins.sticker.as_mut() {
                    sp.pointer_mode = !sp.pointer_mode;
                    let target_ang = sp.pointer_mode.then_some(-std::f32::consts::FRAC_PI_4);
                    if !self.selected_ids.is_empty() {
                        let mut edits = Vec::new();
                        for it in self.history.items() {
                            if self.selected_ids.contains(&it.id)
                                && let DrawPrimitive::CalloutSticker {
                                    center,
                                    size_px,
                                    kind,
                                    color,
                                    ..
                                } = it.primitive
                            {
                                edits.push((
                                    it.id,
                                    it.primitive.clone(),
                                    DrawPrimitive::CalloutSticker {
                                        center,
                                        size_px,
                                        kind,
                                        color,
                                        pointer_angle: target_ang,
                                    },
                                ));
                            }
                        }
                        self.history.commit_replace(edits);
                    }
                }
            }
            ToolbarHit::EmojiPickerToggle => {
                self.emoji_picker.anchor_rect = None;
                self.emoji_picker.open = !self.emoji_picker.open;
                if !self.emoji_picker.open {
                    self.emoji_picker.search_focused = false;
                    self.emoji_picker.search_preedit.clear();
                }
            }
            ToolbarHit::EmojiSize(idx) => {
                if let Some(&sz) = EMOJI_SIZES.get(idx)
                    && let Some(ep) = self.plugins.emoji.as_mut()
                {
                    self.emoji_size_idx = Some(idx);
                    ep.size_pt = sz;
                    self.restyle_selected_emojis();
                }
            }
            ToolbarHit::EmojiFreeSize => {
                self.emoji_size_idx = None;
            }
            ToolbarHit::EmojiSearchBox => {
                self.emoji_picker.open = true;
                self.emoji_picker.search_focused = true;
            }
            ToolbarHit::EmojiSearchClear => {
                self.emoji_picker.search_query.clear();
                self.emoji_picker.search_preedit.clear();
                self.emoji_picker.scroll_row = 0;
                self.emoji_picker.search_focused = true;
            }
            ToolbarHit::EmojiGroup(g) => {
                self.emoji_picker.group_idx = g;
                self.emoji_picker.scroll_row = 0;
                self.emoji_picker.search_query.clear();
                self.emoji_picker.search_preedit.clear();
                self.emoji_picker.search_focused = false;
            }
            ToolbarHit::EmojiPickerItem(rel_idx) => {
                if let Some((mon_idx, _)) = self.selected_monitor_and_rect() {
                    let chosen = self
                        .toolbar_layouts
                        .get(mon_idx)
                        .and_then(|tl| tl.emoji_picker.as_ref())
                        .and_then(|ep| ep.visible_emojis.get(rel_idx).copied())
                        .or_else(|| {
                            self.toolbar_layouts.iter().find_map(|tl| {
                                tl.emoji_picker
                                    .as_ref()
                                    .and_then(|ep| ep.visible_emojis.get(rel_idx).copied())
                            })
                        });
                    if let Some(em) = chosen
                        && let Some(ep) = self.plugins.emoji.as_mut()
                    {
                        ep.selected_emoji = em.to_string();
                        self.restyle_selected_emojis_glyph(em);
                        self.emoji_picker.open = false;
                        self.emoji_picker.anchor_rect = None;
                        self.emoji_picker.search_focused = false;
                        self.emoji_picker.search_preedit.clear();
                    }
                }
            }
            ToolbarHit::MosaicMode(m) => {
                if let Some(mosaic) = self.plugins.mosaic.as_mut() {
                    mosaic.mode = m;
                    mosaic.reset();
                }
            }
            ToolbarHit::MosaicBlock(idx) => {
                if let Some(&b) = MOSAIC_BLOCK_SIZES.get(idx)
                    && let Some(mosaic) = self.plugins.mosaic.as_mut()
                {
                    self.mosaic_block_idx = Some(idx);
                    mosaic.block_pt = b;
                    mosaic.brush_radius_pt = MOSAIC_BRUSH_RADII[idx];
                }
            }
            ToolbarHit::MosaicFreeSize => {
                self.mosaic_block_idx = None;
            }
            ToolbarHit::HighlightRounded(rounded) => {
                if let Some(highlight) = self.plugins.highlight.as_mut() {
                    highlight.set_rounded(rounded);
                    self.restyle_selected_highlights();
                }
            }
            ToolbarHit::HighlightRadiusSlider => {}
            ToolbarHit::HighlightOutline => {
                if let Some(highlight) = self.plugins.highlight.as_mut() {
                    highlight.show_outline = !highlight.show_outline;
                    let enabled = highlight.show_outline;
                    self.restyle_selected_highlights();
                    let mut cfg = load_config();
                    cfg.highlight_outline = enabled;
                    let _ = save_config(&cfg);
                    self.config_mtime = main_config_mtime();
                }
            }
            ToolbarHit::HighlightOutlineColor(idx) => {
                if let Some(&c) = HIGHLIGHT_OUTLINE_PALETTE.get(idx)
                    && let Some(highlight) = self.plugins.highlight.as_mut()
                {
                    self.highlight_outline_color_idx = idx;
                    highlight.outline_color = c;
                    self.restyle_selected_highlights();
                }
            }
            ToolbarHit::HighlightOutlineWidth(idx) => {
                if let Some(&w_pt) = HIGHLIGHT_OUTLINE_WIDTHS.get(idx)
                    && let Some(highlight) = self.plugins.highlight.as_mut()
                {
                    self.highlight_outline_width_idx = Some(idx);
                    highlight.set_outline_width_pt(w_pt);
                    self.restyle_selected_highlights();
                }
            }
            ToolbarHit::HighlightOutlineFreeWidth => {
                self.highlight_outline_width_idx = None;
            }
            ToolbarHit::HighlightDimPreset(idx) => {
                if let Some(&alpha) = HIGHLIGHT_DIM_PRESETS.get(idx)
                    && let Some(highlight) = self.plugins.highlight.as_mut()
                {
                    highlight.dim_alpha = alpha;
                    self.restyle_selected_highlights();
                }
            }
            ToolbarHit::LoupeDragToggle(mode) => {
                if let Some(loupe) = self.plugins.loupe.as_mut() {
                    loupe.drag_mode = mode;
                }
            }
            ToolbarHit::LoupeZoom(idx) => {
                if let Some(&z) = LOUPE_ZOOMS.get(idx)
                    && let Some(loupe) = self.plugins.loupe.as_mut()
                {
                    self.loupe_zoom_idx = Some(idx);
                    loupe.zoom = z;
                    self.restyle_selected_loupes(true, false);
                }
            }
            ToolbarHit::LoupeBorder(idx) => {
                if let Some(&bw) = LOUPE_BORDER_WIDTHS.get(idx)
                    && let Some(loupe) = self.plugins.loupe.as_mut()
                {
                    self.loupe_border_idx = Some(idx);
                    loupe.border_pt = bw;
                    self.restyle_selected_loupes(false, true);
                }
            }
            ToolbarHit::LoupeFreeBorder => {
                self.loupe_border_idx = None;
            }
            ToolbarHit::LoupeFreeRadius => {
                self.loupe_zoom_idx = None;
            }
            ToolbarHit::BackdropStyle(st) => {
                if let Some(bd) = self.plugins.backdrop.as_mut() {
                    bd.style = st;
                }
            }
            ToolbarHit::BackdropPadStep(delta) => {
                if let Some(bd) = self.plugins.backdrop.as_mut() {
                    bd.padding_pt = (bd.padding_pt + f32::from(delta) * 8.0).clamp(16.0, 96.0);
                }
            }
            ToolbarHit::BackdropRadiusToggle => {
                if let Some(bd) = self.plugins.backdrop.as_mut() {
                    bd.corner_radius_pt = if bd.corner_radius_pt >= 1.0 {
                        0.0
                    } else {
                        14.0
                    };
                }
            }
            ToolbarHit::AspectWidthField => {
                if let Some((_, sel)) = self.selected_monitor_and_rect() {
                    self.aspect_editing_w = true;
                    self.aspect_editing_h = false;
                    self.aspect_width_input = sel.w.to_string();
                }
            }
            ToolbarHit::AspectHeightField => {
                if let Some((_, sel)) = self.selected_monitor_and_rect() {
                    self.aspect_editing_h = true;
                    self.aspect_editing_w = false;
                    self.aspect_height_input = sel.h.to_string();
                }
            }
            ToolbarHit::AspectSwap => {
                if let Some((mon_idx, sel)) = self.selected_monitor_and_rect()
                    && let Some(surf) = self.surfaces.get(mon_idx)
                {
                    let next = swap_dimensions(sel, surf.cache.width_px, surf.cache.height_px);
                    self.selected_window_id = None;
                    self.mode = InteractionMode::Selected {
                        monitor_idx: mon_idx,
                        rect: next,
                    };
                    self.on_selection_changed();
                }
            }
            ToolbarHit::AspectDropdownToggle => {
                self.aspect_menu_open = !self.aspect_menu_open;
            }
            ToolbarHit::AspectPresetItem(preset) => {
                self.aspect_preset = preset;
                self.aspect_menu_open = false;
                if let Some((mon_idx, sel)) = self.selected_monitor_and_rect()
                    && let Some(surf) = self.surfaces.get(mon_idx)
                {
                    let next = apply_aspect_to_rect(
                        sel,
                        preset,
                        surf.cache.width_px,
                        surf.cache.height_px,
                    );
                    self.selected_window_id = None;
                    self.mode = InteractionMode::Selected {
                        monitor_idx: mon_idx,
                        rect: next,
                    };
                    self.on_selection_changed();
                }
            }
            ToolbarHit::Variant(variant) => {
                self.apply_element_variant(variant);
            }
            ToolbarHit::HoverSettings => self.open_settings_and_finish(event_loop),
            ToolbarHit::Button(
                ToolbarButton::Ocr
                | ToolbarButton::Scroll
                | ToolbarButton::Pin
                | ToolbarButton::SaveOptimized,
            )
            | ToolbarHit::PanelBackground => {}
        }
    }

    /// 分发当前工具事件; 返回 `true` 表示工具主动抛弃了该次短点击/微拖.
    pub(super) fn dispatch_tool_event(&mut self, event: ToolEvent) -> bool {
        let out = match self.active_tool {
            Some(ActiveTool::Arrow) => self
                .plugins
                .arrow
                .as_mut()
                .map_or(ToolOutput::None, |p| p.handle_event(event)),
            Some(ActiveTool::ShapeAnnotate) => self
                .plugins
                .shape_annotate
                .as_mut()
                .map_or(ToolOutput::None, |p| p.handle_event(event)),
            Some(ActiveTool::Marker) => self
                .plugins
                .marker
                .as_mut()
                .map_or(ToolOutput::None, |p| p.handle_event(event)),
            Some(ActiveTool::Counter) => self
                .plugins
                .counter
                .as_mut()
                .map_or(ToolOutput::None, |p| p.handle_event(event)),
            Some(ActiveTool::Sticker) => self
                .plugins
                .sticker
                .as_mut()
                .map_or(ToolOutput::None, |p| p.handle_event(event)),
            Some(ActiveTool::Emoji) => self
                .plugins
                .emoji
                .as_mut()
                .map_or(ToolOutput::None, |p| p.handle_event(event)),
            Some(ActiveTool::Mosaic) => self
                .plugins
                .mosaic
                .as_mut()
                .map_or(ToolOutput::None, |p| p.handle_event(event)),
            Some(ActiveTool::Highlight) => self
                .plugins
                .highlight
                .as_mut()
                .map_or(ToolOutput::None, |p| p.handle_event(event)),
            Some(ActiveTool::Loupe) => self
                .plugins
                .loupe
                .as_mut()
                .map_or(ToolOutput::None, |p| p.handle_event(event)),
            Some(
                ActiveTool::Select
                | ActiveTool::Shape
                | ActiveTool::Text
                | ActiveTool::Backdrop
                | ActiveTool::Aspect,
            )
            | None => ToolOutput::None,
        };
        match out {
            ToolOutput::Preview(prims) => {
                self.preview_prims = prims;
                false
            }
            ToolOutput::Commit(op) => {
                crate::telemetry::track(crate::telemetry::TelemetryEvent::ToolCommitted {
                    tool_id: op.tool_id,
                });
                self.preview_prims.clear();
                let new_ids = self.history.push_op(op);
                self.selected_ids = new_ids;
                false
            }
            ToolOutput::Discard => {
                self.preview_prims.clear();
                true
            }
            ToolOutput::None => false,
        }
    }
}
