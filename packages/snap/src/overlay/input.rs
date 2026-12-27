use super::*;

impl OverlayApp {
    pub(super) fn find_loupe_at(
        &self,
        local_pt: CanvasLocalPt,
    ) -> Option<(u64, CanvasLocalPt, DrawPrimitive)> {
        for item in self.history.items().iter().rev() {
            if let DrawPrimitive::MagnifierLoupe {
                center, radius_px, ..
            } = item.primitive
                && (local_pt.x - center.x).hypot(local_pt.y - center.y) <= radius_px
            {
                return Some((
                    item.id,
                    CanvasLocalPt {
                        x: local_pt.x - center.x,
                        y: local_pt.y - center.y,
                    },
                    item.primitive.clone(),
                ));
            }
        }
        None
    }

    pub(super) fn find_arrow_handle_at(
        &self,
        local_pt: CanvasLocalPt,
        reach: f32,
    ) -> Option<(u64, bool, DrawPrimitive)> {
        if self.selected_ids.len() != 1 {
            return None;
        }
        let target_id = self.selected_ids[0];
        let item = self.history.items().iter().find(|i| i.id == target_id)?;
        let (start, end) = item.primitive.arrow_handles()?;
        if (local_pt.x - end.x).hypot(local_pt.y - end.y) <= reach {
            return Some((item.id, false, item.primitive.clone()));
        }
        if (local_pt.x - start.x).hypot(local_pt.y - start.y) <= reach {
            return Some((item.id, true, item.primitive.clone()));
        }
        None
    }

    pub(super) fn find_sticker_pointer_handle_at(
        &self,
        local_pt: CanvasLocalPt,
        reach: f32,
    ) -> Option<(u64, DrawPrimitive)> {
        if self.selected_ids.len() != 1 {
            return None;
        }
        let target_id = self.selected_ids[0];
        let item = self.history.items().iter().find(|i| i.id == target_id)?;
        let (_, tip, _) = item.primitive.sticker_pointer_handle()?;
        if (local_pt.x - tip.x).hypot(local_pt.y - tip.y) <= reach {
            Some((item.id, item.primitive.clone()))
        } else {
            None
        }
    }

    pub(super) fn update_highlight_slider_at(
        &mut self,
        slider_rect: PhysicalRect,
        pos: PhysicalPx,
    ) {
        let pad = (7.0 * self.selected_monitor_scale()) as i32;
        let x0 = slider_rect.x + pad;
        let span = (i32::try_from(slider_rect.w).unwrap_or(1) - pad * 2).max(8);
        let frac = (f32::from((pos.x - x0) as i16) / (span as f32)).clamp(0.0, 1.0);
        if let Some(highlight) = self.plugins.highlight.as_mut() {
            highlight.set_corner_radius_pt(frac * 36.0);
            self.restyle_selected_highlights();
        }
    }

    pub(super) fn selected_monitor_scale(&self) -> f32 {
        self.selected_monitor_and_rect()
            .and_then(|(idx, _)| self.surfaces.get(idx))
            .map_or(1.0, |s| s.meta.scale_factor as f32)
    }

    pub(super) fn find_annotation_resize_handle_at(
        &self,
        local_pt: CanvasLocalPt,
        reach: f32,
    ) -> Option<(u64, HandleKind, DrawPrimitive)> {
        if self.selected_ids.len() != 1 {
            return None;
        }
        let target_id = self.selected_ids[0];
        if self.active_text_session.as_ref().and_then(|ts| ts.item_id) == Some(target_id) {
            return None;
        }
        let item = self.history.items().iter().find(|i| i.id == target_id)?;
        let mut best: Option<(f32, HandleKind)> = None;
        for (hk, hpt) in item.primitive.resize_handles() {
            let dist = (local_pt.x - hpt.x).hypot(local_pt.y - hpt.y);
            if dist <= reach && best.is_none_or(|(bd, _)| dist < bd) {
                best = Some((dist, hk));
            }
        }
        best.map(|(_, hk)| (item.id, hk, item.primitive.clone()))
    }

    pub(super) fn handle_left_press(
        &mut self,
        idx: usize,
        pos: PhysicalPx,
        event_loop: &ActiveEventLoop,
    ) {
        match self.mode {
            InteractionMode::Hovering => {
                if self.hovered_toolbar == Some(ToolbarHit::HoverSettings)
                    || compute_hover_settings_rect(
                        self.locale,
                        self.surfaces[idx].cache.width_px,
                        self.surfaces[idx].cache.height_px,
                        self.surfaces[idx].meta.scale_factor,
                        self.surfaces[idx].meta.physical_corner_radius_pt as f32,
                        self.session.show_hover_settings_hint,
                    )
                    .is_some_and(|r| r.contains(pos))
                {
                    self.open_settings_and_finish(event_loop);
                    return;
                }
                self.set_hovered_toolbar(None);
                self.drag_move_last_px = Some(pos);
                if self.hovered_monitor != idx {
                    self.hovered_monitor = idx;
                    if let Some(surf) = self.surfaces.get(idx) {
                        surf.window.focus_window();
                    }
                    self.sync_tool_scale(idx);
                }
                self.mode = InteractionMode::DraggingSelection {
                    monitor_idx: idx,
                    start_px: pos,
                    cur_px: pos,
                };
            }
            InteractionMode::Selected { monitor_idx, rect } if monitor_idx == idx => {
                if let Some(hit_box) = self.toolbar_layouts[idx].hit_test_box(pos) {
                    let hit = hit_box.hit;
                    if !matches!(hit, ToolbarHit::ShapeKind(5) | ToolbarHit::ShapeTextBox) {
                        self.shape_text_editing = false;
                        self.shape_text_preedit.clear();
                    }
                    if !matches!(
                        hit,
                        ToolbarHit::EmojiSearchBox
                            | ToolbarHit::EmojiSearchClear
                            | ToolbarHit::PanelBackground
                    ) {
                        self.emoji_picker.search_focused = false;
                        self.emoji_picker.search_preedit.clear();
                    }
                    if hit == ToolbarHit::HighlightRadiusSlider {
                        self.dragging_highlight_slider = Some(hit_box.rect);
                        self.update_highlight_slider_at(hit_box.rect, pos);
                        return;
                    }
                    self.handle_toolbar_hit(hit, event_loop);
                    return;
                }
                self.shape_text_editing = false;
                self.shape_text_preedit.clear();
                self.commit_aspect_field_edit();
                let had_aspect_menu = self.aspect_menu_open;
                self.aspect_menu_open = false;
                self.emoji_picker.search_focused = false;
                self.emoji_picker.search_preedit.clear();
                if self.emoji_picker.open {
                    self.emoji_picker.open = false;
                    self.emoji_picker.anchor_rect = None;
                    return;
                }
                if had_aspect_menu {
                    return;
                }

                if self.active_tool == Some(ActiveTool::Select) && rect.contains(pos) {
                    let scale = self.surfaces[idx].meta.scale_factor as f32;
                    let local_pt = rect.to_canvas_local(pos);
                    if let Some(hit_id) =
                        self.hit_test_interactive_annotation(local_pt, 8.0 * scale)
                        && self.history.items().iter().any(|it| {
                            it.id == hit_id
                                && matches!(it.primitive, DrawPrimitive::TextSticker { .. })
                        })
                        && self.is_double_click_on_text(hit_id, pos)
                        && self.open_text_item_for_editing(hit_id, scale, Some(local_pt))
                    {
                        return;
                    }
                    if self.begin_annotation_selection(idx, rect, pos) {
                        return;
                    }
                    self.last_text_click = None;
                    if !self.modifiers.shift_key() {
                        self.selected_ids.clear();
                    }
                    self.select_drag = Some(SelectDragMode::Marquee {
                        start_local: local_pt,
                        cur_local: local_pt,
                    });
                    return;
                }

                if self.active_tool == Some(ActiveTool::Text) && rect.contains(pos) {
                    self.sync_tool_scale(idx);
                    let scale = self.surfaces[idx].meta.scale_factor as f32;
                    let local_pt = rect.to_canvas_local(pos);

                    // 1. 正在编辑文字时: 点击该文字本体直接移动输入光标位置, 点击外部则确认提交
                    if self.active_text_session.is_some() {
                        if self.hit_test_active_text(local_pt, 8.0 * scale) {
                            let (font_px, bold) =
                                self.plugins.text.as_ref().map_or((24.0, true), |p| {
                                    (p.font_px(), p.style == TextStyle::Badge)
                                });
                            if let Some(ts) = self.active_text_session.as_mut() {
                                ts.preedit.clear();
                                ts.cursor = hit_test_text_cursor_styled(
                                    &ts.text, ts.pos, font_px, local_pt, bold,
                                );
                            }
                            return;
                        }
                        let is_empty_new = self.active_text_session.as_ref().is_some_and(|ts| {
                            ts.item_id.is_none()
                                && ts.text.trim().is_empty()
                                && ts.preedit.is_empty()
                        });
                        if is_empty_new {
                            if let Some(hit_id) =
                                self.hit_test_interactive_annotation(local_pt, 8.0 * scale)
                            {
                                self.active_text_session = None;
                                if self.history.items().iter().any(|it| {
                                    it.id == hit_id
                                        && matches!(it.primitive, DrawPrimitive::TextSticker { .. })
                                }) && self.is_double_click_on_text(hit_id, pos)
                                    && self.open_text_item_for_editing(
                                        hit_id,
                                        scale,
                                        Some(local_pt),
                                    )
                                {
                                    return;
                                }
                                let _ = self.begin_annotation_selection(idx, rect, pos);
                                return;
                            }
                            if let Some(ts) = self.active_text_session.as_mut() {
                                ts.pos = local_pt;
                                ts.cursor = 0;
                            }
                            self.keep_active_text_in_canvas(true);
                            return;
                        }
                        self.commit_active_text_session();
                        // 提交后若正好点中另一处已有元素, 立即选中并允许拖拽; 点空白处则停留在刚提交文字的选中态
                        if let Some(hit_id) =
                            self.hit_test_interactive_annotation(local_pt, 8.0 * scale)
                        {
                            if self.history.items().iter().any(|it| {
                                it.id == hit_id
                                    && matches!(it.primitive, DrawPrimitive::TextSticker { .. })
                            }) {
                                let _ = self.is_double_click_on_text(hit_id, pos);
                            }
                            let _ = self.begin_annotation_selection(idx, rect, pos);
                        }
                        return;
                    }

                    // 2. 优先命中已选元素四周手柄, 避免点 Handle 时误触发文字新建
                    if self
                        .find_annotation_resize_handle_at(local_pt, 13.0 * scale)
                        .is_some()
                        || self.find_arrow_handle_at(local_pt, 13.0 * scale).is_some()
                        || self
                            .find_sticker_pointer_handle_at(local_pt, 13.0 * scale)
                            .is_some()
                    {
                        let _ = self.begin_annotation_selection(idx, rect, pos);
                        return;
                    }

                    // 3. 命中任意已有标注元素: 单击选中并可直接拖拽/删除/缩放, 双击文字进入重新编辑态
                    if let Some(hit_id) =
                        self.hit_test_interactive_annotation(local_pt, 8.0 * scale)
                    {
                        if self.history.items().iter().any(|it| {
                            it.id == hit_id
                                && matches!(it.primitive, DrawPrimitive::TextSticker { .. })
                        }) && self.is_double_click_on_text(hit_id, pos)
                            && self.open_text_item_for_editing(hit_id, scale, Some(local_pt))
                        {
                            return;
                        }
                        let _ = self.begin_annotation_selection(idx, rect, pos);
                        return;
                    }

                    // 4. 点空白画布: 新建文字内联输入框 (自动夹紧在选区内防止占位提示越界被裁切)
                    self.last_text_click = None;
                    self.selected_ids.clear();
                    self.active_text_session = Some(ActiveTextSession {
                        item_id: None,
                        pos: local_pt,
                        text: String::new(),
                        cursor: 0,
                        preedit: String::new(),
                    });
                    self.keep_active_text_in_canvas(true);
                    return;
                }

                if matches!(
                    self.active_tool,
                    Some(
                        ActiveTool::Arrow
                            | ActiveTool::ShapeAnnotate
                            | ActiveTool::Marker
                            | ActiveTool::Counter
                            | ActiveTool::Sticker
                            | ActiveTool::Emoji
                            | ActiveTool::Mosaic
                            | ActiveTool::Highlight
                            | ActiveTool::Loupe
                    )
                ) && rect.contains(pos)
                {
                    let scale = self.surfaces[idx].meta.scale_factor as f32;
                    let local_pt = rect.to_canvas_local(pos);
                    if let Some(hit_id) =
                        self.hit_test_interactive_annotation(local_pt, 8.0 * scale)
                        && self.history.items().iter().any(|it| {
                            it.id == hit_id
                                && matches!(it.primitive, DrawPrimitive::TextSticker { .. })
                        })
                        && self.is_double_click_on_text(hit_id, pos)
                        && self.open_text_item_for_editing(hit_id, scale, Some(local_pt))
                    {
                        return;
                    }
                    if self.begin_annotation_selection(idx, rect, pos) {
                        return;
                    }
                    self.sync_tool_scale(idx);
                    let mods = self.current_modifiers();
                    self.mode = InteractionMode::DrawingTool { monitor_idx, rect };
                    let _ = self.dispatch_tool_event(ToolEvent::PointerDown {
                        pos: local_pt,
                        modifiers: mods,
                    });
                    return;
                }

                if self.active_tool.is_none()
                    || self.active_tool == Some(ActiveTool::Shape)
                    || self.active_tool == Some(ActiveTool::Backdrop)
                    || self.active_tool == Some(ActiveTool::Aspect)
                {
                    let scale = self.surfaces[idx].meta.scale_factor;
                    if let Some(kind) = hit_test_selection_handle(rect, pos, scale) {
                        self.selected_window_id = None;
                        self.locked_isolated_window = None;
                        self.invalidate_marker_ocr();
                        self.mode = InteractionMode::ResizingSelection {
                            monitor_idx: idx,
                            origin_rect: rect,
                            handle: kind,
                            start_px: pos,
                        };
                        return;
                    }
                    if rect.contains(pos) {
                        if self.active_tool.is_none() {
                            let scale_f32 = scale as f32;
                            let local_pt = rect.to_canvas_local(pos);
                            if let Some(hit_id) = self
                                .history
                                .hit_test_top_prioritized(local_pt, 8.0 * scale_f32)
                                && self.history.items().iter().any(|it| {
                                    it.id == hit_id
                                        && matches!(it.primitive, DrawPrimitive::TextSticker { .. })
                                })
                                && self.is_double_click_on_text(hit_id, pos)
                                && self.open_text_item_for_editing(
                                    hit_id,
                                    scale_f32,
                                    Some(local_pt),
                                )
                            {
                                return;
                            }
                            if self.begin_annotation_selection(idx, rect, pos) {
                                return;
                            }
                            self.selected_ids.clear();
                        }
                        if let Some((last_t, last_p, last_i)) = self.last_click_at
                            && last_i == idx
                            && last_t.elapsed() < Duration::from_millis(320)
                            && (pos.x - last_p.x).abs() < 6
                            && (pos.y - last_p.y).abs() < 6
                        {
                            self.export_and_finish(event_loop, false, false);
                            return;
                        }
                        self.last_click_at = Some((Instant::now(), pos, idx));
                        self.locked_isolated_window = None;
                        self.invalidate_marker_ocr();
                        self.mode = InteractionMode::MovingSelection {
                            monitor_idx: idx,
                            origin_rect: rect,
                            start_px: pos,
                        };
                        return;
                    }
                    self.history = SceneHistory::new();
                    self.selected_ids.clear();
                    self.select_drag = None;
                    self.locked_isolated_window = None;
                    self.set_hovered_toolbar(None);
                    self.drag_move_last_px = Some(pos);
                    self.mode = InteractionMode::DraggingSelection {
                        monitor_idx: idx,
                        start_px: pos,
                        cur_px: pos,
                    };
                }
            }
            _ => {}
        }
    }

