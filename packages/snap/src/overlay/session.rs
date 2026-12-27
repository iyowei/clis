use super::*;

impl OverlayApp {
    pub(super) fn current_modifiers(&self) -> Modifiers {
        Modifiers {
            shift: self.modifiers.shift_key(),
            cmd_or_ctrl: self.modifiers.super_key() || self.modifiers.control_key(),
            alt: self.modifiers.alt_key(),
        }
    }

    pub(super) fn selected_monitor_and_rect(&self) -> Option<(usize, PhysicalRect)> {
        match self.mode {
            InteractionMode::Selected { monitor_idx, rect }
            | InteractionMode::MovingSelection {
                monitor_idx,
                origin_rect: rect,
                ..
            }
            | InteractionMode::DrawingTool { monitor_idx, rect } => Some((monitor_idx, rect)),
            _ => None,
        }
    }

    pub(super) fn sync_tool_scale(&mut self, monitor_idx: usize) {
        if let Some(surf) = self.surfaces.get(monitor_idx) {
            let s = surf.meta.scale_factor as f32;
            if let Some(p) = self.plugins.arrow.as_mut() {
                p.scale = s;
            }
            if let Some(p) = self.plugins.shape_annotate.as_mut() {
                p.scale = s;
            }
            if let Some(p) = self.plugins.marker.as_mut() {
                p.scale = s;
            }
            if let Some(p) = self.plugins.counter.as_mut() {
                p.scale = s;
            }
            if let Some(p) = self.plugins.backdrop.as_mut() {
                p.scale = s;
            }
            if let Some(p) = self.plugins.text.as_mut() {
                p.scale = s;
            }
            if let Some(p) = self.plugins.sticker.as_mut() {
                p.scale = s;
            }
            if let Some(p) = self.plugins.emoji.as_mut() {
                p.scale = s;
            }
            if let Some(p) = self.plugins.mosaic.as_mut() {
                p.scale = s;
            }
            if let Some(p) = self.plugins.highlight.as_mut() {
                p.scale = s;
            }
            if let Some(p) = self.plugins.loupe.as_mut() {
                p.scale = s;
            }
        }
    }

    pub(super) fn poll_and_reload_config(&mut self, force: bool) {
        if !force && self.last_config_poll.elapsed() < Duration::from_millis(250) {
            return;
        }
        self.last_config_poll = Instant::now();
        let disk_mtime = main_config_mtime();
        if disk_mtime == self.config_mtime {
            return;
        }
        self.config_mtime = disk_mtime;
        let cfg = load_config();
        crate::telemetry::set_local_perf_enabled(cfg.record_perf_metrics);
        let next_locale = resolve_locale(self.source.lang_override);
        if next_locale != self.locale {
            self.locale = next_locale;
            TextEngine::preload_for_locale(next_locale);
        }
        let Ok(next_session) = RuntimeSessionConfig::resolve(
            &cfg,
            self.source.preset.as_deref(),
            self.source.plugins.as_deref(),
            self.source.no_plugins,
        ) else {
            return;
        };
        let mut next_plugins = LoadedPlugins::load_for_session(&next_session);
        if let (Some(old), Some(new)) = (self.plugins.arrow.as_ref(), next_plugins.arrow.as_mut()) {
            new.style = old.style;
            new.color = old.color;
            new.stroke_pt = old.stroke_pt;
            new.scale = old.scale;
        }
        if let (Some(old), Some(new)) = (
            self.plugins.shape_annotate.as_ref(),
            next_plugins.shape_annotate.as_mut(),
        ) {
            new.kind = old.kind;
            new.filled = old.filled;
            new.color = old.color;
            new.stroke_pt = old.stroke_pt;
            new.scale = old.scale;
        }
        if let (Some(old), Some(new)) = (self.plugins.marker.as_ref(), next_plugins.marker.as_mut())
        {
            new.color = old.color;
            new.width_pt = old.width_pt;
            new.scale = old.scale;
            new.text_snap = old.text_snap;
            new.style = old.style;
            new.set_text_lines(old.text_lines().to_vec());
        }
        if let (Some(old), Some(new)) =
            (self.plugins.counter.as_ref(), next_plugins.counter.as_mut())
        {
            new.next_number = old.next_number;
            new.color = old.color;
            new.size_pt = old.size_pt;
            new.scale = old.scale;
        }
        if let (Some(old), Some(new)) = (
            self.plugins.backdrop.as_ref(),
            next_plugins.backdrop.as_mut(),
        ) {
            *new = *old;
        }
        if let (Some(old), Some(new)) = (self.plugins.text.as_ref(), next_plugins.text.as_mut()) {
            new.color = old.color;
            new.font_pt = old.font_pt;
            new.scale = old.scale;
            new.style = old.style;
        }
        if let (Some(old), Some(new)) =
            (self.plugins.sticker.as_ref(), next_plugins.sticker.as_mut())
        {
            new.kind = old.kind;
            new.color = old.color;
            new.size_pt = old.size_pt;
            new.scale = old.scale;
            new.pointer_mode = old.pointer_mode;
        }
        if let (Some(old), Some(new)) = (self.plugins.emoji.as_ref(), next_plugins.emoji.as_mut()) {
            new.selected_emoji = old.selected_emoji.clone();
            new.size_pt = old.size_pt;
            new.scale = old.scale;
        }
        if let (Some(old), Some(new)) = (self.plugins.mosaic.as_ref(), next_plugins.mosaic.as_mut())
        {
            new.mode = old.mode;
            new.block_pt = old.block_pt;
            new.brush_radius_pt = old.brush_radius_pt;
            new.scale = old.scale;
        }
        if let (Some(old), Some(new)) = (
            self.plugins.highlight.as_ref(),
            next_plugins.highlight.as_mut(),
        ) {
            new.corner_radius_pt = old.corner_radius_pt;
            new.last_nonzero_radius_pt = old.last_nonzero_radius_pt;
            new.dim_alpha = old.dim_alpha;
            new.outline_color = old.outline_color;
            new.outline_width_pt = old.outline_width_pt;
            new.scale = old.scale;
            new.show_outline = next_session.highlight_outline;
        }
        if let (Some(old), Some(new)) = (self.plugins.loupe.as_ref(), next_plugins.loupe.as_mut()) {
            new.zoom = old.zoom;
            new.radius_pt = old.radius_pt;
            new.border_pt = old.border_pt;
            new.drag_mode = old.drag_mode;
            new.scale = old.scale;
        }

        self.enabled_tools = EnabledToolbarTools::from_session(&next_session);
        self.external_names = next_session
            .external_actions
            .iter()
            .map(|ext| ext.localized_name(self.locale).to_string())
            .collect();
        self.session = next_session;
        self.plugins = next_plugins;
        if self.plugins.marker.is_none() {
            self.invalidate_marker_ocr();
        }
        if let Some(active) = self.active_tool {
            let still_ok = match active {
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
                ActiveTool::Select | ActiveTool::Shape => true,
            };
            if !still_ok {
                self.deactivate_tool();
            }
        }
        self.toolbar_keys.fill(None);
        self.request_redraw_all();
    }

