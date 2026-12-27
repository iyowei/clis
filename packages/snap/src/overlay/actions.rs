use super::*;

impl OverlayApp {
    pub(super) fn copy_hovered_color_and_finish(&mut self, event_loop: &ActiveEventLoop) {
        if self.is_live_preview
            && let Err(err) = self.freeze_live_frame_now(None)
        {
            self.release_instance_lock();
            self.outcome = Err(err);
            self.finish_session(event_loop);
            return;
        }
        let idx = self.hovered_monitor;
        let Some(surf) = self.surfaces.get(idx) else {
            return;
        };
        let Some(cursor) = self.cursor_px_per_mon[idx] else {
            return;
        };
        let mw = i32::try_from(surf.cache.width_px).unwrap_or(0);
        let mh = i32::try_from(surf.cache.height_px).unwrap_or(0);
        if cursor.x < 0 || cursor.x >= mw || cursor.y < 0 || cursor.y >= mh {
            return;
        }
        let px = surf.cache.orig_argb[(cursor.y as usize) * (mw as usize) + (cursor.x as usize)];
        let hex = format!(
            "#{:02X}{:02X}{:02X}",
            (px >> 16) & 0xff,
            (px >> 8) & 0xff,
            px & 0xff
        );
        self.release_instance_lock();
        match pal::copy_text_to_clipboard(&hex) {
            Ok(()) => {
                self.outcome = Ok(InteractiveOutcome::PickedColor { hex });
            }
            Err(msg) => {
                self.outcome = Err(OverlayError {
                    code: "CLIPBOARD_FAILED",
                    message: msg,
                });
            }
        }
        self.finish_session(event_loop);
    }