    pub(super) fn handle_pointer_move(&mut self, idx: usize, pos: PhysicalPx) {
        self.cursor_px_per_mon[idx] = Some(pos);
        match self.mode {
            InteractionMode::Hovering => {
                self.update_hover(idx, pos);
            }
            InteractionMode::Selected { monitor_idx, rect } if monitor_idx == idx => {
                if let Some(slider_rect) = self.dragging_highlight_slider {
                    self.update_highlight_slider_at(slider_rect, pos);
                    return;
                }
                if let Some(drag) = self.select_drag.take() {
                    let local = clamp_to_canvas(rect, pos);
                    let updated = match drag {
                        SelectDragMode::MovingItems {
                            start_local,
                            origins,
                        } => {
                            let dx = local.x - start_local.x;
                            let dy = local.y - start_local.y;
                            for (id, orig) in &origins {
                                if let Some(it) =
                                    self.history.items_mut().iter_mut().find(|i| i.id == *id)
                                {
                                    let mut next = orig.clone();
                                    next.translate(dx, dy);
                                    it.primitive = next;
                                }
                            }
                            SelectDragMode::MovingItems {
                                start_local,
                                origins,
                            }
                        }
                        SelectDragMode::PanningLoupeContent {
                            item_id,
                            start_local,
                            origin,
                            canvas_w,
                            canvas_h,
                        } => {
                            if let Some(it) = self
                                .history
                                .items_mut()
                                .iter_mut()
                                .find(|i| i.id == item_id)
                            {
                                let dx = local.x - start_local.x;
                                let dy = local.y - start_local.y;
                                let zoom =
                                    if let DrawPrimitive::MagnifierLoupe { zoom, .. } = origin {
                                        zoom.clamp(1.2, 6.0)
                                    } else {
                                        2.0
                                    };
                                let mut next = origin.clone();
                                next.pan_loupe_content(-dx / zoom, -dy / zoom, canvas_w, canvas_h);
                                it.primitive = next;
                            }
                            SelectDragMode::PanningLoupeContent {
                                item_id,
                                start_local,
                                origin,
                                canvas_w,
                                canvas_h,
                            }
                        }
                        SelectDragMode::ArrowHandle {
                            item_id,
                            is_start,
                            origin,
                        } => {
                            if let Some(it) = self
                                .history
                                .items_mut()
                                .iter_mut()
                                .find(|i| i.id == item_id)
                                && let DrawPrimitive::Arrow { start, end, .. } = &mut it.primitive
                            {
                                if is_start {
                                    *start = local;
                                } else {
                                    *end = local;
                                }
                            }
                            SelectDragMode::ArrowHandle {
                                item_id,
                                is_start,
                                origin,
                            }
                        }
                        SelectDragMode::StickerPointerHandle { item_id, origin } => {
                            if let Some(it) = self
                                .history
                                .items_mut()
                                .iter_mut()
                                .find(|i| i.id == item_id)
                                && let DrawPrimitive::CalloutSticker {
                                    center,
                                    pointer_angle,
                                    ..
                                } = &mut it.primitive
                            {
                                let dx = local.x - center.x;
                                let dy = local.y - center.y;
                                if dx.hypot(dy) > 2.0 {
                                    *pointer_angle = Some(dy.atan2(dx));
                                }
                            }
                            SelectDragMode::StickerPointerHandle { item_id, origin }
                        }
                        SelectDragMode::ResizeAnnotation {
                            item_id,
                            handle,
                            origin,
                            canvas_w,
                            canvas_h,
                        } => {
                            if let Some(it) = self
                                .history
                                .items_mut()
                                .iter_mut()
                                .find(|i| i.id == item_id)
                            {
                                let mut next = origin.clone();
                                next.resize_by_handle(handle, local, canvas_w, canvas_h);
                                it.primitive = next;
                            }
                            SelectDragMode::ResizeAnnotation {
                                item_id,
                                handle,
                                origin,
                                canvas_w,
                                canvas_h,
                            }
                        }
                        SelectDragMode::Marquee { start_local, .. } => SelectDragMode::Marquee {
                            start_local,
                            cur_local: local,
                        },
                    };
                    self.select_drag = Some(updated);
                } else {
                    let next = self.toolbar_layouts[idx].hit_test(pos);
                    self.set_hovered_toolbar(next);
                }
            }
            InteractionMode::DraggingSelection {
                monitor_idx,
                start_px,
                cur_px,
            } if monitor_idx == idx => {
                let mw = i32::try_from(self.surfaces[idx].cache.width_px).unwrap_or(0);
                let mh = i32::try_from(self.surfaces[idx].cache.height_px).unwrap_or(0);
                if self.space_held {
                    let prev = self.drag_move_last_px.unwrap_or(pos);
                    let raw_dx = pos.x - prev.x;
                    let raw_dy = pos.y - prev.y;
                    let min_x = start_px.x.min(cur_px.x);
                    let max_x = start_px.x.max(cur_px.x);
                    let min_y = start_px.y.min(cur_px.y);
                    let max_y = start_px.y.max(cur_px.y);
                    let dx = raw_dx.clamp(-min_x, (mw - max_x).max(-min_x));
                    let dy = raw_dy.clamp(-min_y, (mh - max_y).max(-min_y));
                    self.drag_move_last_px = Some(pos);
                    self.mode = InteractionMode::DraggingSelection {
                        monitor_idx,
                        start_px: PhysicalPx {
                            x: start_px.x + dx,
                            y: start_px.y + dy,
                        },
                        cur_px: PhysicalPx {
                            x: cur_px.x + dx,
                            y: cur_px.y + dy,
                        },
                    };
                } else {
                    self.drag_move_last_px = Some(pos);
                    let next_cur = if self.aspect_preset != AspectRatioPreset::Freeform {
                        let constrained = constrained_rect_from_drag(
                            start_px,
                            pos,
                            self.aspect_preset,
                            mw as u32,
                            mh as u32,
                        );
                        let cx = if pos.x >= start_px.x {
                            constrained.x + i32::try_from(constrained.w).unwrap_or(0)
                        } else {
                            constrained.x
                        };
                        let cy = if pos.y >= start_px.y {
                            constrained.y + i32::try_from(constrained.h).unwrap_or(0)
                        } else {
                            constrained.y
                        };
                        PhysicalPx { x: cx, y: cy }
                    } else {
                        pos
                    };
                    self.mode = InteractionMode::DraggingSelection {
                        monitor_idx,
                        start_px,
                        cur_px: next_cur,
                    };
                }
            }
            InteractionMode::MovingSelection {
                monitor_idx,
                origin_rect,
                start_px,
            } if monitor_idx == idx => {
                let mw = i32::try_from(self.surfaces[idx].cache.width_px).unwrap_or(0);
                let mh = i32::try_from(self.surfaces[idx].cache.height_px).unwrap_or(0);
                let dx = pos.x - start_px.x;
                let dy = pos.y - start_px.y;
                let max_x = mw - i32::try_from(origin_rect.w).unwrap_or(0);
                let max_y = mh - i32::try_from(origin_rect.h).unwrap_or(0);
                let moved = PhysicalRect {
                    x: (origin_rect.x + dx).clamp(0, max_x.max(0)),
                    y: (origin_rect.y + dy).clamp(0, max_y.max(0)),
                    w: origin_rect.w,
                    h: origin_rect.h,
                };
                self.selected_window_id = None;
                self.mode = InteractionMode::MovingSelection {
                    monitor_idx,
                    origin_rect: moved,
                    start_px: pos,
                };
            }
            InteractionMode::ResizingSelection {
                monitor_idx,
                origin_rect,
                handle,
                start_px,
            } if monitor_idx == idx => {
                let mw = self.surfaces[idx].cache.width_px;
                let mh = self.surfaces[idx].cache.height_px;
                let mut resized = apply_resize(
                    origin_rect,
                    handle,
                    pos.x - start_px.x,
                    pos.y - start_px.y,
                    mw,
                    mh,
                );
                if self.aspect_preset != AspectRatioPreset::Freeform {
                    resized = apply_aspect_to_rect(resized, self.aspect_preset, mw, mh);
                }
                self.selected_window_id = None;
                self.mode = InteractionMode::ResizingSelection {
                    monitor_idx,
                    origin_rect: resized,
                    handle,
                    start_px: pos,
                };
            }
            InteractionMode::DrawingTool { monitor_idx, rect } if monitor_idx == idx => {
                let mods = self.current_modifiers();
                let _ = self.dispatch_tool_event(ToolEvent::PointerMove {
                    pos: clamp_to_canvas(rect, pos),
                    modifiers: mods,
                });
            }
            _ => {}
        }
    }