    pub(super) fn set_hovered_toolbar(&mut self, next: Option<ToolbarHit>) {
        if next != self.hovered_toolbar {
            self.hovered_toolbar = next;
            self.tooltip_visible = false;
            self.tooltip_hover_since = next
                .filter(|h| {
                    !matches!(
                        h,
                        ToolbarHit::PanelBackground
                            | ToolbarHit::HoverSettings
                            | ToolbarHit::ArrowColor(_)
                    )
                })
                .map(|h| (h, Instant::now()));
        }
    }

    pub(super) fn request_redraw_all(&mut self) {
        for i in 0..self.surfaces.len() {
            self.update_cursor_icon(i);
            self.surfaces[i].window.request_redraw();
        }
    }

    pub(super) fn captured_cursor_on_monitor(&self, mon_idx: usize) -> Option<PhysicalPx> {
        if self.show_captured_cursor {
            self.captured_cursor
                .and_then(|(m, px)| (m == mon_idx).then_some(px))
        } else {
            None
        }
    }

    pub(super) fn captured_cursor_for_selection(
        &self,
        mon_idx: usize,
        sel: PhysicalRect,
    ) -> Option<CanvasLocalPt> {
        self.captured_cursor_on_monitor(mon_idx)
            .filter(|&px| sel.contains(px))
            .map(|px| sel.to_canvas_local(px))
    }

    pub(super) fn record_selection_history(&self, mon_idx: usize, sel: PhysicalRect) {
        let shape_text = match &self.selection_shape {
            SelectionShape::Text(t) => t.clone(),
            _ => String::new(),
        };
        record_capture_history(CaptureHistoryEntry {
            monitor_idx: mon_idx,
            x: sel.x,
            y: sel.y,
            w: sel.w,
            h: sel.h,
            shape_kind: self.selection_shape.kind_index(),
            shape_text,
        });
    }

    pub(super) fn apply_history_entry(&mut self, entry_idx: usize) -> bool {
        let Some(entry) = self.capture_history.get(entry_idx).cloned() else {
            return false;
        };
        if self.surfaces.is_empty() {
            return false;
        }
        let mon_idx = entry.monitor_idx.min(self.surfaces.len() - 1);
        let mw = self.surfaces[mon_idx].cache.width_px;
        let mh = self.surfaces[mon_idx].cache.height_px;
        let rect = PhysicalRect {
            x: entry.x,
            y: entry.y,
            w: entry.w,
            h: entry.h,
        }
        .clamp_to_bounds(mw, mh);
        if rect.w < 6 || rect.h < 6 {
            return false;
        }

        if !entry.shape_text.is_empty() {
            self.custom_shape_text = entry.shape_text.clone();
        }
        self.selection_shape =
            SelectionShape::from_kind_index(entry.shape_kind, &self.custom_shape_text);
        self.set_hovered_toolbar(None);
        self.deactivate_tool();
        self.locked_isolated_window = None;
        self.history = SceneHistory::new();
        self.selected_ids.clear();
        self.select_drag = None;
        self.hovered_monitor = mon_idx;
        self.history_cursor = Some(entry_idx);
        self.mode = InteractionMode::Selected {
            monitor_idx: mon_idx,
            rect,
        };
        self.sync_tool_scale(mon_idx);
        self.on_selection_changed();
        true
    }

    pub(super) fn nudge_cursor_by_1px(&mut self, idx: usize, dx: i32, dy: i32) {
        let Some(surf) = self.surfaces.get(idx) else {
            return;
        };
        let mw = i32::try_from(surf.cache.width_px).unwrap_or(1);
        let mh = i32::try_from(surf.cache.height_px).unwrap_or(1);
        let cur = self.cursor_px_per_mon[idx].unwrap_or(PhysicalPx {
            x: mw / 2,
            y: mh / 2,
        });
        let next = PhysicalPx {
            x: (cur.x + dx).clamp(0, mw.saturating_sub(1)),
            y: (cur.y + dy).clamp(0, mh.saturating_sub(1)),
        };
        let _ = surf
            .window
            .set_cursor_position(winit::dpi::PhysicalPosition::new(
                f64::from(next.x),
                f64::from(next.y),
            ));
        self.handle_pointer_move(idx, next);
        self.redraw_all();
    }