    /// 在实时透视模式下按当前瞬间抓取全屏干净帧 (排除自身叠加层) 并切换为不透明冻结画布;
    /// 若传入 `target_isolated_wid`, 则在同一时刻并行抓取无壁纸独立透明窗口并缓存, 消除后续标注导出帧漂移.
    pub(super) fn freeze_live_frame_now(
        &mut self,
        target_isolated_wid: Option<u32>,
    ) -> Result<(), OverlayError> {
        if !self.is_live_preview {
            return Ok(());
        }
        #[cfg(target_os = "macos")]
        {
            let (cap_res, iso_opt) = std::thread::scope(|scope| {
                let iso_handle = target_isolated_wid.filter(|&wid| wid > 0).map(|wid| {
                    scope.spawn(move || {
                        let iso_started = Instant::now();
                        let res = pal::capture_isolated_window(wid);
                        crate::telemetry::track(
                            crate::telemetry::TelemetryEvent::IsolatedWindowCaptured {
                                duration_ms: u64::try_from(iso_started.elapsed().as_millis())
                                    .unwrap_or(u64::MAX),
                                ok: res.is_some(),
                            },
                        );
                        res.map(|(w, h, rgba)| (wid, w, h, rgba))
                    })
                });
                let caps = pal::macos::capture_macos_cg_displays_excluding_self();
                let iso = iso_handle.and_then(|h| h.join().ok().flatten());
                (caps, iso)
            });

            let captures = cap_res.map_err(|msg| {
                let is_perm = msg.to_ascii_lowercase().contains("permission");
                let code = if is_perm {
                    "PERMISSION_DENIED"
                } else {
                    "CAPTURE_FAILED"
                };
                let message = if is_perm && self.locale.is_zh() {
                    "缺少 macOS「屏幕录制」权限; 请前往 系统设置 -> 隐私与安全性 -> 屏幕录制 为 snap 或触发宿主授权后重试".to_string()
                } else if is_perm {
                    "macOS Screen Recording permission required; grant access in System Settings -> Privacy & Security -> Screen Recording".to_string()
                } else {
                    msg
                };
                OverlayError { code, message }
            })?;

            let caches: Vec<(u32, MonitorCanvasCache)> = std::thread::scope(|scope| {
                let handles: Vec<_> = captures
                    .iter()
                    .map(|cap| {
                        scope.spawn(move || -> Option<(u32, MonitorCanvasCache)> {
                            let argb = cap.to_argb_u32().ok()?;
                            let cache = MonitorCanvasCache::from_argb_u32(
                                cap.meta.width_px,
                                cap.meta.height_px,
                                argb,
                            );
                            Some((cap.meta.display_id, cache))
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .filter_map(|h| h.join().ok().flatten())
                    .collect()
            });
            if caches.is_empty() {
                return Err(OverlayError {
                    code: "CAPTURE_FAILED",
                    message: "failed to decode locked live frame".to_string(),
                });
            }

            let cur_mon = self.hovered_monitor;
            if let Some(pos) = self.cursor_px_per_mon.get(cur_mon).copied().flatten() {
                self.captured_cursor = Some((cur_mon, pos));
            }
            for surf in &mut self.surfaces {
                if let Some((_, cache)) =
                    caches.iter().find(|(did, _)| *did == surf.meta.display_id)
                {
                    surf.meta.width_px = cache.width_px;
                    surf.meta.height_px = cache.height_px;
                    surf.cache = cache.clone();
                }
                surf.prev_dirty_bounds = None;
                surf.prev_unbounded_full = true;
                surf.prev_mode_tag = 0;
                surf.display.set_opaque(true);
                pal::macos::set_macos_overlay_window_opaque(&surf.window, true);
            }
            self.is_live_preview = false;
            self.frame_locked_from_live = true;
            self.locked_isolated_window = iso_opt;
            self.scratch = OverlayScratch::default();
            self.toolbar_keys.fill(None);
            Ok(())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = target_isolated_wid;
            self.is_live_preview = false;
            Ok(())
        }
    }

    /// 实时透视态下直接按 `Enter` (无需先点击进标注编辑器) 立即隐藏叠加层并抓取目标实时帧完成导出.
    pub(super) fn capture_live_target_and_export(
        &mut self,
        mon_idx: usize,
        sel: PhysicalRect,
        win_id: Option<u32>,
        save_to_disk: bool,
        lossless_optimize: bool,
        event_loop: &ActiveEventLoop,
    ) {
        let Some(surf) = self.surfaces.get(mon_idx) else {
            return;
        };
        let meta = surf.meta.clone();
        let covers_entire_display =
            sel.w >= meta.width_px.saturating_sub(2) && sel.h >= meta.height_px.saturating_sub(2);
        let scale_factor = meta.scale_factor;
        let sel_clamped = sel.clamp_to_bounds(meta.width_px, meta.height_px);
        if sel_clamped.w == 0 || sel_clamped.h == 0 {
            return;
        }
        self.record_selection_history(mon_idx, sel_clamped);
        let compose_started = Instant::now();
        self.hide_all_overlay_windows();

        let captured: Option<(u32, u32, Vec<u8>)> = {
            let mut got = None;
            if let Some(wid) = win_id
                && !covers_entire_display
                && self.session.window_background == WindowBackgroundMode::Transparent
                && matches!(self.selection_shape, SelectionShape::Rect)
            {
                let iso_started = Instant::now();
                let res = pal::capture_isolated_window(wid);
                crate::telemetry::track(crate::telemetry::TelemetryEvent::IsolatedWindowCaptured {
                    duration_ms: u64::try_from(iso_started.elapsed().as_millis())
                        .unwrap_or(u64::MAX),
                    ok: res.is_some(),
                });
                if let Some((ww, wh, win_rgba)) = res
                    && ww.abs_diff(sel_clamped.w) <= 2
                    && wh.abs_diff(sel_clamped.h) <= 2
                {
                    got = Some((ww, wh, win_rgba));
                }
            }
            #[cfg(target_os = "macos")]
            if got.is_none() {
                let logical = LogicalRect {
                    x: meta.origin_logical.x + f64::from(sel_clamped.x) / scale_factor.max(1.0),
                    y: meta.origin_logical.y + f64::from(sel_clamped.y) / scale_factor.max(1.0),
                    w: f64::from(sel_clamped.w) / scale_factor.max(1.0),
                    h: f64::from(sel_clamped.h) / scale_factor.max(1.0),
                };
                let mut rect_rgba = Vec::new();
                let self_pid = i32::try_from(std::process::id()).unwrap_or(0);
                if let Some((rw, rh)) = pal::macos::capture_macos_rect_rgba_local_into(
                    logical,
                    self_pid,
                    &mut rect_rgba,
                ) && rw > 0
                    && rh > 0
                {
                    got = Some((rw, rh, rect_rgba));
                }
            }
            #[cfg(target_os = "macos")]
            if got.is_none()
                && let Ok(caps) = pal::macos::capture_macos_cg_displays_excluding_self()
                && let Some(cap) = caps.iter().find(|c| c.meta.display_id == meta.display_id)
                && let Ok(argb) = cap.to_argb_u32()
            {
                let tmp_cache =
                    MonitorCanvasCache::from_argb_u32(cap.meta.width_px, cap.meta.height_px, argb);
                let (rw, rh, rgba) = export_selection_rgba_from_cache(
                    &tmp_cache,
                    sel_clamped,
                    &[],
                    &self.selection_shape,
                    None,
                    scale_factor as f32,
                );
                if rw > 0 && rh > 0 {
                    got = Some((rw, rh, rgba));
                }
            }
            got
        };

        let Some((mut raw_w, mut raw_h, mut raw_rgba)) = captured else {
            let is_perm = !pal::has_screen_recording_permission();
            let code = if is_perm {
                "PERMISSION_DENIED"
            } else {
                "CAPTURE_FAILED"
            };
            let message = if is_perm && self.locale.is_zh() {
                "缺少 macOS「屏幕录制」权限; 请前往 系统设置 -> 隐私与安全性 -> 屏幕录制 为 snap 或触发宿主授权后重试".to_string()
            } else if is_perm {
                "macOS Screen Recording permission required; grant access in System Settings -> Privacy & Security -> Screen Recording".to_string()
            } else {
                "failed to capture live target frame".to_string()
            };
            self.outcome = Err(OverlayError { code, message });
            self.finish_session(event_loop);
            return;
        };

        if self.session.add_1px_border {
            apply_1px_border_rgba(raw_w, raw_h, &mut raw_rgba);
        }
        if let Some(bd) = self.plugins.backdrop.as_ref()
            && bd.style != BackdropStyle::None
        {
            let (next_rgba, nw, nh) = apply_backdrop_rgba(&raw_rgba, raw_w, raw_h, bd);
            raw_rgba = next_rgba;
            raw_w = nw;
            raw_h = nh;
        }
        let compose_ms = u64::try_from(compose_started.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.finalize_export_rgba(
            mon_idx,
            sel_clamped,
            scale_factor,
            raw_w,
            raw_h,
            raw_rgba,
            compose_ms,
            save_to_disk,
            lossless_optimize,
            event_loop,
        );
    }

    /// 统一「截取 → 标注 → 1px边框 → 背景美化」输出管线 (全选/Pin/快速捕捉/外部动作共享).
    pub(super) fn compose_final_export_rgba(
        &self,
        mon_idx: usize,
        sel: PhysicalRect,
    ) -> Option<(u32, u32, Vec<u8>)> {
        let captured_cursor = self.captured_cursor_for_selection(mon_idx, sel);
        let surf = self.surfaces.get(mon_idx)?;
        let scale = surf.meta.scale_factor as f32;

        let covers_entire_display = sel.w >= surf.cache.width_px.saturating_sub(2)
            && sel.h >= surf.cache.height_px.saturating_sub(2);
        let (mut raw_w, mut raw_h, mut raw_rgba) = if let Some(wid) = self.selected_window_id
            && !covers_entire_display
            && self.session.window_background == WindowBackgroundMode::Transparent
            && matches!(self.selection_shape, SelectionShape::Rect)
        {
            // 优先复用锁帧时刻同步捕获的独立透明窗口像素, 避免视频播放期间标注与导出帧错位
            let cached_iso = self
                .locked_isolated_window
                .as_ref()
                .filter(|(lwid, ..)| *lwid == wid)
                .map(|(_, ww, wh, rgba)| (*ww, *wh, rgba.clone()));
            let iso_res = if cached_iso.is_some() {
                cached_iso
            } else if !self.frame_locked_from_live && self.history.items().is_empty() {
                let iso_started = Instant::now();
                let res = pal::capture_isolated_window(wid);
                crate::telemetry::track(crate::telemetry::TelemetryEvent::IsolatedWindowCaptured {
                    duration_ms: u64::try_from(iso_started.elapsed().as_millis())
                        .unwrap_or(u64::MAX),
                    ok: res.is_some(),
                });
                res
            } else {
                None
            };
            if let Some((ww, wh, mut win_rgba)) = iso_res
                && ww > 0
                && wh > 0
                && (ww == sel.w && wh == sel.h
                    || (ww.abs_diff(sel.w) <= 2
                        && wh.abs_diff(sel.h) <= 2
                        && self.history.items().is_empty()
                        && captured_cursor.is_none()))
            {
                if ww == sel.w && wh == sel.h {
                    composite_crop_rgba(
                        &mut win_rgba,
                        ww,
                        wh,
                        self.history.items(),
                        &SelectionShape::Rect,
                        captured_cursor,
                        scale,
                    );
                }
                (ww, wh, win_rgba)
            } else {
                export_selection_rgba_from_cache(
                    &surf.cache,
                    sel,
                    self.history.items(),
                    &self.selection_shape,
                    captured_cursor,
                    scale,
                )
            }
        } else {
            export_selection_rgba_from_cache(
                &surf.cache,
                sel,
                self.history.items(),
                &self.selection_shape,
                captured_cursor,
                scale,
            )
        };

        if self.session.add_1px_border {
            apply_1px_border_rgba(raw_w, raw_h, &mut raw_rgba);
        }
        if let Some(bd) = self.plugins.backdrop.as_ref()
            && bd.style != BackdropStyle::None
        {
            let (next_rgba, nw, nh) = apply_backdrop_rgba(&raw_rgba, raw_w, raw_h, bd);
            raw_rgba = next_rgba;
            raw_w = nw;
            raw_h = nh;
        }
        Some((raw_w, raw_h, raw_rgba))
    }

    pub(super) fn ensure_ax_trusted(&mut self) -> bool {
        *self
            .ax_trusted
            .get_or_insert_with(pal::has_accessibility_permission)
    }

    /// 立即释放交互单实例锁, 确保导出压缩 / OCR / 贴图 / 设置交接等后台收尾动作绝不阻塞下一次快捷键唤醒,
    /// 也避免下一次快捷键抢占误杀正在收尾的导出进程.
    pub(super) fn release_instance_lock(&mut self) {
        let _ = self.lock.take();
    }

    /// 显式释放本轮交互会话持有的全部大像素缓冲 (`MonitorCanvasCache` / `MetalSurface` / 窗口列表 / OCR 缓存 / scratch),
    /// 确保热待机会话一结束即刻归还全部内存与 GPU 资源.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn release_session_buffers(&mut self) {
        self.surfaces.clear();
        self.surfaces.shrink_to_fit();
        self.monitors.clear();
        self.monitors.shrink_to_fit();
        self.windows_z.clear();
        self.windows_z.shrink_to_fit();
        self.window_to_mon.clear();
        self.cursor_px_per_mon.clear();
        self.snapped_rect_per_mon.clear();
        self.snapped_app_per_mon.clear();
        self.snapped_window_id_per_mon.clear();
        self.last_ax_cache = None;
        self.locked_isolated_window = None;
        self.invalidate_marker_ocr();
        self.toolbar_layouts.clear();
        self.toolbar_keys.clear();
        self.preview_prims.clear();
        self.selected_ids.clear();
        self.scratch = OverlayScratch::default();
    }

    pub(super) fn finish_session(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(ev) = self.frame_perf.snapshot(
            if self.warm_mode { "warm" } else { "cold" },
            crate::perf::current_phys_footprint_kb(),
        ) {
            crate::telemetry::track(ev);
            self.frame_perf.clear();
        }
        if let Some(ev) = self.ax_perf.snapshot() {
            crate::telemetry::track(ev);
            self.ax_perf.clear();
        }
        self.finished = true;
        if !self.warm_mode {
            event_loop.exit();
        }
    }

    pub(super) fn record_interactive_history(
        &self,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        encoded_bytes: Vec<u8>,
        format: OutputFormat,
    ) {
        if !self.session.save_capture_history {
            return;
        }
        if self.warm_mode {
            // 常驻热待机进程存活, 将缩略图缩放/编码与磁盘写入移出 UI 退出主路径
            crate::history::record_capture_async(true, width, height, rgba, encoded_bytes, format);
        } else {
            crate::history::record_capture(true, width, height, &rgba, &encoded_bytes, format);
        }
    }

    pub(super) fn hide_all_overlay_windows(&mut self) {
        for surf in &mut self.surfaces {
            if surf.ime_allowed {
                surf.window.set_ime_allowed(false);
                surf.ime_allowed = false;
            }
            if surf.ime_level_lowered {
                surf.ime_level_lowered = false;
                #[cfg(target_os = "macos")]
                pal::macos::set_macos_overlay_ime_mode(&surf.window, false, false);
            }
            #[cfg(target_os = "macos")]
            pal::macos::hide_macos_overlay_window(&surf.window);
            #[cfg(not(target_os = "macos"))]
            surf.window.set_visible(false);
        }
        self.release_instance_lock();
    }

    pub(super) fn export_and_finish(
        &mut self,
        event_loop: &ActiveEventLoop,
        save_to_disk: bool,
        lossless_optimize: bool,
    ) {
        self.commit_active_text_session();
        self.commit_aspect_field_edit();
        let Some((mon_idx, sel)) = self.selected_monitor_and_rect() else {
            return;
        };
        self.record_selection_history(mon_idx, sel);
        let compose_started = Instant::now();
        let Some((raw_w, raw_h, raw_rgba)) = self.compose_final_export_rgba(mon_idx, sel) else {
            return;
        };
        let compose_ms = u64::try_from(compose_started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let Some(scale_factor) = self.surfaces.get(mon_idx).map(|s| s.meta.scale_factor) else {
            return;
        };
        self.hide_all_overlay_windows();
        self.finalize_export_rgba(
            mon_idx,
            sel,
            scale_factor,
            raw_w,
            raw_h,
            raw_rgba,
            compose_ms,
            save_to_disk,
            lossless_optimize,
            event_loop,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn finalize_export_rgba(
        &mut self,
        mon_idx: usize,
        sel: PhysicalRect,
        scale_factor: f64,
        raw_w: u32,
        raw_h: u32,
        raw_rgba: Vec<u8>,
        compose_ms: u64,
        save_to_disk: bool,
        lossless_optimize: bool,
        event_loop: &ActiveEventLoop,
    ) {
        let format = self
            .output_path
            .as_deref()
            .and_then(OutputFormat::from_path)
            .unwrap_or(self.session.output_format);
        let save_file = save_to_disk || self.output_path.is_some();

        // 启用 `builtin.optimize` 且执行有损时间开销的后台无损压缩保存/显式优化时,
        // 异步投递至独立压缩队列 (`_export-queue`) 并展示桌面角落进度缩略图, 叠加层毫秒级退出不阻塞下次快捷键唤醒.
        let queued_spec = self.plugins.optimize.and_then(|opt| {
            if lossless_optimize {
                Some((opt.level, true))
            } else if save_file && opt.level != LosslessLevel::Off {
                Some((opt.level, false))
            } else {
                None
            }
        });
        let raw_rgba = if let Some((lossless_level, explicit_optimize_action)) = queued_spec {
            let target = save_file.then(|| {
                self.output_path
                    .clone()
                    .unwrap_or_else(|| default_pictures_path_for(format))
            });
            let req = ExportJobRequest {
                width: raw_w,
                height: raw_h,
                rgba: raw_rgba,
                scale_factor,
                downscale_retina_2x: self.session.downscale_retina_2x,
                format,
                lossless_level,
                explicit_optimize_action,
                save_to_disk: save_file,
                output_path: target.clone(),
                copy_to_clipboard: !save_file,
                save_capture_history: self.session.save_capture_history,
                locale: self.locale,
                lang_override: self.source.lang_override,
            };
            if enqueue_export_job(req).is_ok() {
                self.track_session_exported(
                    if save_file {
                        "save_queued"
                    } else {
                        "copy_queued"
                    },
                    format,
                    lossless_level.as_str(),
                    raw_w,
                    raw_h,
                    Some(compose_ms),
                    None,
                );
                self.outcome = Ok(InteractiveOutcome::Queued {
                    path: target,
                    width: raw_w,
                    height: raw_h,
                });
                self.finish_session(event_loop);
                return;
            }
            // 队列投递异常 (如临时目录不可写) 时平滑回退至进程内同步导出
            let Some((_, _, fallback_rgba)) = self.compose_final_export_rgba(mon_idx, sel) else {
                self.outcome = Err(OverlayError {
                    code: "EXPORT_FAILED",
                    message: "failed to enqueue or re-compose export image".to_string(),
                });
                self.finish_session(event_loop);
                return;
            };
            fallback_rgba
        } else {
            raw_rgba
        };

        let (w, h, rgba) = downscale_retina_if_enabled(
            raw_w,
            raw_h,
            raw_rgba,
            scale_factor,
            self.session.downscale_retina_2x,
        );
        let encode_started = Instant::now();
        let encoded_bytes = match encode_interactive_export(
            w,
            h,
            &rgba,
            format,
            lossless_optimize
                .then_some(self.plugins.optimize.as_ref())
                .flatten(),
        ) {
            Ok(b) => b,
            Err(msg) => {
                self.outcome = Err(OverlayError {
                    code: "EXPORT_FAILED",
                    message: msg,
                });
                self.finish_session(event_loop);
                return;
            }
        };
        let encode_ms = u64::try_from(encode_started.elapsed().as_millis()).unwrap_or(u64::MAX);

        if save_to_disk || self.output_path.is_some() {
            let target = self
                .output_path
                .clone()
                .unwrap_or_else(|| default_pictures_path_for(format));
            match write_png_bytes(&target, &encoded_bytes) {
                Ok(()) => {
                    self.track_session_exported(
                        "save",
                        format,
                        if lossless_optimize {
                            self.plugins
                                .optimize
                                .map_or("off", |opt| opt.level.as_str())
                        } else {
                            "off"
                        },
                        w,
                        h,
                        Some(compose_ms),
                        Some(encode_ms),
                    );
                    self.record_interactive_history(w, h, rgba, encoded_bytes, format);
                    self.outcome = Ok(InteractiveOutcome::Saved {
                        path: target,
                        width: w,
                        height: h,
                    });
                }
                Err(msg) => {
                    self.outcome = Err(OverlayError {
                        code: "EXPORT_FAILED",
                        message: msg,
                    });
                }
            }
        } else {
            match pal::copy_image_to_clipboard(w, h, &rgba, &encoded_bytes, format) {
                Ok(()) => {
                    self.track_session_exported(
                        "copy",
                        format,
                        if lossless_optimize {
                            self.plugins
                                .optimize
                                .map_or("off", |opt| opt.level.as_str())
                        } else {
                            "off"
                        },
                        w,
                        h,
                        Some(compose_ms),
                        Some(encode_ms),
                    );
                    self.record_interactive_history(w, h, rgba, encoded_bytes, format);
                    self.outcome = Ok(InteractiveOutcome::Copied {
                        width: w,
                        height: h,
                    });
                }
                Err(msg) => {
                    self.outcome = Err(OverlayError {
                        code: "CLIPBOARD_FAILED",
                        message: msg,
                    });
                }
            }
        }
        self.finish_session(event_loop);
    }

    pub(super) fn spawn_pin_helper(
        &mut self,
        mon_idx: usize,
        sel: PhysicalRect,
        w: u32,
        h: u32,
        rgba: &[u8],
    ) -> Result<(), String> {
        let surf = self
            .surfaces
            .get(mon_idx)
            .ok_or_else(|| "monitor missing".to_string())?;
        let scale = surf.meta.scale_factor.max(1.0);
        let initial_rect = LogicalRect {
            x: surf.meta.origin_logical.x + f64::from(sel.x) / scale,
            y: surf.meta.origin_logical.y + f64::from(sel.y) / scale,
            w: f64::from(w) / scale,
            h: f64::from(h) / scale,
        };

        let tmp_path = std::env::temp_dir().join(format!(
            "snap-pin-{}-{}.rgba",
            std::process::id(),
            short_id()
        ));
        let pin_lossless = self
            .plugins
            .optimize
            .map_or(LosslessLevel::Off, |opt| opt.level);
        write_pin_raw_rgba_v2(
            &tmp_path,
            w,
            h,
            pin_lossless,
            self.session.output_format,
            self.session.downscale_retina_2x,
            surf.meta.scale_factor as f32,
            rgba,
        )?;
        let Ok(exe) = std::env::current_exe() else {
            let _ = std::fs::remove_file(&tmp_path);
            return Err("unable to locate current snap binary".to_string());
        };

        let mut cmd = ProcessCommand::new(exe);
        cmd.args([
            "_pin",
            &tmp_path.display().to_string(),
            &initial_rect.x.to_string(),
            &initial_rect.y.to_string(),
            &initial_rect.w.to_string(),
            &initial_rect.h.to_string(),
            &self.primary_height_logical.to_string(),
        ]);
        if let Some(pref) = self.source.lang_override {
            cmd.args(["--lang", pref.as_str()]);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

        match cmd.spawn() {
            Ok(mut child) => {
                if let Some(stdout) = child.stdout.take() {
                    let (tx, rx) = mpsc::channel();
                    std::thread::spawn(move || {
                        let mut reader = BufReader::new(stdout.take(64 * 1024));
                        let mut line = String::new();
                        while reader.read_line(&mut line).unwrap_or(0) > 0 {
                            if line.trim() == PIN_READY_TOKEN {
                                let _ = tx.send(());
                                break;
                            }
                            line.clear();
                        }
                    });
                    let _ = rx.recv_timeout(Duration::from_millis(350));
                }
                crate::export_queue::reap_detached_child(child);
                Ok(())
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp_path);
                Err(format!("failed to launch pin helper: {e}"))
            }
        }
    }

    pub(super) fn execute_quick_capture_and_finish(&mut self, event_loop: &ActiveEventLoop) {
        let Some((mon_idx, sel)) = self.selected_monitor_and_rect() else {
            return;
        };
        if self.is_live_preview {
            let target_iso_wid = self.selected_window_id.filter(|_| {
                self.surfaces.get(mon_idx).is_some_and(|s| {
                    !(sel.w >= s.cache.width_px.saturating_sub(2)
                        && sel.h >= s.cache.height_px.saturating_sub(2))
                }) && self.session.window_background == WindowBackgroundMode::Transparent
                    && matches!(self.selection_shape, SelectionShape::Rect)
            });
            if let Err(err) = self.freeze_live_frame_now(target_iso_wid) {
                self.release_instance_lock();
                self.outcome = Err(err);
                self.finish_session(event_loop);
                return;
            }
        }
        self.record_selection_history(mon_idx, sel);
        let compose_started = Instant::now();
        let Some((raw_w, raw_h, raw_rgba)) = self.compose_final_export_rgba(mon_idx, sel) else {
            return;
        };
        let compose_ms = u64::try_from(compose_started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let Some(scale_factor) = self.surfaces.get(mon_idx).map(|s| s.meta.scale_factor) else {
            return;
        };
        self.hide_all_overlay_windows();
        let format = self
            .output_path
            .as_deref()
            .and_then(OutputFormat::from_path)
            .unwrap_or(self.session.output_format);
        let (w, h, rgba) = downscale_retina_if_enabled(
            raw_w,
            raw_h,
            raw_rgba,
            scale_factor,
            self.session.downscale_retina_2x,
        );

        let ac = self.session.after_capture;
        let do_save = ac.save_to_disk || self.output_path.is_some();
        let do_pin = ac.pin_to_screen && self.plugins.pin_enabled;
        let do_copy = ac.copy_to_clipboard || (!do_save && !do_pin);

        let mut fast_bytes: Option<Vec<u8>> = None;
        let mut quick_encode_ms: Option<u64> = None;
        if do_copy {
            let enc_started = Instant::now();
            let bytes = match encode_standard_image(w, h, &rgba, format) {
                Ok(b) => b,
                Err(msg) => {
                    self.outcome = Err(OverlayError {
                        code: "CLIPBOARD_FAILED",
                        message: msg,
                    });
                    self.finish_session(event_loop);
                    return;
                }
            };
            quick_encode_ms =
                Some(u64::try_from(enc_started.elapsed().as_millis()).unwrap_or(u64::MAX));
            if let Err(msg) = pal::copy_image_to_clipboard(w, h, &rgba, &bytes, format) {
                self.outcome = Err(OverlayError {
                    code: "CLIPBOARD_FAILED",
                    message: msg,
                });
                self.finish_session(event_loop);
                return;
            }
            fast_bytes = Some(bytes);
        }

        let mut disk_bytes: Option<Vec<u8>> = None;
        let mut saved_path: Option<PathBuf> = None;
        let mut queued_path: Option<PathBuf> = None;
        if do_save {
            let quick_opt = self
                .plugins
                .optimize
                .as_ref()
                .filter(|opt| opt.level != LosslessLevel::Off);
            let target = self
                .output_path
                .clone()
                .unwrap_or_else(|| default_pictures_path_for(format));
            let mut enqueued = false;
            if let Some(opt) = quick_opt {
                let req = ExportJobRequest {
                    width: w,
                    height: h,
                    rgba: rgba.clone(),
                    scale_factor,
                    downscale_retina_2x: false,
                    format,
                    lossless_level: opt.level,
                    explicit_optimize_action: false,
                    save_to_disk: true,
                    output_path: Some(target.clone()),
                    copy_to_clipboard: false,
                    save_capture_history: self.session.save_capture_history && !do_copy,
                    locale: self.locale,
                    lang_override: self.source.lang_override,
                };
                if enqueue_export_job(req).is_ok() {
                    queued_path = Some(target.clone());
                    enqueued = true;
                }
            }
            if !enqueued {
                let bytes = if quick_opt.is_none()
                    && let Some(ref b) = fast_bytes
                {
                    b.clone()
                } else {
                    let plugin_ref = quick_opt.map(|p| p as &dyn ExportOptimizePlugin);
                    let enc_started = Instant::now();
                    match encode_with_optional_plugin(w, h, &rgba, format, plugin_ref) {
                        Ok(b) => {
                            let ms = u64::try_from(enc_started.elapsed().as_millis())
                                .unwrap_or(u64::MAX);
                            quick_encode_ms = Some(quick_encode_ms.unwrap_or(0).saturating_add(ms));
                            b
                        }
                        Err(msg) => {
                            self.outcome = Err(OverlayError {
                                code: "EXPORT_FAILED",
                                message: msg,
                            });
                            self.finish_session(event_loop);
                            return;
                        }
                    }
                };
                if let Err(msg) = write_png_bytes(&target, &bytes) {
                    self.outcome = Err(OverlayError {
                        code: "EXPORT_FAILED",
                        message: msg,
                    });
                    self.finish_session(event_loop);
                    return;
                }
                disk_bytes = Some(bytes);
                saved_path = Some(target);
            }
        }
        if do_pin && let Err(msg) = self.spawn_pin_helper(mon_idx, sel, w, h, &rgba) {
            self.outcome = Err(OverlayError {
                code: "PIN_FAILED",
                message: msg,
            });
            self.finish_session(event_loop);
            return;
        }
        if self.session.save_capture_history
            && (queued_path.is_none() || do_copy)
            && let Some(bytes) = disk_bytes
                .or(fast_bytes)
                .or_else(|| encode_standard_image(w, h, &rgba, format).ok())
        {
            self.record_interactive_history(w, h, rgba, bytes, format);
        }
        crate::telemetry::track(crate::telemetry::TelemetryEvent::QuickCaptured {
            copied: do_copy,
            saved: do_save,
            pinned: do_pin,
            format: format.as_str(),
            compose_ms: Some(compose_ms),
            encode_ms: quick_encode_ms,
            duration_ms: u64::try_from(self.session_started_at.elapsed().as_millis())
                .unwrap_or(u64::MAX),
            footprint_kb: crate::perf::current_phys_footprint_kb(),
        });
        self.outcome = Ok(if let Some(path) = queued_path {
            InteractiveOutcome::Queued {
                path: Some(path),
                width: w,
                height: h,
            }
        } else if let Some(path) = saved_path {
            InteractiveOutcome::Saved {
                path,
                width: w,
                height: h,
            }
        } else if do_pin {
            InteractiveOutcome::Pinned {
                width: w,
                height: h,
            }
        } else {
            InteractiveOutcome::Copied {
                width: w,
                height: h,
            }
        });
        self.finish_session(event_loop);
    }

    pub(super) fn pin_and_finish(&mut self, event_loop: &ActiveEventLoop) {
        self.commit_active_text_session();
        self.commit_aspect_field_edit();
        let Some((mon_idx, sel)) = self.selected_monitor_and_rect() else {
            return;
        };
        if self.is_live_preview
            && let Err(err) = self.freeze_live_frame_now(self.selected_window_id)
        {
            self.release_instance_lock();
            self.outcome = Err(err);
            self.finish_session(event_loop);
            return;
        }
        self.record_selection_history(mon_idx, sel);
        let Some((w, h, rgba)) = self.compose_final_export_rgba(mon_idx, sel) else {
            return;
        };
        self.release_instance_lock();
        match self.spawn_pin_helper(mon_idx, sel, w, h, &rgba) {
            Ok(()) => {
                if self.session.save_capture_history
                    && let Some(surf) = self.surfaces.get(mon_idx)
                {
                    let scale_factor = surf.meta.scale_factor;
                    let downscale_2x = self.session.downscale_retina_2x;
                    let fmt = self.session.output_format;
                    if self.warm_mode {
                        let _ = std::thread::Builder::new()
                            .name("snap-pin-history".to_string())
                            .spawn(move || {
                                let (rw, rh, r_rgba) = downscale_retina_if_enabled(
                                    w,
                                    h,
                                    rgba,
                                    scale_factor,
                                    downscale_2x,
                                );
                                if let Ok(enc) = encode_standard_image(rw, rh, &r_rgba, fmt) {
                                    crate::history::record_capture(
                                        true, rw, rh, &r_rgba, &enc, fmt,
                                    );
                                }
                            });
                    } else {
                        let (rw, rh, r_rgba) =
                            downscale_retina_if_enabled(w, h, rgba, scale_factor, downscale_2x);
                        if let Ok(enc) = encode_standard_image(rw, rh, &r_rgba, fmt) {
                            crate::history::record_capture(true, rw, rh, &r_rgba, &enc, fmt);
                        }
                    }
                }
                self.outcome = Ok(InteractiveOutcome::Pinned {
                    width: w,
                    height: h,
                });
            }
            Err(msg) => {
                self.outcome = Err(OverlayError {
                    code: if msg.contains("binary") {
                        "PIN_FAILED"
                    } else {
                        "EXPORT_FAILED"
                    },
                    message: msg,
                });
            }
        }
        self.finish_session(event_loop);
    }

    pub(super) fn ocr_and_finish(&mut self, event_loop: &ActiveEventLoop) {
        self.commit_active_text_session();
        let Some((mon_idx, sel)) = self.selected_monitor_and_rect() else {
            return;
        };
        if self.is_live_preview
            && let Err(err) = self.freeze_live_frame_now(None)
        {
            self.release_instance_lock();
            self.outcome = Err(err);
            self.finish_session(event_loop);
            return;
        }
        let captured_cursor = self.captured_cursor_for_selection(mon_idx, sel);
        self.record_selection_history(mon_idx, sel);
        let Some(surf) = self.surfaces.get(mon_idx) else {
            return;
        };
        let (w, h, rgba) = export_selection_rgba_from_cache(
            &surf.cache,
            sel,
            self.history.items(),
            &self.selection_shape,
            captured_cursor,
            surf.meta.scale_factor as f32,
        );
        self.hide_all_overlay_windows();
        let ocr_started = Instant::now();
        match crate::ocr::recognize_text_local(w, h, &rgba, self.locale) {
            Ok(text) => {
                let chars = text.chars().count();
                let lines = if text.is_empty() {
                    0
                } else {
                    text.lines().count()
                };
                crate::telemetry::track(crate::telemetry::TelemetryEvent::OcrCompleted {
                    chars: u64::try_from(chars).unwrap_or(u64::MAX),
                    lines: u64::try_from(lines).unwrap_or(u64::MAX),
                    duration_ms: u64::try_from(ocr_started.elapsed().as_millis())
                        .unwrap_or(u64::MAX),
                    ok: true,
                });
                if !text.is_empty()
                    && let Err(msg) = pal::copy_text_to_clipboard(&text)
                {
                    self.outcome = Err(OverlayError {
                        code: "CLIPBOARD_FAILED",
                        message: msg,
                    });
                } else {
                    self.outcome = Ok(InteractiveOutcome::OcrCopied { chars, lines });
                }
            }
            Err(msg) => {
                crate::telemetry::track(crate::telemetry::TelemetryEvent::OcrCompleted {
                    chars: 0,
                    lines: 0,
                    duration_ms: u64::try_from(ocr_started.elapsed().as_millis())
                        .unwrap_or(u64::MAX),
                    ok: false,
                });
                self.outcome = Err(OverlayError {
                    code: "OCR_FAILED",
                    message: msg,
                });
            }
        }
        self.finish_session(event_loop);
    }

    pub(super) fn scroll_and_finish(&mut self, event_loop: &ActiveEventLoop) {
        self.commit_active_text_session();
        let Some((mon_idx, sel)) = self.selected_monitor_and_rect() else {
            return;
        };
        let Some(surf) = self.surfaces.get(mon_idx) else {
            return;
        };
        let display_id = surf.meta.display_id;
        let scale = surf.meta.scale_factor.max(1.0);
        let rect = LogicalRect {
            x: surf.meta.origin_logical.x + f64::from(sel.x) / scale,
            y: surf.meta.origin_logical.y + f64::from(sel.y) / scale,
            w: f64::from(sel.w) / scale,
            h: f64::from(sel.h) / scale,
        };
        let Ok(exe) = std::env::current_exe() else {
            self.release_instance_lock();
            self.outcome = Err(OverlayError {
                code: "SCROLL_FAILED",
                message: "unable to locate current snap binary".to_string(),
            });
            self.finish_session(event_loop);
            return;
        };
        self.release_instance_lock();
        let mut cmd = ProcessCommand::new(exe);
        let scroll_lossless = self
            .plugins
            .optimize
            .map_or(LosslessLevel::Off, |opt| opt.level);
        cmd.args([
            "_scroll",
            &rect.x.to_string(),
            &rect.y.to_string(),
            &rect.w.to_string(),
            &rect.h.to_string(),
            &display_id.to_string(),
            &scale.to_string(),
            &self.primary_height_logical.to_string(),
            self.session.output_format.as_str(),
            scroll_lossless.as_str(),
            if self.session.downscale_retina_2x {
                "1"
            } else {
                "0"
            },
        ]);
        if let Some(pref) = self.source.lang_override {
            cmd.args(["--lang", pref.as_str()]);
        }
        pal::forward_tcc_host_env(&mut cmd);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
        match cmd.spawn() {
            Ok(child) => {
                crate::export_queue::reap_detached_child(child);
                self.outcome = Ok(InteractiveOutcome::ScrollStarted);
            }
            Err(e) => {
                self.outcome = Err(OverlayError {
                    code: "SCROLL_FAILED",
                    message: format!("failed to launch scroll capture: {e}"),
                });
            }
        }
        self.finish_session(event_loop);
    }

    pub(super) fn open_settings_and_finish(&mut self, event_loop: &ActiveEventLoop) {
        self.release_instance_lock();
        self.outcome = Ok(InteractiveOutcome::OpenSettings);
        self.finish_session(event_loop);
    }

    pub(super) fn open_history_and_finish(&mut self, event_loop: &ActiveEventLoop) {
        self.release_instance_lock();
        self.outcome = Ok(InteractiveOutcome::OpenHistory);
        self.finish_session(event_loop);
    }

    pub(super) fn external_and_finish(&mut self, ext_idx: usize, event_loop: &ActiveEventLoop) {
        let Some(manifest) = self.plugins.external_actions.get(ext_idx).cloned() else {
            return;
        };
        let Some((mon_idx, sel)) = self.selected_monitor_and_rect() else {
            return;
        };
        if self.is_live_preview
            && let Err(err) = self.freeze_live_frame_now(self.selected_window_id)
        {
            self.release_instance_lock();
            self.outcome = Err(err);
            self.finish_session(event_loop);
            return;
        }
        self.record_selection_history(mon_idx, sel);
        let Some((w, h, rgba)) = self.compose_final_export_rgba(mon_idx, sel) else {
            return;
        };
        self.hide_all_overlay_windows();
        let png_bytes = match encode_fast_png(w, h, &rgba) {
            Ok(b) => b,
            Err(msg) => {
                self.outcome = Err(OverlayError {
                    code: "EXPORT_FAILED",
                    message: msg,
                });
                self.finish_session(event_loop);
                return;
            }
        };
        let tmp = std::env::temp_dir().join(format!(
            "snap-ext-{}-{}.png",
            std::process::id(),
            short_id()
        ));
        let write_tmp = || -> Result<(), String> {
            use std::io::Write;
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
            }
            let mut file = opts
                .open(&tmp)
                .map_err(|e| format!("failed to create temp file {}: {e}", tmp.display()))?;
            if let Err(e) = file.write_all(&png_bytes) {
                drop(file);
                let _ = std::fs::remove_file(&tmp);
                return Err(format!("failed to write temp file {}: {e}", tmp.display()));
            }
            Ok(())
        };
        if let Err(msg) = write_tmp() {
            self.outcome = Err(OverlayError {
                code: "EXPORT_FAILED",
                message: msg,
            });
            self.finish_session(event_loop);
            return;
        }
        let plugin_started = Instant::now();
        let res = execute_external_action(&manifest, &tmp, w, h, self.locale);
        crate::telemetry::track(crate::telemetry::TelemetryEvent::ExternalPluginCompleted {
            duration_ms: u64::try_from(plugin_started.elapsed().as_millis()).unwrap_or(u64::MAX),
            ok: res.is_ok(),
        });
        let _ = std::fs::remove_file(&tmp);
        match res {
            Ok(ext_res) => {
                let mut copied_text = false;
                if let Some(txt) = ext_res.copy_text
                    && !txt.is_empty()
                    && pal::copy_text_to_clipboard(&txt).is_ok()
                {
                    copied_text = true;
                }
                self.outcome = Ok(InteractiveOutcome::ExternalAction {
                    plugin_id: manifest.id,
                    message: ext_res.message,
                    copied_text,
                });
            }
            Err(msg) => {
                self.outcome = Err(OverlayError {
                    code: "PLUGIN_FAILED",
                    message: msg,
                });
            }
        }
        self.finish_session(event_loop);
    }

    pub(super) fn handle_escape_key(&mut self, event_loop: &ActiveEventLoop) {
        if self.active_text_session.is_some() {
            if let Some(ts) = self.active_text_session.as_mut() {
                ts.preedit.clear();
            }
            self.commit_active_text_session();
            self.redraw_all();
            return;
        }
        if self.shape_text_editing {
            self.shape_text_editing = false;
            self.shape_text_preedit.clear();
            self.redraw_all();
            return;
        }
        if self.emoji_picker.open {
            self.emoji_picker.open = false;
            self.emoji_picker.anchor_rect = None;
            self.emoji_picker.search_focused = false;
            self.emoji_picker.search_preedit.clear();
            self.redraw_all();
            return;
        }
        if self.aspect_editing_w || self.aspect_editing_h || self.aspect_menu_open {
            self.aspect_editing_w = false;
            self.aspect_editing_h = false;
            self.aspect_menu_open = false;
            self.redraw_all();
            return;
        }
        if let Some((monitor_idx, rect)) = match self.mode {
            InteractionMode::DrawingTool { monitor_idx, rect } => Some((monitor_idx, rect)),
            _ => None,
        } {
            let _ = self.dispatch_tool_event(ToolEvent::Cancel);
            self.mode = InteractionMode::Selected { monitor_idx, rect };
            self.update_cursor_icon(monitor_idx);
            self.redraw_all();
            return;
        }
        // 非文本输入/弹窗/拖拽绘制态下, 单次 `Esc` 直接退出截图, 避免连按多次才能退出
        self.cancel_and_exit(event_loop);
    }

    #[allow(clippy::too_many_arguments)]
    fn track_session_exported(
        &self,
        action: &'static str,
        format: OutputFormat,
        lossless: &'static str,
        width: u32,
        height: u32,
        compose_ms: Option<u64>,
        encode_ms: Option<u64>,
    ) {
        let shape = match self.selection_shape {
            SelectionShape::Rect => "rect",
            SelectionShape::RoundedRect => "rounded",
            SelectionShape::Ellipse => "ellipse",
            SelectionShape::Cloud => "cloud",
            SelectionShape::Stamp => "stamp",
            SelectionShape::Text(_) => "text",
        };
        let has_backdrop = self
            .plugins
            .backdrop
            .as_ref()
            .is_some_and(|b| b.style != crate::plugin::backdrop::BackdropStyle::None);
        crate::telemetry::track(crate::telemetry::TelemetryEvent::SessionExported {
            action,
            format: format.as_str(),
            lossless,
            width_px: u64::from(width),
            height_px: u64::from(height),
            annotations: u64::try_from(self.history.items().len()).unwrap_or(u64::MAX),
            shape,
            has_backdrop,
            border_1px: self.session.add_1px_border,
            compose_ms,
            encode_ms,
            duration_ms: u64::try_from(self.session_started_at.elapsed().as_millis())
                .unwrap_or(u64::MAX),
            footprint_kb: crate::perf::current_phys_footprint_kb(),
        });
    }

    pub(super) fn cancel_and_exit(&mut self, event_loop: &ActiveEventLoop) {
        let stage = match self.mode {
            InteractionMode::Hovering => "hovering",
            InteractionMode::DraggingSelection { .. } => "selecting",
            InteractionMode::Selected { .. } => "selected",
            InteractionMode::MovingSelection { .. } | InteractionMode::ResizingSelection { .. } => {
                "adjusting"
            }
            InteractionMode::DrawingTool { .. } => "drawing",
        };
        crate::telemetry::track(crate::telemetry::TelemetryEvent::SessionCancelled {
            stage,
            duration_ms: u64::try_from(self.session_started_at.elapsed().as_millis())
                .unwrap_or(u64::MAX),
        });
        self.release_instance_lock();
        self.outcome = Ok(InteractiveOutcome::Cancelled);
        self.finish_session(event_loop);
    }
}