    pub(super) fn handle_left_release(
        &mut self,
        idx: usize,
        pos: PhysicalPx,
        event_loop: &ActiveEventLoop,
    ) {
        self.drag_move_last_px = None;
        self.dragging_highlight_slider = None;
        match self.mode.clone() {
            InteractionMode::DraggingSelection {
                monitor_idx,
                start_px,
                cur_px,
            } if monitor_idx == idx => {
                let mw = self.surfaces[idx].cache.width_px;
                let mh = self.surfaces[idx].cache.height_px;
                let dragged =
                    PhysicalRect::from_two_points(start_px, cur_px).clamp_to_bounds(mw, mh);
                if dragged.w >= 6 && dragged.h >= 6 {
                    self.history_cursor = None;
                    self.selected_window_id = None;
                    self.locked_isolated_window = None;
                    if self.is_live_preview {
                        if self.session.quick_mode || !self.session.after_capture.open_editor {
                            if !self.session.after_capture.pin_to_screen {
                                self.capture_live_target_and_export(
                                    monitor_idx,
                                    dragged,
                                    None,
                                    self.session.after_capture.save_to_disk
                                        || self.output_path.is_some(),
                                    false,
                                    event_loop,
                                );
                                return;
                            }
                            self.mode = InteractionMode::Selected {
                                monitor_idx,
                                rect: dragged,
                            };
                            self.execute_quick_capture_and_finish(event_loop);
                            return;
                        }
                        if let Err(err) = self.freeze_live_frame_now(None) {
                            self.release_instance_lock();
                            self.outcome = Err(err);
                            self.finish_session(event_loop);
                            return;
                        }
                    }
                    self.mode = InteractionMode::Selected {
                        monitor_idx,
                        rect: dragged,
                    };
                    self.sync_tool_scale(idx);
                    self.on_selection_changed();
                    if self.session.quick_mode || !self.session.after_capture.open_editor {
                        self.execute_quick_capture_and_finish(event_loop);
                    }
                } else if let Some(win_rect) = self.snapped_rect_per_mon[idx] {
                    self.history_cursor = None;
                    let win_id = self.snapped_window_id_per_mon[idx];
                    self.selected_window_id = win_id;
                    self.locked_isolated_window = None;
                    if self.is_live_preview {
                        if self.session.quick_mode || !self.session.after_capture.open_editor {
                            if !self.session.after_capture.pin_to_screen {
                                self.capture_live_target_and_export(
                                    monitor_idx,
                                    win_rect,
                                    win_id,
                                    self.session.after_capture.save_to_disk
                                        || self.output_path.is_some(),
                                    false,
                                    event_loop,
                                );
                                return;
                            }
                            self.mode = InteractionMode::Selected {
                                monitor_idx,
                                rect: win_rect,
                            };
                            self.execute_quick_capture_and_finish(event_loop);
                            return;
                        }
                        let target_iso_wid = win_id.filter(|_| {
                            self.surfaces.get(monitor_idx).is_some_and(|s| {
                                !(win_rect.w >= s.cache.width_px.saturating_sub(2)
                                    && win_rect.h >= s.cache.height_px.saturating_sub(2))
                            }) && self.session.window_background
                                == WindowBackgroundMode::Transparent
                                && matches!(self.selection_shape, SelectionShape::Rect)
                        });
                        if let Err(err) = self.freeze_live_frame_now(target_iso_wid) {
                            self.release_instance_lock();
                            self.outcome = Err(err);
                            self.finish_session(event_loop);
                            return;
                        }
                    }
                    self.mode = InteractionMode::Selected {
                        monitor_idx,
                        rect: win_rect,
                    };
                    self.sync_tool_scale(idx);
                    self.on_selection_changed();
                    if self.session.quick_mode || !self.session.after_capture.open_editor {
                        self.execute_quick_capture_and_finish(event_loop);
                    }
                } else {
                    self.mode = InteractionMode::Hovering;
                }
            }
            InteractionMode::Selected { monitor_idx, .. } if monitor_idx == idx => {
                if let Some(drag) = self.select_drag.take() {
                    match drag {
                        SelectDragMode::MovingItems { origins, .. } => {
                            let edits: Vec<(u64, DrawPrimitive, DrawPrimitive)> = origins
                                .into_iter()
                                .filter_map(|(id, before)| {
                                    let after = self
                                        .history
                                        .items()
                                        .iter()
                                        .find(|i| i.id == id)?
                                        .primitive
                                        .clone();
                                    (before != after).then_some((id, before, after))
                                })
                                .collect();
                            self.history.commit_replace(edits);
                        }
                        SelectDragMode::PanningLoupeContent {
                            item_id, origin, ..
                        } => {
                            if let Some(after) = self
                                .history
                                .items()
                                .iter()
                                .find(|i| i.id == item_id)
                                .map(|i| i.primitive.clone())
                                && origin != after
                            {
                                self.history.commit_replace(vec![(item_id, origin, after)]);
                            }
                        }
                        SelectDragMode::ArrowHandle {
                            item_id, origin, ..
                        }
                        | SelectDragMode::StickerPointerHandle { item_id, origin }
                        | SelectDragMode::ResizeAnnotation {
                            item_id, origin, ..
                        } => {
                            if let Some(after) = self
                                .history
                                .items()
                                .iter()
                                .find(|i| i.id == item_id)
                                .map(|i| i.primitive.clone())
                                && origin != after
                            {
                                self.history.commit_replace(vec![(item_id, origin, after)]);
                            }
                        }
                        SelectDragMode::Marquee {
                            start_local,
                            cur_local,
                        } => {
                            let bounds = CanvasBounds::from_two_pts(start_local, cur_local);
                            if bounds.width() >= 3.0 || bounds.height() >= 3.0 {
                                let hit_ids = self.history.ids_in_marquee(bounds);
                                if self.modifiers.shift_key() {
                                    for id in hit_ids {
                                        if !self.selected_ids.contains(&id) {
                                            self.selected_ids.push(id);
                                        }
                                    }
                                } else {
                                    self.selected_ids = hit_ids;
                                }
                            }
                        }
                    }
                }
            }
            InteractionMode::MovingSelection {
                monitor_idx,
                origin_rect,
                ..
            }
            | InteractionMode::ResizingSelection {
                monitor_idx,
                origin_rect,
                ..
            } if monitor_idx == idx => {
                self.mode = InteractionMode::Selected {
                    monitor_idx,
                    rect: origin_rect,
                };
                self.on_selection_changed();
            }
            InteractionMode::DrawingTool { monitor_idx, rect } if monitor_idx == idx => {
                let mods = self.current_modifiers();
                let discarded = self.dispatch_tool_event(ToolEvent::PointerUp {
                    pos: clamp_to_canvas(rect, pos),
                    modifiers: mods,
                });
                if discarded && rect.contains(pos) {
                    let scale = self.surfaces[idx].meta.scale_factor as f32;
                    let local_pt = rect.to_canvas_local(pos);
                    if let Some(hit_id) =
                        self.history.hit_test_top_prioritized(local_pt, 8.0 * scale)
                    {
                        if self.modifiers.shift_key() {
                            if let Some(p) = self.selected_ids.iter().position(|id| *id == hit_id) {
                                self.selected_ids.remove(p);
                            } else {
                                self.selected_ids.push(hit_id);
                            }
                        } else {
                            self.selected_ids = vec![hit_id];
                        }
                    } else if !self.modifiers.shift_key() {
                        self.selected_ids.clear();
                    }
                }
                self.mode = InteractionMode::Selected { monitor_idx, rect };
            }
            _ => {}
        }
    }