    pub(super) fn update_hover(&mut self, monitor_idx: usize, pos_px: PhysicalPx) {
        self.hovered_monitor = monitor_idx;
        self.cursor_px_per_mon[monitor_idx] = Some(pos_px);
        self.snapped_rect_per_mon.fill(None);
        self.snapped_app_per_mon.fill(None);
        self.snapped_window_id_per_mon.fill(None);

        let detect_mode = self.snap_detect_mode;
        let ax_trusted = if detect_mode == SnapDetectMode::Element {
            self.ensure_ax_trusted()
        } else {
            false
        };
        let cached_ax = self.last_ax_cache.as_ref().and_then(|entry| {
            let dx = (entry.pos_px.x - pos_px.x).abs();
            let dy = (entry.pos_px.y - pos_px.y).abs();
            (entry.monitor_idx == monitor_idx
                && ((dx < 2 && dy < 2)
                    || (entry.ts.elapsed() < Duration::from_millis(12) && dx < 6 && dy < 6)))
                .then(|| (entry.win_id, entry.hit.clone(), entry.snap_wid))
        });

        let mut fresh_ax_cache: Option<AxSnapCacheEntry> = None;
        let mut ax_sample: Option<(u64, bool)> = None;
        let Some((hover_btn, win_snap, snap_wid)) = self.surfaces.get(monitor_idx).map(|surf| {
            let hover_btn = compute_hover_settings_rect(
                self.locale,
                surf.cache.width_px,
                surf.cache.height_px,
                surf.meta.scale_factor,
                surf.meta.physical_corner_radius_pt as f32,
                self.session.show_hover_settings_hint,
            )
            .is_some_and(|r| r.contains(pos_px));
            let mut snap_wid = None;
            let win_snap = if hover_btn {
                None
            } else {
                let logical = surf.meta.local_px_to_logical(pos_px);
                hit_test_window(logical, &self.windows_z).and_then(|win| {
                    if detect_mode == SnapDetectMode::Element && ax_trusted && win.pid != 0 {
                        if let Some((cached_wid, cached_res, cached_snap_wid)) = &cached_ax
                            && *cached_wid == win.id
                        {
                            snap_wid = *cached_snap_wid;
                            return cached_res.clone();
                        }
                        let ax_started = Instant::now();
                        let el_hit = pal::ui_element_at_logical_pt(win.pid, logical, win.rect)
                            .and_then(|(el_rect, role_opt)| {
                                surf.meta
                                    .logical_rect_to_local_px_clamped(el_rect)
                                    .map(|r| {
                                        let label = match role_opt {
                                            Some(role) => format!("{} · {role}", win.app_name),
                                            None => win.app_name.clone(),
                                        };
                                        (r, label)
                                    })
                            });
                        let ax_us =
                            u64::try_from(ax_started.elapsed().as_micros()).unwrap_or(u64::MAX);
                        let is_whole = el_hit.is_none();
                        ax_sample = Some((ax_us, !is_whole));
                        let fallback = el_hit.or_else(|| {
                            surf.meta
                                .logical_rect_to_local_px_clamped(win.rect)
                                .map(|r| (r, win.app_name.clone()))
                        });
                        if is_whole && fallback.is_some() {
                            snap_wid = Some(win.id);
                        }
                        fresh_ax_cache = Some(AxSnapCacheEntry {
                            ts: Instant::now(),
                            pos_px,
                            monitor_idx,
                            win_id: win.id,
                            hit: fallback.clone(),
                            snap_wid,
                        });
                        fallback
                    } else {
                        snap_wid = Some(win.id);
                        surf.meta
                            .logical_rect_to_local_px_clamped(win.rect)
                            .map(|r| (r, win.app_name.clone()))
                    }
                })
            };
            (hover_btn, win_snap, snap_wid)
        }) else {
            return;
        };
        if let Some((ax_us, ax_hit)) = ax_sample {
            self.ax_perf.record(ax_us, ax_hit);
        }
        if let Some(next_ax) = fresh_ax_cache {
            self.last_ax_cache = Some(next_ax);
        }
        self.set_hovered_toolbar(if hover_btn {
            Some(ToolbarHit::HoverSettings)
        } else {
            None
        });
        if let Some((r, app_name)) = win_snap {
            self.snapped_rect_per_mon[monitor_idx] = Some(r);
            self.snapped_app_per_mon[monitor_idx] = Some(app_name);
            self.snapped_window_id_per_mon[monitor_idx] = snap_wid;
        }
    }

    pub(super) fn has_active_preedit(&self) -> bool {
        self.active_text_session
            .as_ref()
            .is_some_and(|ts| !ts.preedit.is_empty())
            || !self.shape_text_preedit.is_empty()
            || !self.emoji_picker.search_preedit.is_empty()
    }

    pub(super) fn sync_ime_state(&mut self) {
        let want_ime = self.active_text_session.is_some()
            || self.shape_text_editing
            || (self.emoji_picker.open && self.emoji_picker.search_focused);
        let selected_rect = self.selected_monitor_and_rect();
        let focus_mon = selected_rect.map_or(self.hovered_monitor, |(m, _)| m);
        let text_font_px_opt = self.plugins.text.as_ref().map(|p| p.font_px());
        let text_bold = self
            .plugins
            .text
            .as_ref()
            .is_none_or(|p| p.style == TextStyle::Badge);
        let active_ts = self.active_text_session.as_ref();
        let shape_editing = self.shape_text_editing;
        let search_focused = self.emoji_picker.search_focused;
        let toolbar_layouts = &self.toolbar_layouts;

        for (i, surf) in self.surfaces.iter_mut().enumerate() {
            let enable = want_ime && i == focus_mon;
            if surf.ime_allowed != enable {
                surf.window.set_ime_allowed(enable);
                surf.ime_allowed = enable;
            }
            if surf.ime_level_lowered != want_ime {
                surf.ime_level_lowered = want_ime;
                #[cfg(target_os = "macos")]
                pal::macos::set_macos_overlay_ime_mode(&surf.window, want_ime, enable);
            }
            if enable {
                let s = surf.meta.scale_factor.clamp(1.0, 3.0);
                let max_lx = (f64::from(surf.cache.width_px) / s - 24.0).max(4.0);
                let max_ly = (f64::from(surf.cache.height_px) / s - 24.0).max(4.0);
                let mut cursor_area: Option<(LogicalPosition<f64>, LogicalSize<f64>)> = None;
                if let Some(ts) = active_ts
                    && let Some((_, rect)) = selected_rect
                {
                    let font_px = text_font_px_opt.unwrap_or(24.0 * (s as f32));
                    let (cx_off, cy_off) =
                        text_cursor_visual_offset_styled(&ts.text, ts.cursor, font_px, text_bold);
                    let lx =
                        ((f64::from(rect.x) + f64::from(ts.pos.x + cx_off)) / s).clamp(4.0, max_lx);
                    let ly =
                        ((f64::from(rect.y) + f64::from(ts.pos.y + cy_off)) / s).clamp(4.0, max_ly);
                    cursor_area = Some((
                        LogicalPosition::new(lx, ly),
                        LogicalSize::new(2.0, (f64::from(font_px) / s).max(16.0)),
                    ));
                } else if shape_editing
                    && let Some(b) = toolbar_layouts[i]
                        .boxes
                        .iter()
                        .find(|h| h.hit == ToolbarHit::ShapeTextBox)
                {
                    cursor_area = Some((
                        LogicalPosition::new(
                            (f64::from(b.rect.x) / s).clamp(4.0, max_lx),
                            (f64::from(b.rect.y) / s).clamp(4.0, max_ly),
                        ),
                        LogicalSize::new(f64::from(b.rect.w) / s, f64::from(b.rect.h) / s),
                    ));
                } else if search_focused
                    && let Some(ep) = &toolbar_layouts[i].emoji_picker
                    && let Some(sr) = ep.search_rect
                {
                    cursor_area = Some((
                        LogicalPosition::new(
                            (f64::from(sr.x) / s).clamp(4.0, max_lx),
                            (f64::from(sr.y) / s).clamp(4.0, max_ly),
                        ),
                        LogicalSize::new(f64::from(sr.w) / s, f64::from(sr.h) / s),
                    ));
                }
                if let Some((pos, sz)) = cursor_area {
                    surf.window.set_ime_cursor_area(pos, sz);
                }
            }
        }
    }

    pub(super) fn update_cursor_icon(&mut self, idx: usize) {
        let Some(scale_f64) = self.surfaces.get(idx).map(|s| s.meta.scale_factor) else {
            return;
        };
        let scale = scale_f64 as f32;
        let icon = match self.mode {
            InteractionMode::Hovering => {
                if self.hovered_toolbar == Some(ToolbarHit::HoverSettings)
                    && idx == self.hovered_monitor
                {
                    CursorIcon::Pointer
                } else {
                    CursorIcon::Crosshair
                }
            }
            InteractionMode::MovingSelection { .. } => CursorIcon::Grabbing,
            InteractionMode::ResizingSelection { handle, .. } => cursor_for_handle(handle),
            InteractionMode::DrawingTool { .. } => {
                if let Some(pos) = self.cursor_px_per_mon[idx]
                    && let Some(hit) = self.toolbar_layouts[idx].hit_test(pos)
                {
                    match hit {
                        ToolbarHit::ShapeTextBox
                        | ToolbarHit::EmojiSearchBox
                        | ToolbarHit::AspectWidthField
                        | ToolbarHit::AspectHeightField => CursorIcon::Text,
                        ToolbarHit::PanelBackground => CursorIcon::Default,
                        _ => CursorIcon::Pointer,
                    }
                } else if self.active_tool == Some(ActiveTool::Marker)
                    && self
                        .plugins
                        .marker
                        .as_ref()
                        .is_some_and(|m| m.text_snap && !self.modifiers.alt_key())
                {
                    if self.preview_prims.is_empty() {
                        CursorIcon::Default
                    } else {
                        CursorIcon::Text
                    }
                } else {
                    CursorIcon::Crosshair
                }
            }
            InteractionMode::Selected { monitor_idx, rect } if monitor_idx == idx => {
                if let Some(pos) = self.cursor_px_per_mon[idx] {
                    if let Some(hit) = self.toolbar_layouts[idx].hit_test(pos) {
                        match hit {
                            ToolbarHit::ShapeTextBox
                            | ToolbarHit::EmojiSearchBox
                            | ToolbarHit::AspectWidthField
                            | ToolbarHit::AspectHeightField => CursorIcon::Text,
                            ToolbarHit::PanelBackground => CursorIcon::Default,
                            _ => CursorIcon::Pointer,
                        }
                    } else if let Some(drag) = &self.select_drag {
                        match drag {
                            SelectDragMode::Marquee { .. } => CursorIcon::Crosshair,
                            SelectDragMode::ResizeAnnotation { handle, .. } => {
                                cursor_for_handle(*handle)
                            }
                            _ => CursorIcon::Grabbing,
                        }
                    } else {
                        let local = rect.to_canvas_local(pos);
                        if let Some((_, handle, _)) =
                            self.find_annotation_resize_handle_at(local, 13.0 * scale)
                        {
                            cursor_for_handle(handle)
                        } else if self.find_arrow_handle_at(local, 13.0 * scale).is_some()
                            || self
                                .find_sticker_pointer_handle_at(local, 13.0 * scale)
                                .is_some()
                        {
                            CursorIcon::Pointer
                        } else if (self.active_tool.is_none()
                            || matches!(
                                self.active_tool,
                                Some(ActiveTool::Shape | ActiveTool::Aspect)
                            ))
                            && let Some(kind) = hit_test_selection_handle(rect, pos, scale_f64)
                        {
                            cursor_for_handle(kind)
                        } else if rect.contains(pos) {
                            match self.active_tool {
                                Some(ActiveTool::Select) | None => {
                                    if self.active_tool.is_none()
                                        || self
                                            .hit_test_interactive_annotation(local, 8.0 * scale)
                                            .is_some()
                                    {
                                        CursorIcon::Grab
                                    } else {
                                        CursorIcon::Crosshair
                                    }
                                }
                                Some(
                                    ActiveTool::Shape | ActiveTool::Backdrop | ActiveTool::Aspect,
                                ) => CursorIcon::Grab,
                                Some(ActiveTool::Text) => {
                                    if self.active_text_session.is_some() {
                                        if self.hit_test_active_text(local, 8.0 * scale) {
                                            CursorIcon::Text
                                        } else if self
                                            .hit_test_interactive_annotation(local, 8.0 * scale)
                                            .is_some()
                                        {
                                            CursorIcon::Grab
                                        } else {
                                            CursorIcon::Text
                                        }
                                    } else if self
                                        .hit_test_interactive_annotation(local, 8.0 * scale)
                                        .is_some()
                                    {
                                        CursorIcon::Grab
                                    } else {
                                        CursorIcon::Text
                                    }
                                }
                                Some(ActiveTool::Marker) => {
                                    if self
                                        .hit_test_interactive_annotation(local, 8.0 * scale)
                                        .is_some()
                                    {
                                        CursorIcon::Grab
                                    } else if self.hovered_marker_line_for_monitor(idx).is_some() {
                                        CursorIcon::Text
                                    } else if self
                                        .plugins
                                        .marker
                                        .as_ref()
                                        .is_some_and(|m| m.text_snap && !self.modifiers.alt_key())
                                    {
                                        CursorIcon::Default
                                    } else {
                                        CursorIcon::Crosshair
                                    }
                                }
                                Some(_) => {
                                    if self
                                        .hit_test_interactive_annotation(local, 8.0 * scale)
                                        .is_some()
                                    {
                                        CursorIcon::Grab
                                    } else {
                                        CursorIcon::Crosshair
                                    }
                                }
                            }
                        } else {
                            CursorIcon::Crosshair
                        }
                    }
                } else {
                    CursorIcon::Crosshair
                }
            }
            _ => CursorIcon::Crosshair,
        };
        if let Some(surf) = self.surfaces.get_mut(idx)
            && surf.last_cursor != icon
        {
            surf.window.set_cursor(icon);
            surf.last_cursor = icon;
        }
    }