    pub(super) fn handle_mouse_wheel(&mut self, idx: usize, delta: MouseScrollDelta) {
        let dy = match delta {
            MouseScrollDelta::LineDelta(_, y) => y,
            MouseScrollDelta::PixelDelta(pos) => pos.y as f32 / 12.0,
        };
        if dy.abs() < 0.08 {
            return;
        }
        // 1. 若指针位于打开的 Emoji 选择器弹窗内, 优先滚动弹窗网格 (不限于底部工具栏态, 也覆盖就近弹出的选盘)
        if self.emoji_picker.open
            && self.cursor_px_per_mon[idx].is_some_and(|c| {
                self.toolbar_layouts[idx]
                    .emoji_picker
                    .as_ref()
                    .and_then(|ep| ep.popover_rect)
                    .is_some_and(|r| r.contains(c))
            })
        {
            let all_count =
                filter_unicode_emojis(self.emoji_picker.group_idx, &self.emoji_picker.search_query)
                    .len();
            let total_rows = all_count.div_ceil(EMOJI_PICKER_COLS).max(1);
            let max_scroll = total_rows.saturating_sub(EMOJI_PICKER_VISIBLE_ROWS);
            let step = dy.round() as isize;
            let next = if dy > 0.0 {
                self.emoji_picker
                    .scroll_row
                    .saturating_sub(step.unsigned_abs().max(1))
            } else {
                (self.emoji_picker.scroll_row + step.unsigned_abs().max(1)).min(max_scroll)
            };
            if next != self.emoji_picker.scroll_row {
                self.emoji_picker.scroll_row = next;
                self.request_redraw_all();
            }
            return;
        }

        let mag_visible = match self.mode {
            InteractionMode::Hovering
            | InteractionMode::DraggingSelection { .. }
            | InteractionMode::ResizingSelection { .. } => true,
            InteractionMode::Selected { monitor_idx, rect }
                if monitor_idx == idx
                    && self.select_drag.is_none()
                    && (self.active_tool.is_none()
                        || matches!(
                            self.active_tool,
                            Some(ActiveTool::Shape | ActiveTool::Aspect)
                        )) =>
            {
                let scale = self.surfaces.get(idx).map_or(1.0, |s| s.meta.scale_factor);
                self.cursor_px_per_mon[idx]
                    .is_some_and(|c| hit_test_selection_handle(rect, c, scale).is_some())
            }
            _ => false,
        };
        if mag_visible {
            let max_idx = MAG_PRESETS.len().saturating_sub(1);
            let next = if dy > 0.0 {
                (self.magnifier_zoom_idx + 1).min(max_idx)
            } else {
                self.magnifier_zoom_idx.saturating_sub(1)
            };
            if next != self.magnifier_zoom_idx {
                self.magnifier_zoom_idx = next;
                self.request_redraw_all();
            }
            return;
        }

        // 2. 悬停在截图内任意已放置元素 (或正在编辑中的文字) 上时, 滚动滚轮直接等比放大/缩小该元素
        if let InteractionMode::Selected { monitor_idx, rect } = self.mode
            && monitor_idx == idx
            && self.select_drag.is_none()
            && let Some(cursor_px) = self.cursor_px_per_mon[idx]
            && rect.contains(cursor_px)
            && self.toolbar_layouts[idx].hit_test_box(cursor_px).is_none()
        {
            let scale = self.surfaces[idx].meta.scale_factor as f32;
            let local_pt = rect.to_canvas_local(cursor_px);
            let factor = 1.08_f32.powf(dy.clamp(-6.0, 6.0));
            let cw = rect.w as f32;
            let ch = rect.h as f32;

            if self.active_text_session.is_some()
                && self.hit_test_active_text(local_pt, 8.0 * scale)
            {
                if let Some(tp) = self.plugins.text.as_mut() {
                    let old_px = tp.font_px();
                    let next_pt = (tp.font_pt * factor).clamp(12.0, 128.0 / scale.max(1.0));
                    if (next_pt - tp.font_pt).abs() > 1e-3 {
                        self.text_size_idx = None;
                        tp.font_pt = next_pt;
                        let new_px = tp.font_px();
                        if let Some(ts) = self.active_text_session.as_mut() {
                            let style = tp.style;
                            let combined =
                                compose_text_with_preedit(&ts.text, ts.cursor, &ts.preedit);
                            let (ow, oh) = measure_text_sticker_styled(&combined, old_px, style);
                            let (nw, nh) = measure_text_sticker_styled(&combined, new_px, style);
                            let (pad_x, pad_y) = match style {
                                TextStyle::Badge => text_badge_padding(new_px),
                                TextStyle::Sticker => (0.0, 0.0),
                            };
                            ts.pos.x = (ts.pos.x + (ow - nw) * 0.5)
                                .clamp(pad_x, (cw - nw - pad_x).max(pad_x));
                            ts.pos.y = (ts.pos.y + (oh - nh) * 0.5)
                                .clamp(pad_y, (ch - nh - pad_y).max(pad_y));
                        }
                        self.redraw_active_monitor(idx);
                    }
                }
                return;
            }

            if let Some(hit_id) = self.history.hit_test_top_prioritized(local_pt, 8.0 * scale) {
                let target_ids: Vec<u64> =
                    if self.selected_ids.len() > 1 && self.selected_ids.contains(&hit_id) {
                        self.selected_ids.clone()
                    } else {
                        vec![hit_id]
                    };
                let mut edits = Vec::with_capacity(target_ids.len());
                for &id in &target_ids {
                    if let Some(it) = self.history.items().iter().find(|i| i.id == id) {
                        let before = it.primitive.clone();
                        let mut after = before.clone();
                        if after.scale_uniform(factor, cw, ch) {
                            edits.push((id, before, after));
                        }
                    }
                }
                if !edits.is_empty() {
                    let now = Instant::now();
                    let coalesce = self.last_wheel_scale.as_ref().is_some_and(|(t, ids)| {
                        t.elapsed() < Duration::from_millis(400) && *ids == target_ids
                    });
                    if self.history.commit_replace_coalesced(edits, coalesce) {
                        self.last_wheel_scale = Some((now, target_ids));
                        self.redraw_active_monitor(idx);
                    }
                }
                return;
            }
        }
        match self.active_tool {
            Some(ActiveTool::Arrow) => {
                if let Some(arrow) = self.plugins.arrow.as_mut() {
                    self.arrow_width_idx = None;
                    arrow.stroke_pt = (arrow.stroke_pt + dy * 0.6).clamp(1.5, 20.0);
                    self.restyle_selected_arrows();
                    self.request_redraw_all();
                }
            }
            Some(ActiveTool::ShapeAnnotate) => {
                if let Some(shape) = self.plugins.shape_annotate.as_mut() {
                    self.shape_width_idx = None;
                    shape.stroke_pt = (shape.stroke_pt + dy * 0.6).clamp(1.5, 20.0);
                    self.restyle_selected_shapes();
                    self.request_redraw_all();
                }
            }
            Some(ActiveTool::Marker) => {
                if let Some(marker) = self.plugins.marker.as_mut() {
                    self.marker_width_idx = None;
                    marker.width_pt = (marker.width_pt + dy * 1.6).clamp(6.0, 48.0);
                    self.restyle_selected_markers(true);
                    self.request_redraw_all();
                }
            }
            Some(ActiveTool::Counter) => {
                if let Some(counter) = self.plugins.counter.as_mut() {
                    let step = if dy > 0.0 { 1 } else { -1 };
                    counter.adjust_number(step);
                    self.request_redraw_all();
                }
            }
            Some(ActiveTool::Backdrop) => {
                let adjust_radius = self.modifiers.shift_key()
                    || self.hovered_toolbar == Some(ToolbarHit::BackdropRadiusToggle);
                if let Some(bd) = self.plugins.backdrop.as_mut() {
                    if adjust_radius {
                        bd.corner_radius_pt = (bd.corner_radius_pt + dy * 2.0).clamp(0.0, 36.0);
                    } else {
                        bd.padding_pt = (bd.padding_pt + dy * 4.0).clamp(16.0, 96.0);
                    }
                    self.request_redraw_all();
                }
            }
            Some(ActiveTool::Text) => {
                if let Some(tp) = self.plugins.text.as_mut() {
                    self.text_size_idx = None;
                    tp.font_pt = (tp.font_pt + dy * 1.2).clamp(12.0, 72.0);
                    self.restyle_selected_texts();
                    self.request_redraw_all();
                }
            }
            Some(ActiveTool::Sticker) => {
                if let Some(sp) = self.plugins.sticker.as_mut() {
                    sp.size_pt = (sp.size_pt + dy * 2.5).clamp(22.0, 120.0);
                    let next_sz = sp.size_px();
                    if !self.selected_ids.is_empty() {
                        let mut edits = Vec::new();
                        for it in self.history.items() {
                            if self.selected_ids.contains(&it.id)
                                && let DrawPrimitive::CalloutSticker {
                                    center,
                                    kind,
                                    color,
                                    pointer_angle,
                                    ..
                                } = &it.primitive
                            {
                                edits.push((
                                    it.id,
                                    it.primitive.clone(),
                                    DrawPrimitive::CalloutSticker {
                                        center: *center,
                                        size_px: next_sz,
                                        kind: *kind,
                                        color: *color,
                                        pointer_angle: *pointer_angle,
                                    },
                                ));
                            }
                        }
                        self.history.commit_replace(edits);
                    }
                    self.request_redraw_all();
                }
            }
            Some(ActiveTool::Emoji) => {
                let over_picker = self.emoji_picker.open
                    && self.cursor_px_per_mon[idx].is_some_and(|c| {
                        self.toolbar_layouts[idx]
                            .emoji_picker
                            .as_ref()
                            .and_then(|ep| ep.popover_rect)
                            .is_some_and(|r| r.contains(c))
                    });
                if over_picker {
                    let all_count = filter_unicode_emojis(
                        self.emoji_picker.group_idx,
                        &self.emoji_picker.search_query,
                    )
                    .len();
                    let total_rows = all_count.div_ceil(EMOJI_PICKER_COLS).max(1);
                    let max_scroll = total_rows.saturating_sub(EMOJI_PICKER_VISIBLE_ROWS);
                    let step = dy.round() as isize;
                    let next = if dy > 0.0 {
                        self.emoji_picker
                            .scroll_row
                            .saturating_sub(step.unsigned_abs().max(1))
                    } else {
                        (self.emoji_picker.scroll_row + step.unsigned_abs().max(1)).min(max_scroll)
                    };
                    if next != self.emoji_picker.scroll_row {
                        self.emoji_picker.scroll_row = next;
                        self.request_redraw_all();
                    }
                } else if let Some(ep) = self.plugins.emoji.as_mut() {
                    self.emoji_size_idx = None;
                    ep.size_pt = (ep.size_pt + dy * 2.5).clamp(22.0, 120.0);
                    self.restyle_selected_emojis();
                    self.request_redraw_all();
                }
            }
            Some(ActiveTool::Mosaic) => {
                if let Some(mosaic) = self.plugins.mosaic.as_mut() {
                    self.mosaic_block_idx = None;
                    if mosaic.mode == MosaicMode::Brush {
                        mosaic.brush_radius_pt =
                            (mosaic.brush_radius_pt + dy * 1.8).clamp(4.0, 64.0);
                    } else {
                        let next = ((mosaic.block_pt as f32) + dy * 1.0)
                            .round()
                            .clamp(4.0, 48.0) as u32;
                        mosaic.block_pt = next;
                    }
                    self.request_redraw_all();
                }
            }
            Some(ActiveTool::Highlight) => {
                let adjust_radius = self.modifiers.shift_key()
                    || self.hovered_toolbar == Some(ToolbarHit::HighlightRadiusSlider);
                let adjust_outline_width = !adjust_radius
                    && self
                        .plugins
                        .highlight
                        .as_ref()
                        .is_some_and(|h| h.show_outline)
                    && (self.modifiers.alt_key()
                        || matches!(
                            self.hovered_toolbar,
                            Some(
                                ToolbarHit::HighlightOutlineWidth(_)
                                    | ToolbarHit::HighlightOutlineFreeWidth
                            )
                        ));
                if let Some(highlight) = self.plugins.highlight.as_mut() {
                    if adjust_radius {
                        let next_rad = highlight.corner_radius_pt + dy * 1.8;
                        highlight.set_corner_radius_pt(next_rad);
                        self.restyle_selected_highlights();
                    } else if adjust_outline_width {
                        self.highlight_outline_width_idx = None;
                        highlight.set_outline_width_pt(highlight.outline_width_pt + dy * 0.4);
                        self.restyle_selected_highlights();
                    } else {
                        let next = ((f32::from(highlight.dim_alpha)) + dy * 8.0)
                            .round()
                            .clamp(48.0, 210.0) as u8;
                        highlight.dim_alpha = next;
                    }
                    self.request_redraw_all();
                }
            }
            Some(ActiveTool::Loupe) => {
                if self.plugins.loupe.is_none() {
                    return;
                }
                let adjust_border = self.modifiers.alt_key()
                    || matches!(
                        self.hovered_toolbar,
                        Some(ToolbarHit::LoupeBorder(_) | ToolbarHit::LoupeFreeBorder)
                    );
                let adjust_radius = !adjust_border
                    && (self.modifiers.shift_key()
                        || self.hovered_toolbar == Some(ToolbarHit::LoupeFreeRadius));
                let cursor_opt = self.cursor_px_per_mon.get(idx).copied().flatten();
                let target_loupe_id = if let Some((mon_idx, sel)) = self.selected_monitor_and_rect()
                    && mon_idx == idx
                    && let Some(c) = cursor_opt
                    && sel.contains(c)
                {
                    let local = sel.to_canvas_local(c);
                    self.find_loupe_at(local).map(|(id, _, _)| id)
                } else {
                    self.history
                        .items()
                        .iter()
                        .rev()
                        .find(|it| matches!(it.primitive, DrawPrimitive::MagnifierLoupe { .. }))
                        .map(|it| it.id)
                };

                if adjust_border {
                    self.loupe_border_idx = None;
                    let new_bpx = {
                        let Some(loupe) = self.plugins.loupe.as_mut() else {
                            return;
                        };
                        loupe.border_pt = (loupe.border_pt + dy * 0.6).clamp(1.0, 12.0);
                        loupe.border_px()
                    };
                    if let Some(lid) = target_loupe_id
                        && let Some(it) = self.history.items_mut().iter_mut().find(|i| i.id == lid)
                        && let DrawPrimitive::MagnifierLoupe { border_px, .. } = &mut it.primitive
                    {
                        *border_px = new_bpx;
                    }
                } else if adjust_radius {
                    let new_rpx = {
                        let Some(loupe) = self.plugins.loupe.as_mut() else {
                            return;
                        };
                        loupe.radius_pt = (loupe.radius_pt + dy * 3.0).clamp(24.0, 160.0);
                        loupe.radius_px()
                    };
                    if let Some(lid) = target_loupe_id
                        && let Some(it) = self.history.items_mut().iter_mut().find(|i| i.id == lid)
                        && let DrawPrimitive::MagnifierLoupe { radius_px, .. } = &mut it.primitive
                    {
                        *radius_px = new_rpx;
                    }
                } else {
                    self.loupe_zoom_idx = None;
                    let new_z = {
                        let Some(loupe) = self.plugins.loupe.as_mut() else {
                            return;
                        };
                        loupe.zoom = (loupe.zoom + dy * 0.2).clamp(1.2, 6.0);
                        loupe.zoom
                    };
                    if let Some(lid) = target_loupe_id
                        && let Some(it) = self.history.items_mut().iter_mut().find(|i| i.id == lid)
                        && let DrawPrimitive::MagnifierLoupe { zoom, .. } = &mut it.primitive
                    {
                        *zoom = new_z;
                    }
                }
                self.request_redraw_all();
            }
            Some(ActiveTool::Select | ActiveTool::Shape | ActiveTool::Aspect) | None => {}
        }
    }
}

pub(super) fn clamp_to_canvas(rect: PhysicalRect, pos: PhysicalPx) -> CanvasLocalPt {
    let clamped = PhysicalPx {
        x: pos
            .x
            .clamp(rect.x, rect.x + i32::try_from(rect.w).unwrap_or(1) - 1),
        y: pos
            .y
            .clamp(rect.y, rect.y + i32::try_from(rect.h).unwrap_or(1) - 1),
    };
    rect.to_canvas_local(clamped)
}

pub(super) fn cursor_for_handle(handle: HandleKind) -> CursorIcon {
    match handle {
        HandleKind::TopLeft | HandleKind::BottomRight => CursorIcon::NwseResize,
        HandleKind::TopRight | HandleKind::BottomLeft => CursorIcon::NeswResize,
        HandleKind::Top | HandleKind::Bottom => CursorIcon::NsResize,
        HandleKind::Left | HandleKind::Right => CursorIcon::EwResize,
    }
}

impl ApplicationHandler for OverlayApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if !self.surfaces.is_empty() {
            return;
        }
        let cursor_logical = pal::cursor_logical_position(self.primary_height_logical);
        let mut focus_idx = 0_usize;
        for (i, snap) in self.monitors.iter().enumerate() {
            if let Some(pt) = cursor_logical
                && snap.meta.logical_rect().contains(pt)
            {
                focus_idx = i;
            } else if snap.meta.is_primary && cursor_logical.is_none() {
                focus_idx = i;
            }
        }
        self.hovered_monitor = focus_idx;

        let snapshots = std::mem::take(&mut self.monitors);
        for (i, snap) in snapshots.into_iter().enumerate() {
            let mon_rect = snap.meta.logical_rect();
            #[allow(unused_mut)]
            let mut attrs = WindowAttributes::default()
                .with_title("snap")
                .with_decorations(false)
                .with_resizable(false)
                .with_visible(false)
                .with_transparent(self.is_live_preview)
                .with_position(LogicalPosition::new(mon_rect.x, mon_rect.y))
                .with_inner_size(LogicalSize::new(mon_rect.w, mon_rect.h));
            #[cfg(target_os = "macos")]
            {
                attrs = attrs
                    .with_movable_by_window_background(false)
                    .with_has_shadow(false);
            }
            let window = match event_loop.create_window(attrs) {
                Ok(w) => Arc::new(w),
                Err(e) => {
                    self.release_instance_lock();
                    self.outcome = Err(OverlayError {
                        code: "WINDOW_CREATE_FAILED",
                        message: e.to_string(),
                    });
                    self.finish_session(event_loop);
                    return;
                }
            };
            window.set_cursor(CursorIcon::Crosshair);

            #[cfg(target_os = "macos")]
            {
                pal::macos::prepare_macos_overlay_window(
                    &window,
                    snap.meta.display_id,
                    mon_rect,
                    self.primary_height_logical,
                    snap.meta.scale_factor,
                );
                if self.is_live_preview {
                    pal::macos::set_macos_overlay_window_opaque(&window, false);
                }
            }

            let display = match DisplaySurface::create_with_opacity(
                window.clone(),
                snap.meta.width_px,
                snap.meta.height_px,
                snap.meta.scale_factor,
                !self.is_live_preview,
            ) {
                Ok(d) => d,
                Err(msg) => {
                    self.release_instance_lock();
                    self.outcome = Err(OverlayError {
                        code: "SURFACE_FAILED",
                        message: msg,
                    });
                    self.finish_session(event_loop);
                    return;
                }
            };

            self.window_to_mon.insert(window.id(), i);
            let cache = if self.is_live_preview {
                MonitorCanvasCache::empty_live(snap.meta.width_px, snap.meta.height_px)
            } else {
                MonitorCanvasCache::from_snapshot(&snap)
            };
            let meta = snap.meta;
            drop(snap.rgba);
            self.surfaces.push(MonitorSurface {
                meta,
                cache,
                window,
                display,
                last_cursor: CursorIcon::Crosshair,
                ime_allowed: false,
                ime_level_lowered: false,
                prev_dirty_bounds: None,
                prev_unbounded_full: true,
                prev_mode_tag: 0,
            });
            self.cursor_px_per_mon.push(None);
            self.snapped_rect_per_mon.push(None);
            self.snapped_app_per_mon.push(None);
            self.snapped_window_id_per_mon.push(None);
            self.toolbar_layouts.push(ToolbarLayout::default());
            self.toolbar_keys.push(None);
        }

        if let Some(pt) = cursor_logical
            && let Some(surf) = self.surfaces.get(focus_idx)
        {
            let px = surf.meta.logical_to_local_px(pt);
            if !self.is_live_preview {
                self.captured_cursor = Some((focus_idx, px));
            }
            self.update_hover(focus_idx, px);
        }
        self.redraw_all();

        for (i, surf) in self.surfaces.iter_mut().enumerate() {
            #[cfg(target_os = "macos")]
            pal::macos::reveal_macos_overlay_window(&surf.window, i == focus_idx);
            #[cfg(not(target_os = "macos"))]
            {
                surf.window.set_visible(true);
                if i == focus_idx {
                    surf.window.focus_window();
                }
            }
            surf.display.finish_initial_reveal();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.finished {
            if !self.warm_mode {
                event_loop.exit();
            }
            return;
        }
        self.poll_and_reload_config(false);
        self.poll_marker_ocr();
        let now = Instant::now();
        let next_config_poll = self.last_config_poll + Duration::from_millis(250);
        let mut next_wake = next_config_poll;
        // 实时透视悬停期轻量刷新可见窗口 Z-order 栈, 避免视频窗移动/全屏/切换后吸附框失准
        if self.is_live_preview && matches!(self.mode, InteractionMode::Hovering) {
            let poll_interval = Duration::from_millis(350);
            if now.duration_since(self.last_live_windows_poll) >= poll_interval {
                self.last_live_windows_poll = now;
                let metas: Vec<MonitorMeta> =
                    self.surfaces.iter().map(|s| s.meta.clone()).collect();
                self.windows_z = pal::collect_window_rects_only(&metas);
                let hm = self.hovered_monitor;
                if let Some(pos) = self.cursor_px_per_mon.get(hm).copied().flatten() {
                    let prev_rect = self.snapped_rect_per_mon.get(hm).copied().flatten();
                    let prev_wid = self.snapped_window_id_per_mon.get(hm).copied().flatten();
                    self.update_hover(hm, pos);
                    let next_rect = self.snapped_rect_per_mon.get(hm).copied().flatten();
                    let next_wid = self.snapped_window_id_per_mon.get(hm).copied().flatten();
                    if prev_rect != next_rect || prev_wid != next_wid {
                        self.redraw_active_monitor(hm);
                    }
                }
            }
            next_wake = next_wake.min(self.last_live_windows_poll + poll_interval);
        }
        if self.marker_ocr_rx.is_some() {
            next_wake = next_wake.min(now + Duration::from_millis(16));
        }
        if let Some(pending) = self.marker_ocr_pending {
            next_wake = next_wake.min(pending.due);
        }
        if let Some((_, started)) = self.tooltip_hover_since
            && !self.tooltip_visible
        {
            let deadline = started + TOOLTIP_DELAY;
            if now >= deadline {
                self.tooltip_visible = true;
                self.request_redraw_all();
            } else {
                next_wake = next_wake.min(deadline);
            }
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(next_wake));
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        if self.finished {
            return;
        }
        let Some(&idx) = self.window_to_mon.get(&window_id) else {
            return;
        };

        match event {
            WindowEvent::Focused(true) => {
                self.poll_and_reload_config(true);
            }
            #[cfg(target_os = "macos")]
            WindowEvent::Moved(_) => {
                if let Some(surf) = self.surfaces.get(idx) {
                    pal::macos::enforce_macos_overlay_frame(
                        &surf.window,
                        surf.meta.display_id,
                        surf.meta.logical_rect(),
                        self.primary_height_logical,
                    );
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(surf) = self.surfaces.get_mut(idx) {
                    surf.meta.scale_factor = scale_factor;
                    surf.display.update_scale(scale_factor);
                    if let Some(slot) = self.toolbar_keys.get_mut(idx) {
                        *slot = None;
                    }
                }
                if self
                    .selected_monitor_and_rect()
                    .is_some_and(|(m, _)| m == idx)
                {
                    self.sync_tool_scale(idx);
                }
                if let Some(surf) = self.surfaces.get(idx) {
                    surf.window.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                self.redraw_monitor(idx);
            }
            WindowEvent::ModifiersChanged(mods) => {
                let prev_alt = self.modifiers.alt_key();
                let prev_shift = self.modifiers.shift_key();
                self.modifiers = mods.state();
                let alt_changed = prev_alt != self.modifiers.alt_key();
                let shift_changed = prev_shift != self.modifiers.shift_key();
                if self.active_tool == Some(ActiveTool::Marker)
                    && (alt_changed
                        || (shift_changed
                            && self
                                .plugins
                                .marker
                                .as_ref()
                                .is_some_and(|m| !m.text_snap || self.modifiers.alt_key())))
                    && let Some((mon_idx, _)) = self.selected_monitor_and_rect()
                {
                    if let Some(rect) = match self.mode {
                        InteractionMode::DrawingTool { monitor_idx, rect }
                            if monitor_idx == mon_idx =>
                        {
                            Some(rect)
                        }
                        _ => None,
                    } && let Some(pos) = self.cursor_px_per_mon.get(mon_idx).copied().flatten()
                    {
                        let cur_mods = self.current_modifiers();
                        let _ = self.dispatch_tool_event(ToolEvent::PointerMove {
                            pos: clamp_to_canvas(rect, pos),
                            modifiers: cur_mods,
                        });
                    }
                    self.update_cursor_icon(mon_idx);
                    if let Some(surf) = self.surfaces.get(mon_idx) {
                        surf.window.request_redraw();
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                #[cfg(target_os = "macos")]
                if matches!(self.mode, InteractionMode::Hovering)
                    && !self.surfaces[idx].window.has_focus()
                    && self
                        .last_focus_retry
                        .is_none_or(|t| t.elapsed() >= Duration::from_millis(180))
                {
                    self.last_focus_retry = Some(Instant::now());
                    pal::macos::activate_macos_overlay_window(&self.surfaces[idx].window);
                }
                let win_sz = self.surfaces[idx].window.inner_size();
                let cw = self.surfaces[idx].cache.width_px.max(1);
                let ch = self.surfaces[idx].cache.height_px.max(1);
                let mut px_x = position.x;
                let mut px_y = position.y;
                if win_sz.width > 0
                    && win_sz.height > 0
                    && (win_sz.width != cw || win_sz.height != ch)
                {
                    px_x *= f64::from(cw) / f64::from(win_sz.width);
                    px_y *= f64::from(ch) / f64::from(win_sz.height);
                }
                let px = PhysicalPx {
                    x: px_x.round() as i32,
                    y: px_y.round() as i32,
                };
                let is_idle_selected = matches!(self.mode, InteractionMode::Selected { monitor_idx, .. } if monitor_idx == idx)
                    && self.select_drag.is_none()
                    && self.dragging_highlight_slider.is_none();
                let prev_visual_state = is_idle_selected.then(|| {
                    let handle_mag = (self.active_tool.is_none()
                        || self.active_tool == Some(ActiveTool::Shape))
                        && self.cursor_px_per_mon[idx].is_some_and(|c| {
                            self.toolbar_layouts
                                .get(idx)
                                .is_none_or(|tb| tb.hit_test(c).is_none())
                                && self.selected_monitor_and_rect().is_some_and(|(_, r)| {
                                    hit_test_selection_handle(
                                        r,
                                        c,
                                        self.surfaces[idx].meta.scale_factor,
                                    )
                                    .is_some()
                                })
                        });
                    (
                        self.hovered_toolbar,
                        self.hovered_marker_line_for_monitor(idx),
                        handle_mag,
                    )
                });
                let prev_hovered = self.hovered_monitor;
                self.handle_pointer_move(idx, px);
                self.update_cursor_icon(idx);
                let need_redraw = match prev_visual_state {
                    Some((prev_tb, prev_line, prev_mag)) => {
                        let new_mag = (self.active_tool.is_none()
                            || self.active_tool == Some(ActiveTool::Shape))
                            && self
                                .toolbar_layouts
                                .get(idx)
                                .is_none_or(|tb| tb.hit_test(px).is_none())
                            && self.selected_monitor_and_rect().is_some_and(|(_, r)| {
                                hit_test_selection_handle(
                                    r,
                                    px,
                                    self.surfaces[idx].meta.scale_factor,
                                )
                                .is_some()
                            });
                        new_mag
                            || prev_mag
                            || self.hovered_toolbar != prev_tb
                            || self.hovered_marker_line_for_monitor(idx) != prev_line
                    }
                    None => true,
                };
                if need_redraw {
                    self.surfaces[idx].window.request_redraw();
                }
                if self.hovered_monitor != prev_hovered && prev_hovered < self.surfaces.len() {
                    self.surfaces[prev_hovered].window.request_redraw();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                self.handle_mouse_wheel(idx, delta);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(pos) = self.cursor_px_per_mon[idx] {
                    self.handle_left_press(idx, pos, event_loop);
                    if !self.finished {
                        self.redraw_active_monitor(idx);
                    }
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(pos) = self.cursor_px_per_mon[idx] {
                    self.handle_left_release(idx, pos, event_loop);
                    if !self.finished {
                        self.redraw_active_monitor(idx);
                    }
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } => {
                if matches!(self.mode, InteractionMode::Hovering) {
                    self.cancel_and_exit(event_loop);
                } else if self.active_tool.is_some() {
                    self.deactivate_tool();
                    self.redraw_all();
                } else {
                    self.reset_to_hovering();
                    self.redraw_all();
                }
            }
            WindowEvent::Ime(ime_ev) => {
                let mut dirty = false;
                match ime_ev {
                    Ime::Enabled | Ime::Disabled => {
                        if let Some(ts) = self.active_text_session.as_mut()
                            && !ts.preedit.is_empty()
                        {
                            ts.preedit.clear();
                            dirty = true;
                        }
                        if !self.shape_text_preedit.is_empty() {
                            self.shape_text_preedit.clear();
                            dirty = true;
                        }
                        if !self.emoji_picker.search_preedit.is_empty() {
                            self.emoji_picker.search_preedit.clear();
                            dirty = true;
                        }
                    }
                    Ime::Preedit(text, _) => {
                        if let Some(ts) = self.active_text_session.as_mut() {
                            ts.preedit = text;
                            dirty = true;
                        } else if self.shape_text_editing {
                            self.shape_text_preedit = text;
                            dirty = true;
                        } else if self.emoji_picker.open && self.emoji_picker.search_focused {
                            self.emoji_picker.search_preedit = text;
                            dirty = true;
                        }
                        if dirty && self.active_text_session.is_some() {
                            self.keep_active_text_in_canvas(false);
                        }
                    }
                    Ime::Commit(text) => {
                        if let Some(ts) = self.active_text_session.as_mut() {
                            ts.preedit.clear();
                            if insert_text_at_cursor(
                                &mut ts.text,
                                &mut ts.cursor,
                                &text,
                                240,
                                false,
                            ) {
                                dirty = true;
                            }
                        } else if self.shape_text_editing {
                            self.shape_text_preedit.clear();
                            for ch in text.chars() {
                                if !ch.is_control() && self.custom_shape_text.chars().count() < 24 {
                                    self.custom_shape_text.push(ch);
                                    dirty = true;
                                }
                            }
                            if dirty {
                                self.selection_shape =
                                    SelectionShape::Text(self.custom_shape_text.clone());
                            }
                        } else if self.emoji_picker.open && self.emoji_picker.search_focused {
                            self.emoji_picker.search_preedit.clear();
                            for ch in text.chars() {
                                if !ch.is_control()
                                    && self.emoji_picker.search_query.chars().count() < 48
                                {
                                    self.emoji_picker.search_query.push(ch);
                                    self.emoji_picker.scroll_row = 0;
                                    dirty = true;
                                }
                            }
                        }
                        if dirty && self.active_text_session.is_some() {
                            self.keep_active_text_in_canvas(false);
                        }
                    }
                }
                if dirty {
                    self.redraw_all();
                }
            }
            WindowEvent::KeyboardInput { event: key_ev, .. } => {
                if key_ev.state == ElementState::Released {
                    if matches!(key_ev.logical_key, Key::Named(NamedKey::Space)) {
                        self.space_held = false;
                        if let Some(pos) = self.cursor_px_per_mon[idx] {
                            self.drag_move_last_px = Some(pos);
                        }
                    }
                    return;
                }
                if key_ev.state != ElementState::Pressed {
                    return;
                }

                let cmd = self.modifiers.super_key() || self.modifiers.control_key();
                let shift = self.modifiers.shift_key();

                if self.active_text_session.is_some() {
                    let alt = self.modifiers.alt_key();
                    if matches!(key_ev.logical_key, Key::Named(NamedKey::Escape)) {
                        if let Some(ts) = self.active_text_session.as_mut() {
                            ts.preedit.clear();
                        }
                        self.commit_active_text_session();
                        self.redraw_all();
                        return;
                    }
                    if matches!(key_ev.logical_key, Key::Named(NamedKey::Enter)) && cmd {
                        if let Some(ts) = self.active_text_session.as_mut() {
                            ts.preedit.clear();
                        }
                        self.commit_active_text_session();
                        self.redraw_all();
                        return;
                    }
                    if is_backspace_key(&key_ev) {
                        if let Some(ts) = self.active_text_session.as_mut() {
                            // 抵达 KeyboardInput 说明 IME 未消费该退格键, 清理可能残留的 preedit 避免锁死退格
                            ts.preedit.clear();
                            if backspace_at_cursor(&mut ts.text, &mut ts.cursor, cmd) {
                                self.redraw_all();
                            }
                        }
                        return;
                    }
                    if is_forward_delete_key(&key_ev) {
                        if let Some(ts) = self.active_text_session.as_mut() {
                            ts.preedit.clear();
                            if delete_forward_at_cursor(&mut ts.text, &mut ts.cursor) {
                                self.redraw_all();
                            }
                        }
                        return;
                    }
                    if self.has_active_preedit() {
                        return;
                    }
                    let (font_px, bold) = self
                        .plugins
                        .text
                        .as_ref()
                        .map_or((24.0, true), |p| (p.font_px(), p.style == TextStyle::Badge));
                    match key_ev.logical_key {
                        Key::Named(NamedKey::ArrowLeft) => {
                            if let Some(ts) = self.active_text_session.as_mut()
                                && move_cursor_horizontal(&ts.text, &mut ts.cursor, false, cmd, alt)
                            {
                                self.redraw_all();
                            }
                            return;
                        }
                        Key::Named(NamedKey::ArrowRight) => {
                            if let Some(ts) = self.active_text_session.as_mut()
                                && move_cursor_horizontal(&ts.text, &mut ts.cursor, true, cmd, alt)
                            {
                                self.redraw_all();
                            }
                            return;
                        }
                        Key::Named(NamedKey::ArrowUp) => {
                            if let Some(ts) = self.active_text_session.as_mut()
                                && move_cursor_vertical(
                                    &ts.text,
                                    &mut ts.cursor,
                                    false,
                                    font_px,
                                    bold,
                                    cmd,
                                )
                            {
                                self.redraw_all();
                            }
                            return;
                        }
                        Key::Named(NamedKey::ArrowDown) => {
                            if let Some(ts) = self.active_text_session.as_mut()
                                && move_cursor_vertical(
                                    &ts.text,
                                    &mut ts.cursor,
                                    true,
                                    font_px,
                                    bold,
                                    cmd,
                                )
                            {
                                self.redraw_all();
                            }
                            return;
                        }
                        Key::Named(NamedKey::Home) => {
                            if let Some(ts) = self.active_text_session.as_mut() {
                                let moved = if cmd {
                                    move_cursor_vertical(
                                        &ts.text,
                                        &mut ts.cursor,
                                        false,
                                        font_px,
                                        bold,
                                        true,
                                    )
                                } else {
                                    move_cursor_horizontal(
                                        &ts.text,
                                        &mut ts.cursor,
                                        false,
                                        true,
                                        false,
                                    )
                                };
                                if moved {
                                    self.redraw_all();
                                }
                            }
                            return;
                        }
                        Key::Named(NamedKey::End) => {
                            if let Some(ts) = self.active_text_session.as_mut() {
                                let moved = if cmd {
                                    move_cursor_vertical(
                                        &ts.text,
                                        &mut ts.cursor,
                                        true,
                                        font_px,
                                        bold,
                                        true,
                                    )
                                } else {
                                    move_cursor_horizontal(
                                        &ts.text,
                                        &mut ts.cursor,
                                        true,
                                        true,
                                        false,
                                    )
                                };
                                if moved {
                                    self.redraw_all();
                                }
                            }
                            return;
                        }
                        _ => {}
                    }
                    if cmd
                        && matches!(key_ev.physical_key, PhysicalKey::Code(KeyCode::KeyV))
                        && let Some(pasted) = read_clipboard_text()
                    {
                        let changed = self.active_text_session.as_mut().is_some_and(|ts| {
                            insert_text_at_cursor(&mut ts.text, &mut ts.cursor, &pasted, 240, true)
                        });
                        if changed {
                            self.keep_active_text_in_canvas(false);
                            self.redraw_all();
                        }
                        return;
                    }
                    match key_ev.logical_key {
                        Key::Named(NamedKey::Enter) => {
                            let changed = self.active_text_session.as_mut().is_some_and(|ts| {
                                insert_text_at_cursor(&mut ts.text, &mut ts.cursor, "\n", 240, true)
                            });
                            if changed {
                                self.keep_active_text_in_canvas(false);
                                self.redraw_all();
                            }
                        }
                        _ if !cmd => {
                            if let Some(txt) = key_ev.text.as_deref() {
                                let changed = self.active_text_session.as_mut().is_some_and(|ts| {
                                    insert_text_at_cursor(
                                        &mut ts.text,
                                        &mut ts.cursor,
                                        txt,
                                        240,
                                        false,
                                    )
                                });
                                if changed {
                                    self.keep_active_text_in_canvas(false);
                                    self.redraw_all();
                                }
                            }
                        }
                        _ => {}
                    }
                    return;
                }

                if self.shape_text_editing {
                    if matches!(
                        key_ev.logical_key,
                        Key::Named(NamedKey::Escape | NamedKey::Enter)
                    ) {
                        self.shape_text_editing = false;
                        self.shape_text_preedit.clear();
                        self.redraw_all();
                        return;
                    }
                    if is_delete_key(&key_ev) {
                        self.shape_text_preedit.clear();
                        if delete_last_line_or_char(&mut self.custom_shape_text, cmd) {
                            self.selection_shape =
                                SelectionShape::Text(self.custom_shape_text.clone());
                            self.redraw_all();
                        }
                        return;
                    }
                    if self.has_active_preedit() {
                        return;
                    }
                    if cmd
                        && matches!(key_ev.physical_key, PhysicalKey::Code(KeyCode::KeyV))
                        && let Some(pasted) = read_clipboard_text()
                    {
                        let mut changed = false;
                        for ch in pasted.chars() {
                            if !ch.is_control() && self.custom_shape_text.chars().count() < 24 {
                                self.custom_shape_text.push(ch);
                                changed = true;
                            }
                        }
                        if changed {
                            self.selection_shape =
                                SelectionShape::Text(self.custom_shape_text.clone());
                            self.redraw_all();
                        }
                        return;
                    }
                    if !cmd && let Some(txt) = key_ev.text.as_deref() {
                        let mut changed = false;
                        for ch in txt.chars() {
                            if !ch.is_control() && self.custom_shape_text.chars().count() < 24 {
                                self.custom_shape_text.push(ch);
                                changed = true;
                            }
                        }
                        if changed {
                            self.selection_shape =
                                SelectionShape::Text(self.custom_shape_text.clone());
                            self.redraw_all();
                        }
                    }
                    return;
                }

                if self.emoji_picker.open && self.emoji_picker.search_focused {
                    if matches!(
                        key_ev.logical_key,
                        Key::Named(NamedKey::Escape | NamedKey::Enter)
                    ) {
                        self.emoji_picker.search_focused = false;
                        self.emoji_picker.search_preedit.clear();
                        self.redraw_all();
                        return;
                    }
                    if is_delete_key(&key_ev) {
                        self.emoji_picker.search_preedit.clear();
                        if delete_last_line_or_char(&mut self.emoji_picker.search_query, cmd) {
                            self.emoji_picker.scroll_row = 0;
                            self.redraw_all();
                        }
                        return;
                    }
                    if self.has_active_preedit() {
                        return;
                    }
                    if cmd
                        && matches!(key_ev.physical_key, PhysicalKey::Code(KeyCode::KeyV))
                        && let Some(pasted) = read_clipboard_text()
                    {
                        let mut changed = false;
                        for ch in pasted.chars() {
                            if !ch.is_control()
                                && self.emoji_picker.search_query.chars().count() < 48
                            {
                                self.emoji_picker.search_query.push(ch);
                                changed = true;
                            }
                        }
                        if changed {
                            self.emoji_picker.scroll_row = 0;
                            self.redraw_all();
                        }
                        return;
                    }
                    if !cmd && let Some(txt) = key_ev.text.as_deref() {
                        let mut changed = false;
                        for ch in txt.chars() {
                            if !ch.is_control()
                                && self.emoji_picker.search_query.chars().count() < 48
                            {
                                self.emoji_picker.search_query.push(ch);
                                changed = true;
                            }
                        }
                        if changed {
                            self.emoji_picker.scroll_row = 0;
                            self.redraw_all();
                        }
                    }
                    return;
                }

                if self.aspect_editing_w || self.aspect_editing_h {
                    match key_ev.logical_key {
                        Key::Named(NamedKey::Escape) => {
                            self.aspect_editing_w = false;
                            self.aspect_editing_h = false;
                            self.redraw_all();
                        }
                        Key::Named(NamedKey::Enter) => {
                            self.commit_aspect_field_edit();
                            self.redraw_all();
                        }
                        Key::Named(NamedKey::Backspace | NamedKey::Delete) => {
                            let buf = if self.aspect_editing_w {
                                &mut self.aspect_width_input
                            } else {
                                &mut self.aspect_height_input
                            };
                            buf.pop();
                            self.redraw_all();
                        }
                        _ if !cmd => {
                            if let Some(txt) = key_ev.text.as_deref() {
                                let buf = if self.aspect_editing_w {
                                    &mut self.aspect_width_input
                                } else {
                                    &mut self.aspect_height_input
                                };
                                let mut changed = false;
                                for ch in txt.chars() {
                                    if ch.is_ascii_digit() && buf.len() < 5 {
                                        buf.push(ch);
                                        changed = true;
                                    }
                                }
                                if changed {
                                    self.redraw_all();
                                }
                            }
                        }
                        _ => {}
                    }
                    return;
                }

                if self.active_tool == Some(ActiveTool::Counter)
                    && !cmd
                    && self.selected_monitor_and_rect().is_some()
                    && let Some(txt) = key_ev.text.as_deref()
                    && txt
                        .chars()
                        .all(|c| c.is_ascii_digit() || c == '+' || c == '-')
                    && !txt.is_empty()
                {
                    if let Some(counter) = self.plugins.counter.as_mut() {
                        for ch in txt.chars() {
                            if let Some(d) = ch.to_digit(10) {
                                counter.push_digit(d as u8);
                            } else if ch == '+' {
                                counter.adjust_number(1);
                            } else if ch == '-' {
                                counter.adjust_number(-1);
                            }
                        }
                        self.redraw_all();
                    }
                    return;
                }

                if is_delete_key(&key_ev) && !self.selected_ids.is_empty() {
                    if self.history.delete_ids(&self.selected_ids) {
                        self.selected_ids.clear();
                        self.redraw_all();
                    }
                    return;
                }

                match key_ev.logical_key {
                    Key::Named(NamedKey::Space) => {
                        if !self.space_held {
                            self.space_held = true;
                            self.drag_move_last_px = self.cursor_px_per_mon[idx];
                        }
                        return;
                    }
                    Key::Named(NamedKey::Escape) => {
                        self.handle_escape_key(event_loop);
                        return;
                    }
                    Key::Named(NamedKey::Enter) => {
                        let save = shift;
                        let lossless = self.modifiers.alt_key() && self.plugins.optimize.is_some();
                        if matches!(self.mode, InteractionMode::Hovering) {
                            let mon_idx = self.hovered_monitor;
                            if let Some((w, h)) = self
                                .surfaces
                                .get(mon_idx)
                                .map(|s| (s.cache.width_px, s.cache.height_px))
                            {
                                let snapped =
                                    self.snapped_rect_per_mon.get(mon_idx).copied().flatten();
                                let sel = snapped.unwrap_or(PhysicalRect { x: 0, y: 0, w, h });
                                let win_id = snapped.and_then(|_| {
                                    self.snapped_window_id_per_mon
                                        .get(mon_idx)
                                        .copied()
                                        .flatten()
                                });
                                if self.session.quick_mode
                                    || !self.session.after_capture.open_editor
                                {
                                    if self.is_live_preview
                                        && !self.session.after_capture.pin_to_screen
                                    {
                                        self.capture_live_target_and_export(
                                            mon_idx, sel, win_id, save, lossless, event_loop,
                                        );
                                    } else {
                                        self.selected_window_id = win_id;
                                        self.locked_isolated_window = None;
                                        self.mode = InteractionMode::Selected {
                                            monitor_idx: mon_idx,
                                            rect: sel,
                                        };
                                        self.execute_quick_capture_and_finish(event_loop);
                                    }
                                    return;
                                }
                                self.history_cursor = None;
                                self.selected_window_id = win_id;
                                self.locked_isolated_window = None;
                                if self.is_live_preview {
                                    let target_iso_wid = win_id.filter(|_| {
                                        !(sel.w >= w.saturating_sub(2)
                                            && sel.h >= h.saturating_sub(2))
                                            && self.session.window_background
                                                == WindowBackgroundMode::Transparent
                                            && matches!(self.selection_shape, SelectionShape::Rect)
                                    });
                                    if let Err(err) = self.freeze_live_frame_now(target_iso_wid) {
                                        self.release_instance_lock();
                                        self.outcome = Err(err);
                                        self.finish_session(event_loop);
                                        return;
                                    }
                                }
                                self.mode = InteractionMode::Selected {
                                    monitor_idx: mon_idx,
                                    rect: sel,
                                };
                                self.sync_tool_scale(mon_idx);
                                self.on_selection_changed();
                                self.redraw_all();
                            }
                            return;
                        }
                        self.export_and_finish(event_loop, save, lossless);
                        return;
                    }
                    Key::Named(NamedKey::F1)
                        if !cmd && matches!(self.mode, InteractionMode::Hovering) =>
                    {
                        self.show_shortcut_hud = !self.show_shortcut_hud;
                        self.redraw_all();
                        return;
                    }
                    Key::Character(ref ch)
                        if !cmd && ch == "?" && matches!(self.mode, InteractionMode::Hovering) =>
                    {
                        self.show_shortcut_hud = !self.show_shortcut_hud;
                        self.redraw_all();
                        return;
                    }
                    Key::Character(ref ch) if !cmd && ch == "!" => {
                        self.show_captured_cursor = !self.show_captured_cursor;
                        self.redraw_all();
                        return;
                    }
                    Key::Named(NamedKey::Tab) if matches!(self.mode, InteractionMode::Hovering) => {
                        self.snap_detect_mode = match self.snap_detect_mode {
                            SnapDetectMode::Window => {
                                let _ = self.ensure_ax_trusted();
                                SnapDetectMode::Element
                            }
                            SnapDetectMode::Element => SnapDetectMode::Window,
                        };
                        self.last_ax_cache = None;
                        if let Some(pos) = self.cursor_px_per_mon.get(idx).copied().flatten() {
                            self.update_hover(idx, pos);
                        }
                        self.redraw_all();
                        return;
                    }
                    Key::Named(NamedKey::Tab) if self.active_tool == Some(ActiveTool::Mosaic) => {
                        if let Some(mosaic) = self.plugins.mosaic.as_mut() {
                            mosaic.mode = if mosaic.mode == MosaicMode::Rect {
                                MosaicMode::Brush
                            } else {
                                MosaicMode::Rect
                            };
                            mosaic.reset();
                            self.redraw_all();
                        }
                        return;
                    }
                    Key::Named(NamedKey::Tab) if self.active_tool == Some(ActiveTool::Arrow) => {
                        if let Some(arrow) = self.plugins.arrow.as_mut() {
                            arrow.style = match arrow.style {
                                ArrowStyle::Single => ArrowStyle::Double,
                                ArrowStyle::Double => ArrowStyle::Line,
                                ArrowStyle::Line => ArrowStyle::Single,
                            };
                            self.restyle_selected_arrows();
                            self.redraw_all();
                        }
                        return;
                    }
                    Key::Named(NamedKey::Tab)
                        if self.active_tool == Some(ActiveTool::ShapeAnnotate) =>
                    {
                        if let Some(shape) = self.plugins.shape_annotate.as_mut() {
                            shape.kind = match shape.kind {
                                AnnotateShapeKind::Rect => AnnotateShapeKind::Ellipse,
                                AnnotateShapeKind::Ellipse => AnnotateShapeKind::Rect,
                            };
                            self.restyle_selected_shapes();
                            self.redraw_all();
                        }
                        return;
                    }
                    Key::Named(NamedKey::Tab) if self.active_tool == Some(ActiveTool::Marker) => {
                        if let Some(marker) = self.plugins.marker.as_mut() {
                            marker.style = match marker.style {
                                MarkerStyle::Highlight => MarkerStyle::Wave,
                                MarkerStyle::Wave => MarkerStyle::Underline,
                                MarkerStyle::Underline => MarkerStyle::Highlight,
                            };
                            self.restyle_selected_markers(false);
                            self.redraw_all();
                        }
                        return;
                    }
                    Key::Named(NamedKey::Tab)
                        if self.active_tool == Some(ActiveTool::Text)
                            && self.active_text_session.is_none() =>
                    {
                        if let Some(tp) = self.plugins.text.as_mut() {
                            tp.style = match tp.style {
                                TextStyle::Badge => TextStyle::Sticker,
                                TextStyle::Sticker => TextStyle::Badge,
                            };
                            self.restyle_selected_texts();
                            self.redraw_all();
                        }
                        return;
                    }
                    Key::Named(NamedKey::Tab) if self.active_tool == Some(ActiveTool::Loupe) => {
                        if let Some(loupe) = self.plugins.loupe.as_mut() {
                            loupe.drag_mode = match loupe.drag_mode {
                                LoupeDragMode::Lens => LoupeDragMode::Content,
                                LoupeDragMode::Content => LoupeDragMode::Lens,
                            };
                            self.redraw_all();
                        }
                        return;
                    }
                    Key::Named(NamedKey::Tab) if self.active_tool == Some(ActiveTool::Shape) => {
                        self.selection_shape =
                            self.selection_shape.cycle_next(&self.custom_shape_text);
                        self.redraw_all();
                        return;
                    }
                    _ => {}
                }

                if let PhysicalKey::Code(code) = key_ev.physical_key {
                    let is_hover_or_drag = matches!(
                        self.mode,
                        InteractionMode::Hovering | InteractionMode::DraggingSelection { .. }
                    );
                    match code {
                        KeyCode::Comma if cmd => {
                            self.open_settings_and_finish(event_loop);
                        }
                        KeyCode::Comma if !cmd && !self.capture_history.is_empty() => {
                            let next_idx = match self.history_cursor {
                                None => 0,
                                Some(i) => {
                                    (i + 1).min(self.capture_history.len().saturating_sub(1))
                                }
                            };
                            if self.is_live_preview
                                && let Err(err) = self.freeze_live_frame_now(None)
                            {
                                self.release_instance_lock();
                                self.outcome = Err(err);
                                self.finish_session(event_loop);
                                return;
                            }
                            if self.apply_history_entry(next_idx) {
                                self.redraw_all();
                            }
                        }
                        KeyCode::Period if !cmd && !self.capture_history.is_empty() => {
                            if let Some(i) = self.history_cursor
                                && i > 0
                                && self.apply_history_entry(i - 1)
                            {
                                self.redraw_all();
                            }
                        }
                        KeyCode::KeyR if !cmd => {
                            if self.is_live_preview
                                && let Err(err) = self.freeze_live_frame_now(None)
                            {
                                self.release_instance_lock();
                                self.outcome = Err(err);
                                self.finish_session(event_loop);
                                return;
                            }
                            if self.apply_history_entry(0) {
                                if shift {
                                    self.export_and_finish(event_loop, false, false);
                                } else {
                                    self.redraw_all();
                                }
                            }
                        }
                        KeyCode::Backquote if !cmd => {
                            self.show_captured_cursor = !self.show_captured_cursor;
                            self.redraw_all();
                        }
                        KeyCode::KeyW if !cmd && is_hover_or_drag => {
                            self.nudge_cursor_by_1px(idx, 0, -1);
                        }
                        KeyCode::KeyS if !cmd && is_hover_or_drag => {
                            self.nudge_cursor_by_1px(idx, 0, 1);
                        }
                        KeyCode::KeyA if !cmd && is_hover_or_drag => {
                            self.nudge_cursor_by_1px(idx, -1, 0);
                        }
                        KeyCode::KeyD if !cmd && is_hover_or_drag => {
                            self.nudge_cursor_by_1px(idx, 1, 0);
                        }
                        KeyCode::ArrowUp
                        | KeyCode::ArrowDown
                        | KeyCode::ArrowLeft
                        | KeyCode::ArrowRight
                            if !cmd =>
                        {
                            let (dx, dy) = match code {
                                KeyCode::ArrowUp => (0, -1),
                                KeyCode::ArrowDown => (0, 1),
                                KeyCode::ArrowLeft => (-1, 0),
                                _ => (1, 0),
                            };
                            if is_hover_or_drag {
                                self.nudge_cursor_by_1px(idx, dx, dy);
                            } else if let InteractionMode::ResizingSelection {
                                monitor_idx,
                                origin_rect,
                                handle,
                                start_px,
                            } = self.mode
                            {
                                let mw = self.surfaces[monitor_idx].cache.width_px;
                                let mh = self.surfaces[monitor_idx].cache.height_px;
                                let resized = apply_resize(origin_rect, handle, dx, dy, mw, mh);
                                self.mode = InteractionMode::ResizingSelection {
                                    monitor_idx,
                                    origin_rect: resized,
                                    handle,
                                    start_px,
                                };
                                self.invalidate_marker_ocr();
                                self.redraw_all();
                            } else if let InteractionMode::Selected { rect, .. } = self.mode
                                && self.active_tool == Some(ActiveTool::Loupe)
                                && (self.modifiers.alt_key()
                                    || self
                                        .plugins
                                        .loupe
                                        .as_ref()
                                        .is_some_and(|l| l.drag_mode == LoupeDragMode::Content))
                            {
                                let target_id = self
                                    .selected_ids
                                    .iter()
                                    .copied()
                                    .rev()
                                    .find(|id| {
                                        self.history.items().iter().any(|it| {
                                            it.id == *id
                                                && matches!(
                                                    it.primitive,
                                                    DrawPrimitive::MagnifierLoupe { .. }
                                                )
                                        })
                                    })
                                    .or_else(|| {
                                        self.history
                                            .items()
                                            .iter()
                                            .rev()
                                            .find(|it| {
                                                matches!(
                                                    it.primitive,
                                                    DrawPrimitive::MagnifierLoupe { .. }
                                                )
                                            })
                                            .map(|it| it.id)
                                    });
                                if let Some(lid) = target_id
                                    && let Some(it) =
                                        self.history.items_mut().iter_mut().find(|i| i.id == lid)
                                {
                                    let step = if shift { 8.0 } else { 2.0 };
                                    it.primitive.pan_loupe_content(
                                        (dx as f32) * step,
                                        (dy as f32) * step,
                                        rect.w as f32,
                                        rect.h as f32,
                                    );
                                    self.redraw_all();
                                }
                            } else if let InteractionMode::Selected { monitor_idx, rect } =
                                self.mode
                                && (self.active_tool.is_none()
                                    || self.active_tool == Some(ActiveTool::Shape))
                            {
                                let mw = i32::try_from(self.surfaces[monitor_idx].cache.width_px)
                                    .unwrap_or(0);
                                let mh = i32::try_from(self.surfaces[monitor_idx].cache.height_px)
                                    .unwrap_or(0);
                                let max_x = mw - i32::try_from(rect.w).unwrap_or(0);
                                let max_y = mh - i32::try_from(rect.h).unwrap_or(0);
                                self.history_cursor = None;
                                self.mode = InteractionMode::Selected {
                                    monitor_idx,
                                    rect: PhysicalRect {
                                        x: (rect.x + dx).clamp(0, max_x.max(0)),
                                        y: (rect.y + dy).clamp(0, max_y.max(0)),
                                        w: rect.w,
                                        h: rect.h,
                                    },
                                };
                                self.invalidate_marker_ocr();
                                self.redraw_all();
                            }
                        }
                        KeyCode::Digit1
                        | KeyCode::Digit2
                        | KeyCode::Digit3
                        | KeyCode::Digit4
                        | KeyCode::Digit5
                        | KeyCode::Digit6
                            if !cmd && !shift && self.selected_monitor_and_rect().is_some() =>
                        {
                            let s_idx = match code {
                                KeyCode::Digit1 => 0,
                                KeyCode::Digit2 => 1,
                                KeyCode::Digit3 => 2,
                                KeyCode::Digit4 => 3,
                                KeyCode::Digit5 => 4,
                                _ => 5,
                            };
                            self.selection_shape =
                                SelectionShape::from_kind_index(s_idx, &self.custom_shape_text);
                            self.redraw_all();
                        }
                        KeyCode::KeyG if !cmd && self.selected_monitor_and_rect().is_some() => {
                            self.toggle_tool(ActiveTool::Shape);
                            self.redraw_all();
                        }
                        KeyCode::KeyV if !cmd && self.enabled_tools.has_annotation_plugins() => {
                            self.toggle_tool(ActiveTool::Select);
                            self.redraw_all();
                        }
                        KeyCode::KeyA if cmd => {
                            if self.active_tool == Some(ActiveTool::Select)
                                && !self.history.items().is_empty()
                                && self.selected_monitor_and_rect().is_some()
                            {
                                self.selected_ids =
                                    self.history.items().iter().map(|it| it.id).collect();
                                self.redraw_all();
                            } else {
                                let target_mon = self
                                    .selected_monitor_and_rect()
                                    .map_or(self.hovered_monitor, |(m, _)| m)
                                    .min(self.surfaces.len().saturating_sub(1));
                                if self.is_live_preview
                                    && let Err(err) = self.freeze_live_frame_now(None)
                                {
                                    self.release_instance_lock();
                                    self.outcome = Err(err);
                                    self.finish_session(event_loop);
                                    return;
                                }
                                if let Some(surf) = self.surfaces.get(target_mon) {
                                    let rect = PhysicalRect {
                                        x: 0,
                                        y: 0,
                                        w: surf.cache.width_px,
                                        h: surf.cache.height_px,
                                    };
                                    self.hovered_monitor = target_mon;
                                    self.history_cursor = None;
                                    self.locked_isolated_window = None;
                                    self.set_hovered_toolbar(None);
                                    self.mode = InteractionMode::Selected {
                                        monitor_idx: target_mon,
                                        rect,
                                    };
                                    self.sync_tool_scale(target_mon);
                                    self.on_selection_changed();
                                    self.redraw_all();
                                }
                            }
                        }
                        KeyCode::KeyA
                            if !cmd
                                && self.selected_monitor_and_rect().is_some()
                                && self.plugins.arrow.is_some() =>
                        {
                            self.toggle_tool(ActiveTool::Arrow);
                            self.redraw_all();
                        }
                        KeyCode::KeyB
                            if !cmd
                                && self.selected_monitor_and_rect().is_some()
                                && self.plugins.shape_annotate.is_some() =>
                        {
                            self.toggle_tool(ActiveTool::ShapeAnnotate);
                            self.redraw_all();
                        }
                        KeyCode::KeyT
                            if !cmd
                                && self.selected_monitor_and_rect().is_some()
                                && self.plugins.text.is_some() =>
                        {
                            self.toggle_tool(ActiveTool::Text);
                            self.redraw_all();
                        }
                        KeyCode::KeyK
                            if !cmd
                                && self.selected_monitor_and_rect().is_some()
                                && self.plugins.sticker.is_some() =>
                        {
                            self.toggle_tool(ActiveTool::Sticker);
                            self.redraw_all();
                        }
                        KeyCode::KeyE
                            if !cmd
                                && self.selected_monitor_and_rect().is_some()
                                && self.plugins.emoji.is_some() =>
                        {
                            self.toggle_tool(ActiveTool::Emoji);
                            self.redraw_all();
                        }
                        KeyCode::KeyM if !cmd && self.plugins.mosaic.is_some() => {
                            self.toggle_tool(ActiveTool::Mosaic);
                            self.redraw_all();
                        }
                        KeyCode::KeyH if cmd => {
                            self.open_history_and_finish(event_loop);
                        }
                        KeyCode::KeyH if !cmd && self.plugins.highlight.is_some() => {
                            self.toggle_tool(ActiveTool::Highlight);
                            self.redraw_all();
                        }
                        KeyCode::KeyD
                            if !cmd
                                && self.selected_monitor_and_rect().is_some()
                                && self.plugins.marker.is_some() =>
                        {
                            self.toggle_tool(ActiveTool::Marker);
                            self.redraw_all();
                        }
                        KeyCode::KeyN
                            if !cmd
                                && self.selected_monitor_and_rect().is_some()
                                && self.plugins.counter.is_some() =>
                        {
                            self.toggle_tool(ActiveTool::Counter);
                            self.redraw_all();
                        }
                        KeyCode::KeyW
                            if !cmd
                                && self.selected_monitor_and_rect().is_some()
                                && self.plugins.backdrop.is_some() =>
                        {
                            self.toggle_tool(ActiveTool::Backdrop);
                            self.redraw_all();
                        }
                        KeyCode::KeyF
                            if !cmd
                                && matches!(self.mode, InteractionMode::Hovering)
                                && self.is_live_preview =>
                        {
                            if let Err(err) = self.freeze_live_frame_now(None) {
                                self.release_instance_lock();
                                self.outcome = Err(err);
                                self.finish_session(event_loop);
                            } else {
                                self.redraw_all();
                            }
                        }
                        KeyCode::KeyF
                            if !cmd
                                && self.selected_monitor_and_rect().is_some()
                                && self.plugins.pixel_snap_enabled =>
                        {
                            self.apply_pixel_snap();
                            self.redraw_all();
                        }
                        KeyCode::KeyZ if !cmd && self.plugins.loupe.is_some() => {
                            self.toggle_tool(ActiveTool::Loupe);
                            self.redraw_all();
                        }
                        KeyCode::KeyO
                            if !cmd
                                && self.plugins.ocr_enabled
                                && self.selected_monitor_and_rect().is_some() =>
                        {
                            self.ocr_and_finish(event_loop);
                        }
                        KeyCode::KeyL
                            if !cmd
                                && self.plugins.scroll_enabled
                                && self.selected_monitor_and_rect().is_some() =>
                        {
                            self.scroll_and_finish(event_loop);
                        }
                        KeyCode::KeyP if !cmd && self.plugins.pin_enabled => {
                            self.pin_and_finish(event_loop);
                        }
                        KeyCode::KeyC if !cmd && matches!(self.mode, InteractionMode::Hovering) => {
                            self.copy_hovered_color_and_finish(event_loop);
                        }
                        KeyCode::KeyZ if cmd && shift => {
                            self.history.redo();
                            self.history.retain_existing(&mut self.selected_ids);
                            self.redraw_all();
                        }
                        KeyCode::KeyZ if cmd => {
                            self.history.undo();
                            self.history.retain_existing(&mut self.selected_ids);
                            self.redraw_all();
                        }
                        KeyCode::KeyC if cmd => {
                            self.export_and_finish(
                                event_loop,
                                false,
                                self.modifiers.alt_key() && self.plugins.optimize.is_some(),
                            );
                        }
                        KeyCode::KeyS if self.selected_monitor_and_rect().is_some() => {
                            self.export_and_finish(
                                event_loop,
                                true,
                                shift && self.plugins.optimize.is_some(),
                            );
                        }
                        _ => {}
                    }
                }
            }
            WindowEvent::CloseRequested => {
                self.cancel_and_exit(event_loop);
            }
            _ => {}
        }
    }
}

impl OverlayApp {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new_common(
        warm_mode: bool,
        lock: Option<SingleInstanceLock>,
        locale: Locale,
        source: InteractiveSessionSource,
        session: &RuntimeSessionConfig,
        output_path: Option<PathBuf>,
        monitors: Vec<MonitorSnapshot>,
        windows_z: Vec<WindowInfo>,
        primary_height_logical: f64,
    ) -> Self {
        let enabled_tools = EnabledToolbarTools::from_session(session);
        let external_names: Vec<String> = session
            .external_actions
            .iter()
            .map(|ext| ext.localized_name(locale).to_string())
            .collect();

        Self {
            warm_mode,
            is_live_preview: false,
            frame_locked_from_live: false,
            locked_isolated_window: None,
            last_live_windows_poll: Instant::now(),
            lock,
            locale,
            source,
            config_mtime: main_config_mtime(),
            last_config_poll: Instant::now(),
            session: session.clone(),
            enabled_tools,
            external_names,
            output_path,
            monitors,
            windows_z,
            primary_height_logical,
            surfaces: Vec::new(),
            window_to_mon: HashMap::new(),
            mode: InteractionMode::Hovering,
            hovered_monitor: 0,
            cursor_px_per_mon: Vec::new(),
            snapped_rect_per_mon: Vec::new(),
            snapped_app_per_mon: Vec::new(),
            snapped_window_id_per_mon: Vec::new(),
            selected_window_id: None,
            snap_detect_mode: SnapDetectMode::Window,
            ax_trusted: None,
            last_ax_cache: None,
            show_shortcut_hud: true,
            captured_cursor: None,
            show_captured_cursor: false,
            capture_history: load_capture_history(),
            history_cursor: None,
            active_tool: None,
            plugins: LoadedPlugins::load_for_session(session),
            arrow_color_idx: 0,
            arrow_width_idx: Some(1),
            shape_color_idx: 0,
            shape_width_idx: Some(1),
            marker_color_idx: 0,
            marker_width_idx: Some(1),
            counter_color_idx: 1,
            counter_size_idx: Some(1),
            text_color_idx: 5,
            text_size_idx: Some(1),
            sticker_color_idx: 0,
            emoji_size_idx: Some(1),
            emoji_picker: EmojiPickerState::default(),
            mosaic_block_idx: Some(1),
            highlight_outline_color_idx: 0,
            highlight_outline_width_idx: Some(1),
            loupe_zoom_idx: Some(1),
            loupe_border_idx: Some(1),
            aspect_preset: AspectRatioPreset::Freeform,
            aspect_menu_open: false,
            aspect_editing_w: false,
            aspect_editing_h: false,
            aspect_width_input: String::new(),
            aspect_height_input: String::new(),
            active_text_session: None,
            selection_shape: SelectionShape::Rect,
            custom_shape_text: "SNAP".to_string(),
            shape_text_preedit: String::new(),
            shape_text_editing: false,
            magnifier_zoom_idx: 1,
            space_held: false,
            drag_move_last_px: None,
            hovered_toolbar: None,
            tooltip_hover_since: None,
            tooltip_visible: false,
            dragging_highlight_slider: None,
            history: SceneHistory::new(),
            selected_ids: Vec::new(),
            select_drag: None,
            preview_prims: Vec::new(),
            modifiers: ModifiersState::default(),
            last_click_at: None,
            last_text_click: None,
            last_wheel_scale: None,
            #[cfg(target_os = "macos")]
            last_focus_retry: None,
            toolbar_layouts: Vec::new(),
            toolbar_keys: Vec::new(),
            marker_ocr_key: None,
            marker_ocr_rx: None,
            marker_ocr_pending: None,
            marker_ocr_generation: Arc::new(AtomicU64::new(0)),
            scratch: OverlayScratch::default(),
            dirty_mask: MonitorDirtyMask::all(),
            frame_perf: crate::perf::FramePerfAccumulator::new(),
            ax_perf: crate::perf::AxPerfAccumulator::new(),
            session_started_at: Instant::now(),
            outcome: Ok(InteractiveOutcome::Cancelled),
            finished: false,
        }
    }
}