    pub(super) fn redraw_dirty_monitors(&mut self) {
        for i in 0..self.surfaces.len() {
            if self.dirty_mask.take_dirty(i) {
                self.redraw_monitor(i);
                self.update_cursor_icon(i);
            }
        }
        self.sync_ime_state();
    }

    pub(super) fn redraw_active_monitor(&mut self, idx: usize) {
        self.dirty_mask.mark_active(idx);
        self.redraw_dirty_monitors();
    }

    pub(super) fn redraw_all(&mut self) {
        self.dirty_mask.mark_all();
        self.redraw_dirty_monitors();
    }

    pub(super) fn redraw_monitor(&mut self, idx: usize) {
        let Some((mw, mh, scale_factor, display_corner_radius_pt, safe_area_top_pt)) =
            self.surfaces.get(idx).map(|s| {
                (
                    s.cache.width_px,
                    s.cache.height_px,
                    s.meta.scale_factor,
                    s.meta.physical_corner_radius_pt as f32,
                    s.meta.safe_area_top_pt as f32,
                )
            })
        else {
            return;
        };

        let is_hovering = matches!(self.mode, InteractionMode::Hovering);
        let selection = match self.mode {
            InteractionMode::DraggingSelection {
                monitor_idx,
                start_px,
                cur_px,
            } if monitor_idx == idx => {
                Some(PhysicalRect::from_two_points(start_px, cur_px).clamp_to_bounds(mw, mh))
            }
            InteractionMode::Selected { monitor_idx, rect }
            | InteractionMode::MovingSelection {
                monitor_idx,
                origin_rect: rect,
                ..
            }
            | InteractionMode::ResizingSelection {
                monitor_idx,
                origin_rect: rect,
                ..
            }
            | InteractionMode::DrawingTool { monitor_idx, rect }
                if monitor_idx == idx =>
            {
                Some(rect)
            }
            _ => None,
        };

        let show_crosshair =
            self.plugins.crosshair.is_some() && is_hovering && idx == self.hovered_monitor;
        let (show_magnifier, magnifier_focus) = match self.mode {
            InteractionMode::Hovering => (idx == self.hovered_monitor, None),
            InteractionMode::DraggingSelection {
                monitor_idx,
                cur_px,
                ..
            } if monitor_idx == idx => (true, Some(cur_px)),
            InteractionMode::ResizingSelection {
                monitor_idx,
                origin_rect,
                handle,
                ..
            } if monitor_idx == idx => (
                true,
                Some(handle_edge_focus_px(
                    origin_rect,
                    handle,
                    self.cursor_px_per_mon[idx],
                )),
            ),
            InteractionMode::Selected { monitor_idx, rect }
                if monitor_idx == idx
                    && self.select_drag.is_none()
                    && (self.active_tool.is_none()
                        || matches!(
                            self.active_tool,
                            Some(ActiveTool::Shape | ActiveTool::Aspect)
                        )) =>
            {
                if let Some(c) = self.cursor_px_per_mon[idx]
                    && self.toolbar_layouts[idx].hit_test(c).is_none()
                    && let Some(kind) = hit_test_selection_handle(rect, c, scale_factor)
                {
                    (true, Some(handle_edge_focus_px(rect, kind, Some(c))))
                } else {
                    (false, None)
                }
            }
            _ => (false, None),
        };

        let toolbar_mode_matches = matches!(
            self.mode,
            InteractionMode::Selected { monitor_idx, .. }
                | InteractionMode::DrawingTool { monitor_idx, .. }
                if monitor_idx == idx
        );
        if toolbar_mode_matches && let Some(sel) = selection {
            let hl_outline_on = self
                .plugins
                .highlight
                .as_ref()
                .is_some_and(|h| h.show_outline);
            let key = (
                sel,
                self.active_tool,
                self.enabled_tools,
                self.emoji_picker.open,
                self.emoji_picker.group_idx,
                self.emoji_picker.scroll_row,
                self.emoji_picker.search_query.clone(),
                self.emoji_picker.anchor_rect,
                self.aspect_menu_open,
                hl_outline_on,
            );
            if self.toolbar_keys[idx].as_ref() != Some(&key) {
                self.toolbar_layouts[idx] = ToolbarLayout::compute_with_extras(
                    sel,
                    mw,
                    mh,
                    scale_factor,
                    self.active_tool,
                    self.enabled_tools,
                    self.locale,
                    EmojiPickerLayoutParams {
                        open: self.emoji_picker.open,
                        group_idx: self.emoji_picker.group_idx,
                        scroll_row: self.emoji_picker.scroll_row,
                        query: &self.emoji_picker.search_query,
                        anchor_rect: self.emoji_picker.anchor_rect,
                    },
                    AspectBarParams {
                        menu_open: self.aspect_menu_open,
                    },
                    hl_outline_on,
                );
                self.toolbar_keys[idx] = Some(key);
            }
            let show_variant_bar = matches!(
                self.mode,
                InteractionMode::Selected { monitor_idx, .. } if monitor_idx == idx
            ) && self.selected_ids.len() == 1
                && self.select_drag.is_none()
                && self.active_text_session.is_none()
                && !self.emoji_picker.open
                && !self.aspect_menu_open;
            self.toolbar_layouts[idx].variant_bar = if show_variant_bar
                && let Some(item) = self
                    .history
                    .items()
                    .iter()
                    .find(|i| i.id == self.selected_ids[0])
            {
                let avoid: Vec<PhysicalRect> = [
                    self.toolbar_layouts[idx].main_rect,
                    self.toolbar_layouts[idx].sub_rect,
                    self.toolbar_layouts[idx].aspect_bar_rect,
                    self.toolbar_layouts[idx].aspect_menu_rect,
                ]
                .into_iter()
                .flatten()
                .collect();
                let loupe_mode = self
                    .plugins
                    .loupe
                    .as_ref()
                    .map_or(LoupeDragMode::Lens, |l| l.drag_mode);
                compute_element_variant_bar(
                    &item.primitive,
                    sel,
                    mw,
                    mh,
                    scale_factor,
                    loupe_mode,
                    &avoid,
                )
            } else {
                None
            };
        } else if self.toolbar_keys[idx].is_some() {
            self.toolbar_layouts[idx] = ToolbarLayout::default();
            self.toolbar_keys[idx] = None;
        }

        let hovered_for_mon = if is_hovering && idx == self.hovered_monitor {
            self.hovered_toolbar
                .filter(|h| matches!(h, ToolbarHit::HoverSettings))
        } else if toolbar_mode_matches {
            self.hovered_toolbar
        } else {
            None
        };

        let marquee_local = match &self.select_drag {
            Some(SelectDragMode::Marquee {
                start_local,
                cur_local,
            }) => Some(CanvasBounds::from_two_pts(*start_local, *cur_local)),
            _ => None,
        };

        let history_indicator = self.history_cursor.and_then(|i| {
            let total = self.capture_history.len();
            (total > 0 && i < total).then_some((i + 1, total))
        });

        let active_text_edit = self.active_text_session.as_ref().and_then(|ts| {
            self.plugins
                .text
                .as_ref()
                .map(|tp| (ts.pos, ts.text.as_str(), tp.color, tp.font_px(), ts.cursor))
        });
        let active_text_preedit = self
            .active_text_session
            .as_ref()
            .map(|ts| ts.preedit.as_str());
        let editing_text_item_id = self.active_text_session.as_ref().and_then(|ts| ts.item_id);

        let state = OverlayRenderState {
            locale: self.locale,
            is_live_preview: self.is_live_preview,
            is_hovering,
            show_crosshair,
            show_magnifier,
            magnifier_focus,
            magnifier_zoom_idx: self.magnifier_zoom_idx,
            show_tooltip: self.tooltip_visible,
            show_hover_settings_hint: self.session.show_hover_settings_hint,
            show_shortcut_hud: is_hovering && self.show_shortcut_hud,
            snap_detect_mode: self.snap_detect_mode,
            ax_trusted: self.ax_trusted.unwrap_or(false),
            captured_cursor_px: self.captured_cursor_on_monitor(idx),
            history_indicator,
            snapped_window: if is_hovering && idx == self.hovered_monitor {
                self.snapped_rect_per_mon[idx]
            } else {
                None
            },
            snapped_app_name: if is_hovering && idx == self.hovered_monitor {
                self.snapped_app_per_mon[idx].as_deref()
            } else {
                None
            },
            selection,
            selection_shape: &self.selection_shape,
            shape_text_editing: self.shape_text_editing,
            cursor_px: self.cursor_px_per_mon[idx],
            scale: scale_factor,
            display_corner_radius_pt,
            safe_area_top_pt,
            items: self.history.items(),
            selected_ids: &self.selected_ids,
            marquee_local,
            preview: &self.preview_prims,
            active_tool: self.active_tool,
            can_undo: self.history.can_undo(),
            can_redo: self.history.can_redo(),
            arrow_style: self
                .plugins
                .arrow
                .as_ref()
                .map_or(ArrowStyle::Single, |p| p.style),
            arrow_color_idx: self.arrow_color_idx,
            arrow_width_idx: self.arrow_width_idx,
            arrow_stroke_pt: self
                .plugins
                .arrow
                .as_ref()
                .map_or(ARROW_WIDTHS[1], |p| p.stroke_pt),
            shape_kind_box: self
                .plugins
                .shape_annotate
                .as_ref()
                .map_or(AnnotateShapeKind::Rect, |p| p.kind),
            shape_color_idx: self.shape_color_idx,
            shape_width_idx: self.shape_width_idx,
            shape_stroke_pt: self
                .plugins
                .shape_annotate
                .as_ref()
                .map_or(ARROW_WIDTHS[1], |p| p.stroke_pt),
            text_color_idx: self.text_color_idx,
            text_size_idx: self.text_size_idx,
            text_font_pt: self
                .plugins
                .text
                .as_ref()
                .map_or(TEXT_FONT_SIZES[1], |p| p.font_pt),
            text_style: self
                .plugins
                .text
                .as_ref()
                .map_or(TextStyle::Badge, |p| p.style),
            active_text_edit,
            active_text_preedit,
            editing_text_item_id,
            sticker_kind: self
                .plugins
                .sticker
                .as_ref()
                .map_or(StickerKind::Exclamation, |p| p.kind),
            sticker_color_idx: self.sticker_color_idx,
            sticker_pointer_mode: self.plugins.sticker.as_ref().is_none_or(|p| p.pointer_mode),
            emoji_selected: self
                .plugins
                .emoji
                .as_ref()
                .map_or("🔥", |p| p.selected_emoji.as_str()),
            emoji_size_idx: self.emoji_size_idx,
            emoji_size_pt: self
                .plugins
                .emoji
                .as_ref()
                .map_or(EMOJI_SIZES[1], |p| p.size_pt),
            emoji_search_query: self.emoji_picker.search_query.as_str(),
            emoji_search_preedit: self.emoji_picker.search_preedit.as_str(),
            emoji_search_focused: self.emoji_picker.search_focused,
            emoji_picker_open: self.emoji_picker.open,
            mosaic_mode: self
                .plugins
                .mosaic
                .as_ref()
                .map_or(MosaicMode::Rect, |p| p.mode),
            mosaic_block_idx: self.mosaic_block_idx,
            mosaic_block_pt: self
                .plugins
                .mosaic
                .as_ref()
                .map_or(MOSAIC_BLOCK_SIZES[1], |p| p.block_pt),
            mosaic_brush_radius_pt: self
                .plugins
                .mosaic
                .as_ref()
                .map_or(MOSAIC_BRUSH_RADII[1], |p| p.brush_radius_pt),
            highlight_rounded: self
                .plugins
                .highlight
                .as_ref()
                .is_none_or(|p| p.is_rounded()),
            highlight_corner_radius_pt: self
                .plugins
                .highlight
                .as_ref()
                .map_or(8.0, |p| p.corner_radius_pt),
            highlight_outline: self
                .plugins
                .highlight
                .as_ref()
                .is_some_and(|p| p.show_outline),
            highlight_outline_color_idx: self.highlight_outline_color_idx,
            highlight_outline_width_idx: self.highlight_outline_width_idx,
            highlight_outline_width_pt: self
                .plugins
                .highlight
                .as_ref()
                .map_or(HIGHLIGHT_OUTLINE_WIDTHS[1], |p| p.outline_width_pt),
            highlight_dim_alpha: self
                .plugins
                .highlight
                .as_ref()
                .map_or(HIGHLIGHT_DIM_PRESETS[1], |p| p.dim_alpha),
            loupe_drag_mode: self
                .plugins
                .loupe
                .as_ref()
                .map_or(LoupeDragMode::Lens, |p| p.drag_mode),
            loupe_zoom_idx: self.loupe_zoom_idx,
            loupe_zoom: self
                .plugins
                .loupe
                .as_ref()
                .map_or(LOUPE_ZOOMS[1], |p| p.zoom),
            loupe_radius_pt: self
                .plugins
                .loupe
                .as_ref()
                .map_or(DEFAULT_LOUPE_RADIUS_PT, |p| p.radius_pt),
            loupe_border_idx: self.loupe_border_idx,
            loupe_border_pt: self
                .plugins
                .loupe
                .as_ref()
                .map_or(LOUPE_BORDER_WIDTHS[1], |p| p.border_pt),
            shape_filled: self
                .plugins
                .shape_annotate
                .as_ref()
                .is_some_and(|p| p.filled),
            marker_style: self
                .plugins
                .marker
                .as_ref()
                .map_or(MarkerStyle::Highlight, |p| p.style),
            marker_color_idx: self.marker_color_idx,
            marker_width_idx: self.marker_width_idx,
            marker_width_pt: self
                .plugins
                .marker
                .as_ref()
                .map_or(MARKER_WIDTHS[1], |p| p.width_pt),
            marker_text_snap: self.plugins.marker.as_ref().is_none_or(|p| p.text_snap),
            marker_hover_line: self.hovered_marker_line_for_monitor(idx),
            counter_next_number: self.plugins.counter.as_ref().map_or(1, |p| p.next_number),
            counter_color_idx: self.counter_color_idx,
            counter_size_idx: self.counter_size_idx,
            backdrop_style: self
                .plugins
                .backdrop
                .map_or(BackdropStyle::None, |b| b.style),
            backdrop_padding_pt: self.plugins.backdrop.map_or(36.0, |b| b.padding_pt),
            backdrop_corner_radius_pt: self.plugins.backdrop.map_or(14.0, |b| b.corner_radius_pt),
            aspect_preset: self.aspect_preset,
            aspect_menu_open: self.aspect_menu_open,
            aspect_editing_w: self.aspect_editing_w,
            aspect_editing_h: self.aspect_editing_h,
            aspect_width_input: &self.aspect_width_input,
            aspect_height_input: &self.aspect_height_input,
            external_names: &self.external_names,
            hovered_toolbar: hovered_for_mon,
            toolbar: &self.toolbar_layouts[idx],
        };

        let cur_mode_tag: u8 = match self.mode {
            InteractionMode::Hovering => 0,
            InteractionMode::DraggingSelection { .. }
            | InteractionMode::MovingSelection { .. }
            | InteractionMode::ResizingSelection { .. } => 1,
            InteractionMode::Selected { .. } | InteractionMode::DrawingTool { .. } => 2,
        };
        let s = scale_factor.clamp(1.0, 3.0) as f32;
        let cur_bounds = selection.map(|sel| {
            let mut u = pad_dirty_rect(sel, (96.0 * s).ceil() as i32, mw, mh);
            let tb_pad_x = (220.0 * s).ceil() as i32;
            let tb_pad_y = (72.0 * s).ceil() as i32;
            let pop_pad = (48.0 * s).ceil() as i32;
            if let Some(r) = state.toolbar.main_rect {
                u = union_dirty_rects(
                    Some(u),
                    Some(pad_dirty_rect_xy(r, tb_pad_x, tb_pad_y, mw, mh)),
                )
                .unwrap_or(u);
            }
            if let Some(r) = state.toolbar.sub_rect {
                u = union_dirty_rects(
                    Some(u),
                    Some(pad_dirty_rect_xy(r, tb_pad_x, tb_pad_y, mw, mh)),
                )
                .unwrap_or(u);
            }
            if let Some(ep) = &state.toolbar.emoji_picker
                && let Some(r) = ep.popover_rect
            {
                u = union_dirty_rects(Some(u), Some(pad_dirty_rect(r, pop_pad, mw, mh)))
                    .unwrap_or(u);
            }
            if let Some(r) = state.toolbar.aspect_bar_rect {
                u = union_dirty_rects(Some(u), Some(pad_dirty_rect(r, pop_pad, mw, mh)))
                    .unwrap_or(u);
            }
            if let Some(r) = state.toolbar.aspect_menu_rect {
                u = union_dirty_rects(Some(u), Some(pad_dirty_rect(r, pop_pad, mw, mh)))
                    .unwrap_or(u);
            }
            if let Some(vb) = &state.toolbar.variant_bar {
                u = union_dirty_rects(Some(u), Some(pad_dirty_rect(vb.bar_rect, pop_pad, mw, mh)))
                    .unwrap_or(u);
            }
            if state.show_magnifier
                && let Some(pt) = state.magnifier_focus.or(state.cursor_px)
            {
                let mag_box = PhysicalRect {
                    x: pt.x,
                    y: pt.y,
                    w: 1,
                    h: 1,
                };
                u = union_dirty_rects(
                    Some(u),
                    Some(pad_dirty_rect(mag_box, (260.0 * s).ceil() as i32, mw, mh)),
                )
                .unwrap_or(u);
            }
            u
        });

        let surf = &mut self.surfaces[idx];
        let cur_supports_dirty = !is_hovering
            && cur_mode_tag != 0
            && cur_bounds.is_some()
            && state.backdrop_style == BackdropStyle::None
            && state.marquee_local.is_none()
            && state.active_text_edit.is_none()
            && !state.emoji_picker_open
            && !state.aspect_menu_open
            && state.history_indicator.is_none();
        let prev_mode = surf.prev_mode_tag;
        let prev_unbounded = surf.prev_unbounded_full;
        let dirty_rect = resolve_surface_dirty_rect(
            &mut surf.prev_mode_tag,
            &mut surf.prev_unbounded_full,
            &mut surf.prev_dirty_bounds,
            cur_mode_tag,
            cur_supports_dirty,
            cur_bounds,
            mw,
            mh,
        );
        // 悬停态 (十字准星/放大镜) 与大选区拖拽复用 `render_overlay_frame` 计算的精确多矩形脏区批次,
        // 仅在模式切换或从无界弹窗返回时强制整帧刷新三缓冲纹理.
        let use_dynamic_batch =
            (is_hovering && prev_mode == cur_mode_tag) || (cur_supports_dirty && !prev_unbounded);

        let cache = &surf.cache;
        let scratch = &mut self.scratch;
        let frame_started = Instant::now();
        let rendered = if use_dynamic_batch {
            surf.display.render_frame_with_dirty_fn(mw, mh, |buffer| {
                render_overlay_frame(buffer, cache, &state, scratch);
                scratch.last_dirty_batch()
            })
        } else {
            surf.display
                .render_frame_dirty(mw, mh, dirty_rect, |buffer| {
                    render_overlay_frame(buffer, cache, &state, scratch);
                })
        };
        if let Ok(timing) = rendered {
            let elapsed_us = u64::try_from(frame_started.elapsed().as_micros()).unwrap_or(u64::MAX);
            self.frame_perf.record(
                elapsed_us,
                timing.cpu_us,
                timing.present_us,
                timing.upload_bytes,
                timing.incremental,
            );
        }
    }
}
