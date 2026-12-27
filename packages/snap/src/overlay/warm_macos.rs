use super::*;
use crate::coords::LogicalPt;
use crate::warm::{WarmServerCommand, WarmTriggerRequest, start_warm_listener};
use objc2::rc::autoreleasepool;
use std::sync::atomic::AtomicBool;
use winit::event_loop::EventLoopProxy;

const WARM_IDLE_TIMEOUT_SECS: u64 = 1800;

static IDLE_TRIM_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

unsafe extern "C" {
    fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
}

pub(crate) fn trim_macos_idle_heap() {
    // SAFETY: 按 Apple libmalloc 规范传 `zone = null_mut(), goal = 0` 通知全部 malloc zone 将空闲页立即归还给 OS.
    unsafe {
        let _ = malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
    }
}

/// 立即执行一次堆压释放, 并在 `400ms` 后再补一次 (待 WindowServer/CoreAnimation 异步归还 IOSurface 与离屏缓冲),
/// 通过 `IDLE_TRIM_GEN` 原子代次守卫, 确保一旦新截图触发即自动跳过、绝不干扰活跃会话.
fn schedule_delayed_idle_heap_trim() {
    use std::sync::atomic::Ordering;
    let expected = IDLE_TRIM_GEN.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
    trim_macos_idle_heap();
    let _ = std::thread::Builder::new()
        .name("snap-idle-trim".to_string())
        .spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            if IDLE_TRIM_GEN.load(Ordering::Acquire) == expected {
                trim_macos_idle_heap();
            }
        });
}

struct PrepSyncState {
    waiting: bool,
    result: Option<Result<Box<PrepReadyPayload>, ()>>,
}

struct PrepReadyPayload {
    generation: u64,
    lock: Option<SingleInstanceLock>,
    session: RuntimeSessionConfig,
    source: InteractiveSessionSource,
    locale: Locale,
    output_path: Option<PathBuf>,
    monitors_argb: Vec<(MonitorMeta, crate::compositor::PixelU32Buffer)>,
    windows: Vec<WindowInfo>,
    primary_height_logical: f64,
    prep_ms: u64,
    prep_sent_at: Instant,
}

enum WarmEvent {
    Command(WarmServerCommand),
    GlobalEscape,
    PrepReady(Box<PrepReadyPayload>),
    PrepFailed { generation: u64 },
}

struct WarmWindowSlot {
    display_id: u32,
    is_primary: bool,
    rect: LogicalRect,
    scale: f64,
    window: Arc<Window>,
}

struct PendingWarmSession {
    generation: u64,
    trigger_started_at: Instant,
    ipc_ms: Option<u64>,
    capture_ms: u64,
    freeze_ms: u64,
    focus_idx: usize,
    cursor_logical: Option<LogicalPt>,
    last_cursor: Option<(WindowId, f64, f64)>,
    tcc_host_app: Option<String>,
    tcc_host_path: Option<String>,
}

fn compute_ipc_ms(triggered_at_us: Option<u64>) -> Option<u64> {
    let sent_us = triggered_at_us?;
    let delta_us = crate::telemetry::unix_timestamp_us().checked_sub(sent_us)?;
    if delta_us > 60_000_000 {
        return None;
    }
    Some(delta_us / 1000)
}

struct WarmStandbyApp {
    proxy: EventLoopProxy<WarmEvent>,
    listener_started: bool,
    session_active: Arc<AtomicBool>,
    _app_nap_guard: pal::macos::MacosAppNapGuard,
    esc_monitor: Option<pal::macos::MacosGlobalEscMonitor>,
    warm_windows: Vec<WarmWindowSlot>,
    primary_height_logical: f64,
    generation: u64,
    pending: Option<PendingWarmSession>,
    active: Option<OverlayApp>,
    active_tcc_host: (Option<String>, Option<String>),
}

impl WarmStandbyApp {
    fn new(proxy: EventLoopProxy<WarmEvent>) -> Self {
        Self {
            proxy,
            listener_started: false,
            session_active: Arc::new(AtomicBool::new(false)),
            _app_nap_guard: pal::macos::MacosAppNapGuard::acquire(),
            esc_monitor: None,
            warm_windows: Vec::new(),
            primary_height_logical: 1.0,
            generation: 0,
            pending: None,
            active: None,
            active_tcc_host: (None, None),
        }
    }

    fn create_hidden_warm_window(
        event_loop: &ActiveEventLoop,
        display_id: u32,
        is_primary: bool,
        rect: LogicalRect,
        primary_height_logical: f64,
        scale: f64,
    ) -> Result<WarmWindowSlot, String> {
        let attrs = WindowAttributes::default()
            .with_title("snap")
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(false)
            .with_transparent(true)
            .with_position(LogicalPosition::new(rect.x, rect.y))
            .with_inner_size(LogicalSize::new(rect.w, rect.h))
            .with_movable_by_window_background(false)
            .with_has_shadow(false);
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .map_err(|e| format!("failed to create warm overlay window: {e}"))?,
        );
        window.set_cursor(CursorIcon::Crosshair);
        pal::macos::prepare_macos_overlay_window(
            &window,
            display_id,
            rect,
            primary_height_logical,
            scale,
        );
        pal::macos::hide_macos_overlay_window(&window);
        pal::macos::reset_macos_overlay_layer(&window);
        Ok(WarmWindowSlot {
            display_id,
            is_primary,
            rect,
            scale,
            window,
        })
    }

    fn prewarm_windows_from_screens(&mut self, event_loop: &ActiveEventLoop) {
        if !self.warm_windows.is_empty() {
            return;
        }
        // 启动时仅通过 CoreGraphics 元数据查询显示器拓扑 (<0.5ms, 零 `CGWindowListCreateImage` / `replayd` 阻塞),
        // 立即预创建隐藏叠加窗并尽快绑定 Unix Socket, 消除热待机启动时的数秒卡顿.
        let metas = pal::macos::query_macos_active_display_metas();
        if metas.is_empty() {
            return;
        }
        let primary_h = metas
            .iter()
            .find(|m| m.is_primary)
            .map_or_else(|| metas[0].height_logical, |m| m.height_logical)
            .max(1.0);
        self.primary_height_logical = primary_h;
        for meta in &metas {
            let rect = meta.logical_rect();
            if let Ok(slot) = Self::create_hidden_warm_window(
                event_loop,
                meta.display_id,
                meta.is_primary,
                rect,
                primary_h,
                meta.scale_factor,
            ) {
                self.warm_windows.push(slot);
            }
        }
    }

    fn windows_match_captures(&self, captures: &[pal::macos::CapturedCgDisplay]) -> bool {
        if self.warm_windows.len() != captures.len() {
            return false;
        }
        self.warm_windows.iter().zip(captures).all(|(slot, cap)| {
            let r = cap.meta.logical_rect();
            slot.display_id == cap.meta.display_id
                && (slot.rect.x - r.x).abs() <= 1.0
                && (slot.rect.y - r.y).abs() <= 1.0
                && (slot.rect.w - r.w).abs() <= 1.0
                && (slot.rect.h - r.h).abs() <= 1.0
                && (slot.scale - cap.meta.scale_factor).abs() <= 0.05
        })
    }

    fn ensure_warm_windows(
        &mut self,
        event_loop: &ActiveEventLoop,
        captures: &[pal::macos::CapturedCgDisplay],
        primary_h: f64,
    ) -> bool {
        self.primary_height_logical = primary_h;
        if self.windows_match_captures(captures) {
            return true;
        }
        self.warm_windows.clear();
        for cap in captures {
            let rect = cap.meta.logical_rect();
            let Ok(slot) = Self::create_hidden_warm_window(
                event_loop,
                cap.meta.display_id,
                cap.meta.is_primary,
                rect,
                primary_h,
                cap.meta.scale_factor,
            ) else {
                self.warm_windows.clear();
                return false;
            };
            self.warm_windows.push(slot);
        }
        true
    }

    fn deactivate_session(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.esc_monitor = None;
        // 先隐藏并将视图层从 CAMetalLayer 切换为 1×1 idle_dim (让 CAContext 先脱离 4K IOSurface 引用), 再释放 OverlayApp / MetalSurface
        for slot in &self.warm_windows {
            slot.window.set_ime_allowed(false);
            pal::macos::set_macos_overlay_ime_mode(&slot.window, false, false);
            pal::macos::detach_fast_freeze_layer(&slot.window);
            pal::macos::hide_macos_overlay_window(&slot.window);
            pal::macos::reset_macos_overlay_layer(&slot.window);
        }
        if let Some(mut app) = self.active.take() {
            app.release_instance_lock();
            app.release_session_buffers();
            drop(app);
        }
        let _ = self.pending.take();
        self.session_active.store(false, Ordering::Release);
        TextEngine::global().clear_dynamic_cache();
        pal::macos::clear_blur_scratch();
        crate::telemetry::flush();
        schedule_delayed_idle_heap_trim();
        self.active_tcc_host = (None, None);
    }

    fn spawn_warm_subcommand(
        subcmd: &str,
        lang_override: Option<LangPref>,
        tcc_host: &(Option<String>, Option<String>),
    ) {
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let mut cmd = ProcessCommand::new(exe);
        cmd.arg(subcmd);
        if let Some(pref) = lang_override {
            cmd.args(["--lang", pref.as_str()]);
        }
        pal::forward_tcc_host_env(&mut cmd);
        if let (Some(app), Some(path)) = (&tcc_host.0, &tcc_host.1) {
            cmd.env(pal::ENV_TCC_HOST_APP, app)
                .env(pal::ENV_TCC_HOST_PATH, path);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Ok(child) = cmd.spawn() {
            crate::export_queue::reap_detached_child(child);
        }
    }

    fn finish_active_if_done(&mut self, event_loop: &ActiveEventLoop) {
        let is_done = self.active.as_ref().is_some_and(|a| a.finished);
        if !is_done {
            return;
        }
        let Some(mut app) = self.active.take() else {
            return;
        };
        self.esc_monitor = None;
        let lang_override = app.source.lang_override;
        let outcome = app.outcome.clone();
        let tcc_host = self.active_tcc_host.clone();

        // 先隐藏并将视图层切回 1×1 idle_dim 脱离 CAContext 对 CAMetalLayer IOSurface 的引用, 再释放 OverlayApp / MetalSurface
        for slot in &self.warm_windows {
            slot.window.set_ime_allowed(false);
            pal::macos::set_macos_overlay_ime_mode(&slot.window, false, false);
            pal::macos::detach_fast_freeze_layer(&slot.window);
            pal::macos::hide_macos_overlay_window(&slot.window);
            pal::macos::reset_macos_overlay_layer(&slot.window);
        }
        app.release_instance_lock();
        app.release_session_buffers();
        drop(app);
        self.session_active.store(false, Ordering::Release);
        TextEngine::global().clear_dynamic_cache();
        pal::macos::clear_blur_scratch();
        crate::telemetry::flush();
        schedule_delayed_idle_heap_trim();
        self.active_tcc_host = (None, None);

        match outcome {
            Ok(InteractiveOutcome::OpenSettings) => {
                Self::spawn_warm_subcommand("settings", lang_override, &tcc_host);
            }
            Ok(InteractiveOutcome::OpenHistory) => {
                Self::spawn_warm_subcommand("history", lang_override, &tcc_host);
            }
            _ => {}
        }
        event_loop.set_control_flow(ControlFlow::Wait);
    }

    fn ensure_warm_windows_for_metas(
        &mut self,
        event_loop: &ActiveEventLoop,
        metas: &[MonitorMeta],
        primary_h: f64,
    ) -> bool {
        self.primary_height_logical = primary_h;
        let matched = self.warm_windows.len() == metas.len()
            && self.warm_windows.iter().zip(metas).all(|(slot, m)| {
                let r = m.logical_rect();
                slot.display_id == m.display_id
                    && (slot.rect.x - r.x).abs() <= 1.0
                    && (slot.rect.y - r.y).abs() <= 1.0
                    && (slot.rect.w - r.w).abs() <= 1.0
                    && (slot.rect.h - r.h).abs() <= 1.0
                    && (slot.scale - m.scale_factor).abs() <= 0.05
            });
        if matched {
            return true;
        }
        self.warm_windows.clear();
        for m in metas {
            let rect = m.logical_rect();
            let Ok(slot) = Self::create_hidden_warm_window(
                event_loop,
                m.display_id,
                m.is_primary,
                rect,
                primary_h,
                m.scale_factor,
            ) else {
                self.warm_windows.clear();
                return false;
            };
            self.warm_windows.push(slot);
        }
        true
    }

    fn handle_trigger_live(
        &mut self,
        event_loop: &ActiveEventLoop,
        req: WarmTriggerRequest,
        cfg: crate::config::SnapConfig,
        trigger_started_at: Instant,
        ipc_ms: Option<u64>,
    ) {
        let Some(lock) = SingleInstanceLock::try_acquire().ok().flatten() else {
            self.deactivate_session();
            return;
        };
        let metas = pal::macos::query_macos_active_display_metas();
        if metas.is_empty() {
            drop(lock);
            self.deactivate_session();
            return;
        }
        let primary_h = metas
            .iter()
            .find(|m| m.is_primary)
            .map_or_else(|| metas[0].height_logical, |m| m.height_logical)
            .max(1.0);
        if !self.ensure_warm_windows_for_metas(event_loop, &metas, primary_h) {
            drop(lock);
            self.deactivate_session();
            return;
        }

        let lang_override = req.locale.as_deref().and_then(LangPref::parse);
        let locale = resolve_locale(lang_override);
        let _ = std::thread::Builder::new()
            .name("snap-preload".to_string())
            .spawn(move || TextEngine::preload_for_locale(locale));

        crate::telemetry::set_local_perf_enabled(cfg.record_perf_metrics);
        let Ok(mut session) = RuntimeSessionConfig::resolve(
            &cfg,
            req.preset.as_deref(),
            req.plugins.as_deref(),
            req.no_plugins,
        ) else {
            drop(lock);
            self.deactivate_session();
            return;
        };
        session.capture_mode = crate::config::CaptureMode::Live;
        let output_path = req.output.as_deref().map(PathBuf::from);
        if let Some(fmt_raw) = req.format.as_deref()
            && let Some(fmt) = OutputFormat::parse(fmt_raw)
        {
            session.output_format = fmt;
        } else if let Some(out_fmt) = output_path.as_deref().and_then(OutputFormat::from_path) {
            session.output_format = out_fmt;
        }
        if req.quick {
            session.quick_mode = true;
        }
        let source = InteractiveSessionSource {
            preset: req.preset,
            plugins: req.plugins,
            no_plugins: req.no_plugins,
            lang_override,
        };

        let windows = pal::collect_window_rects_only(&metas);
        let cursor_logical = pal::cursor_logical_position(primary_h);
        let mut focus_idx = 0_usize;
        for (i, meta) in metas.iter().enumerate() {
            if let Some(pt) = cursor_logical
                && meta.logical_rect().contains(pt)
            {
                focus_idx = i;
            } else if meta.is_primary && cursor_logical.is_none() {
                focus_idx = i;
            }
        }

        let surface_started = Instant::now();
        let mut app = OverlayApp::new_common(
            true,
            Some(lock),
            locale,
            source,
            &session,
            output_path,
            Vec::new(),
            windows,
            primary_h,
        );
        app.is_live_preview = true;
        app.hovered_monitor = focus_idx;
        app.last_live_windows_poll = Instant::now();

        for (i, (slot, meta)) in self.warm_windows.iter().zip(metas).enumerate() {
            pal::macos::detach_fast_freeze_layer(&slot.window);
            pal::macos::restore_macos_overlay_frame(
                &slot.window,
                slot.display_id,
                slot.rect,
                primary_h,
                slot.scale,
            );
            pal::macos::set_macos_overlay_window_opaque(&slot.window, false);
            slot.window.set_cursor(CursorIcon::Crosshair);
            let Ok(display) = DisplaySurface::create_with_opacity(
                slot.window.clone(),
                meta.width_px,
                meta.height_px,
                meta.scale_factor,
                false,
            ) else {
                self.deactivate_session();
                return;
            };
            let cache = MonitorCanvasCache::empty_live(meta.width_px, meta.height_px);
            app.window_to_mon.insert(slot.window.id(), i);
            app.surfaces.push(MonitorSurface {
                meta,
                cache,
                window: slot.window.clone(),
                display,
                last_cursor: CursorIcon::Crosshair,
                ime_allowed: false,
                ime_level_lowered: false,
                prev_dirty_bounds: None,
                prev_unbounded_full: true,
                prev_mode_tag: 0,
            });
            app.cursor_px_per_mon.push(None);
            app.snapped_rect_per_mon.push(None);
            app.snapped_app_per_mon.push(None);
            app.snapped_window_id_per_mon.push(None);
            app.toolbar_layouts.push(ToolbarLayout::default());
            app.toolbar_keys.push(None);
        }

        if let Some(pt) = cursor_logical
            && let Some(surf) = app.surfaces.get(focus_idx)
        {
            let px = surf.meta.logical_to_local_px(pt);
            app.update_hover(focus_idx, px);
        }
        let surface_ms = u64::try_from(surface_started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let redraw_started = Instant::now();
        app.redraw_all();
        for (i, surf) in app.surfaces.iter_mut().enumerate() {
            pal::macos::reveal_macos_overlay_window(&surf.window, i == focus_idx);
            surf.display.finish_initial_reveal();
        }
        let redraw_ms = u64::try_from(redraw_started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let wake_ms = u64::try_from(trigger_started_at.elapsed().as_millis()).unwrap_or(u64::MAX);
        crate::telemetry::track(crate::telemetry::TelemetryEvent::SessionOpened {
            launch_mode: "warm_live",
            wake_ms,
            ipc_ms,
            capture_ms: Some(0),
            freeze_ms: Some(0),
            prep_ms: Some(0),
            queue_wait_ms: Some(0),
            surface_ms: Some(surface_ms),
            redraw_ms: Some(redraw_ms),
            monitor_count: u64::try_from(app.surfaces.len()).unwrap_or(0),
            footprint_kb: crate::perf::current_phys_footprint_kb(),
        });
        self.active_tcc_host = (req.tcc_host_app, req.tcc_host_path);
        self.active = Some(app);
    }

    fn handle_trigger(&mut self, event_loop: &ActiveEventLoop, req: WarmTriggerRequest) {
        // 若当前已处于截图交互态或正在进入截图态, 严格忽略重复触发, 绝不销毁正在编辑中的截图会话
        if self.active.is_some() || self.pending.is_some() {
            return;
        }
        let trigger_started_at = Instant::now();
        let ipc_ms = compute_ipc_ms(req.triggered_at_us);
        // 取消任何排队中的延迟空闲堆释放, 避免在活跃抓屏期执行 malloc_zone_pressure_relief
        IDLE_TRIM_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.session_active.store(true, Ordering::Release);
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        if self.esc_monitor.is_none() {
            let proxy = self.proxy.clone();
            self.esc_monitor = pal::macos::MacosGlobalEscMonitor::install(move || {
                let _ = proxy.send_event(WarmEvent::GlobalEscape);
            });
        }

        let cfg = load_config();
        let effective_mode = req
            .capture_mode
            .as_deref()
            .and_then(crate::config::CaptureMode::parse)
            .unwrap_or(cfg.capture_mode);
        if effective_live_preview(effective_mode) {
            self.handle_trigger_live(event_loop, req, cfg, trigger_started_at, ipc_ms);
            return;
        }

        // 确保冻结模式热窗口处于不透明黑底 (兼容前一轮实时透视会话后的切换)
        for slot in &self.warm_windows {
            pal::macos::set_macos_overlay_window_opaque(&slot.window, true);
        }

        // Phase 1 (极速 <=16ms 响应): 先无激活置前轻量 42% 暗幕底板 (不打断前台 App 焦点, 避免 hidesOnDeactivate 浮窗在抓屏前消失),
        // 抓屏完成后立即并行启动 `snap-warm-prep` (含窗口枚举、锁、配置与 ARGB 拷贝) 与无激活冻结层挂接,
        // 避免提前调用 `NSApp.activate()` 引发 16-25ms 的 winit 主循环排队等待, 最后在 Metal 首帧就绪后仅激活一次.
        let (captures, primary_h, mut cursor_logical, mut focus_idx, capture_ms, pre_matched) =
            if !self.warm_windows.is_empty() {
                let cursor_logical = pal::cursor_logical_position(self.primary_height_logical);
                let mut pre_focus = 0_usize;
                for (i, slot) in self.warm_windows.iter().enumerate() {
                    if let Some(pt) = cursor_logical
                        && slot.rect.contains(pt)
                    {
                        pre_focus = i;
                    } else if slot.is_primary && cursor_logical.is_none() {
                        pre_focus = i;
                    }
                }
                // 先无激活置前主焦点窗 (位于 layer=1000 最底层), 再置前副屏窗, 确保 BelowWindow(pre_focus) 严格位于全部叠加层之下、零自捕
                if let Some(focus_slot) = self.warm_windows.get(pre_focus) {
                    focus_slot.window.set_cursor(CursorIcon::Crosshair);
                    pal::macos::order_front_macos_overlay_without_activating(
                        &focus_slot.window,
                        focus_slot.display_id,
                        focus_slot.rect,
                        self.primary_height_logical,
                        focus_slot.scale,
                    );
                }
                for (i, slot) in self.warm_windows.iter().enumerate() {
                    if i != pre_focus {
                        slot.window.set_cursor(CursorIcon::Crosshair);
                        pal::macos::order_front_macos_overlay_without_activating(
                            &slot.window,
                            slot.display_id,
                            slot.rect,
                            self.primary_height_logical,
                            slot.scale,
                        );
                    }
                }

                let cap_started = Instant::now();
                let Ok(captures) = pal::macos::capture_macos_cg_displays_below_window(
                    &self.warm_windows[pre_focus].window,
                ) else {
                    self.deactivate_session();
                    return;
                };
                if captures.is_empty() {
                    self.deactivate_session();
                    return;
                }
                let capture_ms =
                    u64::try_from(cap_started.elapsed().as_millis()).unwrap_or(u64::MAX);
                let primary_h = captures
                    .iter()
                    .find(|c| c.meta.is_primary)
                    .map_or_else(
                        || captures[0].meta.height_logical,
                        |c| c.meta.height_logical,
                    )
                    .max(1.0);
                let matched = self.windows_match_captures(&captures);
                (
                    captures,
                    primary_h,
                    cursor_logical,
                    pre_focus,
                    capture_ms,
                    matched,
                )
            } else {
                let cap_started = Instant::now();
                let Ok(captures) = pal::macos::capture_macos_cg_displays() else {
                    self.deactivate_session();
                    return;
                };
                if captures.is_empty() {
                    self.deactivate_session();
                    return;
                }
                let capture_ms =
                    u64::try_from(cap_started.elapsed().as_millis()).unwrap_or(u64::MAX);
                let primary_h = captures
                    .iter()
                    .find(|c| c.meta.is_primary)
                    .map_or_else(
                        || captures[0].meta.height_logical,
                        |c| c.meta.height_logical,
                    )
                    .max(1.0);
                (captures, primary_h, None, 0, capture_ms, false)
            };

        let metas: Vec<MonitorMeta> = captures.iter().map(|c| c.meta.clone()).collect();
        let captures = Arc::new(captures);
        let tcc_host_app = req.tcc_host_app.clone();
        let tcc_host_path = req.tcc_host_path.clone();
        let prep_sync = Arc::new((
            std::sync::Mutex::new(PrepSyncState {
                waiting: true,
                result: None,
            }),
            std::sync::Condvar::new(),
        ));

        // 抓屏刚完成即刻起线程并行处理窗口枚举、单实例锁、配置解析与单遍 BGRA -> ARGB 拷贝
        let proxy = self.proxy.clone();
        let worker_captures = Arc::clone(&captures);
        let worker_sync = Arc::clone(&prep_sync);
        let _ = std::thread::Builder::new()
            .name("snap-warm-prep".to_string())
            .spawn(move || {
                let prep_started = Instant::now();
                let finish_prep = |res: Result<Box<PrepReadyPayload>, ()>| {
                    let (lock, cvar) = &*worker_sync;
                    let mut guard = lock
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if guard.waiting {
                        guard.result = Some(res);
                        cvar.notify_one();
                        drop(guard);
                        return;
                    }
                    drop(guard);
                    match res {
                        Ok(payload) => {
                            let _ = proxy.send_event(WarmEvent::PrepReady(payload));
                        }
                        Err(()) => {
                            let _ = proxy.send_event(WarmEvent::PrepFailed { generation });
                        }
                    }
                };

                autoreleasepool(|_| {
                    let Some(lock) = SingleInstanceLock::try_acquire().ok().flatten() else {
                        finish_prep(Err(()));
                        return;
                    };
                    let lock = Some(lock);
                    let lang_override = req.locale.as_deref().and_then(LangPref::parse);
                    let locale = resolve_locale(lang_override);
                    let _ = std::thread::Builder::new()
                        .name("snap-preload".to_string())
                        .spawn(move || TextEngine::preload_for_locale(locale));

                    let windows = pal::collect_window_rects_only(&metas);
                    let cfg = load_config();
                    crate::telemetry::set_local_perf_enabled(cfg.record_perf_metrics);
                    let mut session = match RuntimeSessionConfig::resolve(
                        &cfg,
                        req.preset.as_deref(),
                        req.plugins.as_deref(),
                        req.no_plugins,
                    ) {
                        Ok(s) => s,
                        Err(_) => {
                            finish_prep(Err(()));
                            return;
                        }
                    };
                    let output_path = req.output.as_deref().map(PathBuf::from);
                    if let Some(fmt_raw) = req.format.as_deref()
                        && let Some(fmt) = OutputFormat::parse(fmt_raw)
                    {
                        session.output_format = fmt;
                    } else if let Some(out_fmt) =
                        output_path.as_deref().and_then(OutputFormat::from_path)
                    {
                        session.output_format = out_fmt;
                    }
                    if req.quick {
                        session.quick_mode = true;
                    }
                    let source = InteractiveSessionSource {
                        preset: req.preset,
                        plugins: req.plugins,
                        no_plugins: req.no_plugins,
                        lang_override,
                    };

                    let expected_count = worker_captures.len();
                    let monitors_argb: Vec<(MonitorMeta, crate::compositor::PixelU32Buffer)> =
                        std::thread::scope(|scope| {
                            let cap_handles: Vec<_> = worker_captures
                                .iter()
                                .map(|cap| {
                                    scope.spawn(
                                        move || -> Option<(MonitorMeta, crate::compositor::PixelU32Buffer)> {
                                            let meta = cap.meta.clone();
                                            let expected_px = (meta.width_px as usize)
                                                .checked_mul(meta.height_px as usize)?;
                                            let argb = cap.to_argb_u32().ok()?;
                                            if expected_px == 0 || argb.len() != expected_px {
                                                return None;
                                            }
                                            Some((meta, argb))
                                        },
                                    )
                                })
                                .collect();
                            cap_handles
                                .into_iter()
                                .filter_map(|h| h.join().ok().flatten())
                                .collect()
                        });

                    if monitors_argb.len() != expected_count {
                        finish_prep(Err(()));
                        return;
                    }

                    let prep_ms =
                        u64::try_from(prep_started.elapsed().as_millis()).unwrap_or(u64::MAX);
                    let prep_sent_at = Instant::now();
                    finish_prep(Ok(Box::new(PrepReadyPayload {
                        generation,
                        lock,
                        session,
                        source,
                        locale,
                        output_path,
                        monitors_argb,
                        windows,
                        primary_height_logical: primary_h,
                        prep_ms,
                        prep_sent_at,
                    })));
                });
            });

        // 主线程并行挂接无激活冻结层, 不调用 `NSApp.activate()`, 避免阻塞 winit 事件队列
        let freeze_started = Instant::now();
        if pre_matched {
            self.primary_height_logical = primary_h;
            for (slot, cap) in self.warm_windows.iter().zip(captures.iter()) {
                let _ = pal::macos::attach_fast_freeze_layer(&slot.window, cap);
            }
        } else {
            if !self.ensure_warm_windows(event_loop, &captures, primary_h) {
                let (lock, _) = &*prep_sync;
                lock.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .waiting = false;
                self.deactivate_session();
                return;
            }
            cursor_logical = pal::cursor_logical_position(primary_h);
            focus_idx = 0;
            for (i, cap) in captures.iter().enumerate() {
                if let Some(pt) = cursor_logical
                    && cap.meta.logical_rect().contains(pt)
                {
                    focus_idx = i;
                } else if cap.meta.is_primary && cursor_logical.is_none() {
                    focus_idx = i;
                }
            }
            for (slot, cap) in self.warm_windows.iter().zip(captures.iter()) {
                slot.window.set_cursor(CursorIcon::Crosshair);
                pal::macos::restore_macos_overlay_frame(
                    &slot.window,
                    slot.display_id,
                    slot.rect,
                    self.primary_height_logical,
                    slot.scale,
                );
                let _ = pal::macos::attach_fast_freeze_layer(&slot.window, cap);
                pal::macos::reveal_macos_overlay_window(&slot.window, false);
            }
        }
        let freeze_ms = u64::try_from(freeze_started.elapsed().as_millis()).unwrap_or(u64::MAX);

        self.pending = Some(PendingWarmSession {
            generation,
            trigger_started_at,
            ipc_ms,
            capture_ms,
            freeze_ms,
            focus_idx,
            cursor_logical,
            last_cursor: None,
            tcc_host_app,
            tcc_host_path,
        });

        // 同步等待最多 80ms 直收结果 (正常 ~2-4ms 即完成, 零 winit 事件队列往返); 超时自动降级回异步 `WarmEvent::PrepReady`
        let (sync_lock, sync_cvar) = &*prep_sync;
        let guard = sync_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (mut guard, _) = sync_cvar
            .wait_timeout_while(guard, Duration::from_millis(80), |s| s.result.is_none())
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let sync_res = guard.result.take();
        guard.waiting = false;
        drop(guard);

        match sync_res {
            Some(Ok(payload)) => {
                let PrepReadyPayload {
                    generation,
                    lock,
                    session,
                    source,
                    locale,
                    output_path,
                    monitors_argb,
                    windows,
                    primary_height_logical,
                    prep_ms,
                    prep_sent_at,
                } = *payload;
                self.handle_prep_ready(
                    generation,
                    lock,
                    session,
                    source,
                    locale,
                    output_path,
                    monitors_argb,
                    windows,
                    primary_height_logical,
                    prep_ms,
                    prep_sent_at,
                );
            }
            Some(Err(())) => {
                self.deactivate_session();
            }
            None => {}
        }
        drop(captures);
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_prep_ready(
        &mut self,
        generation: u64,
        lock: Option<SingleInstanceLock>,
        session: RuntimeSessionConfig,
        source: InteractiveSessionSource,
        locale: Locale,
        output_path: Option<PathBuf>,
        monitors_argb: Vec<(MonitorMeta, crate::compositor::PixelU32Buffer)>,
        windows: Vec<WindowInfo>,
        primary_height_logical: f64,
        prep_ms: u64,
        prep_sent_at: Instant,
    ) {
        let queue_wait_ms = u64::try_from(prep_sent_at.elapsed().as_millis()).unwrap_or(u64::MAX);
        if self
            .pending
            .as_ref()
            .is_none_or(|p| p.generation != generation)
        {
            drop(lock);
            return;
        }
        let Some(pending) = self.pending.take() else {
            drop(lock);
            return;
        };
        if self.warm_windows.len() != monitors_argb.len() {
            drop(lock);
            self.deactivate_session();
            return;
        }

        let surface_started = Instant::now();
        #[allow(unused_mut)]
        let mut app = OverlayApp::new_common(
            true,
            lock,
            locale,
            source,
            &session,
            output_path,
            Vec::new(),
            windows,
            primary_height_logical,
        );
        app.hovered_monitor = pending.focus_idx;

        for (i, (slot, (meta, argb))) in self.warm_windows.iter().zip(monitors_argb).enumerate() {
            let Ok(display) = DisplaySurface::create(
                slot.window.clone(),
                meta.width_px,
                meta.height_px,
                meta.scale_factor,
            ) else {
                self.deactivate_session();
                return;
            };
            let cache = MonitorCanvasCache::from_argb_u32(meta.width_px, meta.height_px, argb);
            app.window_to_mon.insert(slot.window.id(), i);
            app.surfaces.push(MonitorSurface {
                meta,
                cache,
                window: slot.window.clone(),
                display,
                last_cursor: CursorIcon::Crosshair,
                ime_allowed: false,
                ime_level_lowered: false,
                prev_dirty_bounds: None,
                prev_unbounded_full: true,
                prev_mode_tag: 0,
            });
            app.cursor_px_per_mon.push(None);
            app.snapped_rect_per_mon.push(None);
            app.snapped_app_per_mon.push(None);
            app.snapped_window_id_per_mon.push(None);
            app.toolbar_layouts.push(ToolbarLayout::default());
            app.toolbar_keys.push(None);
        }

        if let Some((win_id, raw_x, raw_y)) = pending.last_cursor
            && let Some(&mon_idx) = app.window_to_mon.get(&win_id)
            && let Some(surf) = app.surfaces.get(mon_idx)
        {
            let win_sz = surf.window.inner_size();
            let cw = surf.cache.width_px.max(1);
            let ch = surf.cache.height_px.max(1);
            let mut px_x = raw_x;
            let mut px_y = raw_y;
            if win_sz.width > 0 && win_sz.height > 0 && (win_sz.width != cw || win_sz.height != ch)
            {
                px_x *= f64::from(cw) / f64::from(win_sz.width);
                px_y *= f64::from(ch) / f64::from(win_sz.height);
            }
            let px = PhysicalPx {
                x: px_x.round() as i32,
                y: px_y.round() as i32,
            };
            app.captured_cursor = Some((mon_idx, px));
            app.update_hover(mon_idx, px);
        } else if let Some(pt) = pending.cursor_logical
            && let Some(surf) = app.surfaces.get(pending.focus_idx)
        {
            let px = surf.meta.logical_to_local_px(pt);
            app.captured_cursor = Some((pending.focus_idx, px));
            app.update_hover(pending.focus_idx, px);
        }

        // 同步渲染 Metal 首帧后原子摘除 fast-freeze CALayer, 并在视图层切换完毕后复固主焦点窗,
        // 防止 `DisplaySurface::create` 替换 `CAMetalLayer` 后丢失键盘焦点导致 `Esc` 无响应.
        let surface_ms = u64::try_from(surface_started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let redraw_started = Instant::now();
        app.redraw_all();
        for (i, surf) in app.surfaces.iter_mut().enumerate() {
            pal::macos::detach_fast_freeze_layer(&surf.window);
            surf.display.finish_initial_reveal();
            if i == pending.focus_idx {
                pal::macos::activate_macos_overlay_window(&surf.window);
            }
        }
        let redraw_ms = u64::try_from(redraw_started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let wake_ms =
            u64::try_from(pending.trigger_started_at.elapsed().as_millis()).unwrap_or(u64::MAX);

        crate::telemetry::track(crate::telemetry::TelemetryEvent::SessionOpened {
            launch_mode: "warm",
            wake_ms,
            ipc_ms: pending.ipc_ms,
            capture_ms: Some(pending.capture_ms),
            freeze_ms: Some(pending.freeze_ms),
            prep_ms: Some(prep_ms),
            queue_wait_ms: Some(queue_wait_ms),
            surface_ms: Some(surface_ms),
            redraw_ms: Some(redraw_ms),
            monitor_count: u64::try_from(app.surfaces.len()).unwrap_or(0),
            footprint_kb: crate::perf::current_phys_footprint_kb(),
        });
        self.active_tcc_host = (pending.tcc_host_app, pending.tcc_host_path);
        self.active = Some(app);
    }
}

impl ApplicationHandler<WarmEvent> for WarmStandbyApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        autoreleasepool(|_| {
            self.prewarm_windows_from_screens(event_loop);
            if !self.listener_started {
                self.listener_started = true;
                let proxy = self.proxy.clone();
                let active_flag = self.session_active.clone();
                if start_warm_listener(WARM_IDLE_TIMEOUT_SECS, active_flag, move |cmd| {
                    let _ = proxy.send_event(WarmEvent::Command(cmd));
                })
                .is_err()
                {
                    event_loop.exit();
                    return;
                }
                // Socket 就绪后在后台预热 ScreenCaptureKit 与 `SCShareableContent` 缓存 (仅在已授权时执行, 零 TCC 弹窗).
                let first_display_id = self.warm_windows.first().map(|s| s.display_id);
                let _ = std::thread::Builder::new()
                    .name("snap-sck-warmup".to_string())
                    .spawn(move || {
                        autoreleasepool(|_| {
                            if pal::has_screen_recording_permission() {
                                pal::macos::warmup_macos_sck_capture(first_display_id);
                            }
                        });
                    });
            }
            event_loop.set_control_flow(ControlFlow::Wait);
        });
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: WarmEvent) {
        autoreleasepool(|_| match event {
            WarmEvent::Command(WarmServerCommand::Shutdown) => {
                self.deactivate_session();
                event_loop.exit();
            }
            WarmEvent::Command(WarmServerCommand::Trigger(req)) => {
                self.handle_trigger(event_loop, *req);
            }
            WarmEvent::GlobalEscape => {
                if let Some(active) = self.active.as_mut() {
                    active.handle_escape_key(event_loop);
                    self.finish_active_if_done(event_loop);
                } else if self.pending.is_some() {
                    self.deactivate_session();
                    event_loop.set_control_flow(ControlFlow::Wait);
                }
            }
            WarmEvent::PrepFailed { generation } => {
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|p| p.generation == generation)
                {
                    self.deactivate_session();
                    event_loop.set_control_flow(ControlFlow::Wait);
                }
            }
            WarmEvent::PrepReady(payload) => {
                let PrepReadyPayload {
                    generation,
                    lock,
                    session,
                    source,
                    locale,
                    output_path,
                    monitors_argb,
                    windows,
                    primary_height_logical,
                    prep_ms,
                    prep_sent_at,
                } = *payload;
                self.handle_prep_ready(
                    generation,
                    lock,
                    session,
                    source,
                    locale,
                    output_path,
                    monitors_argb,
                    windows,
                    primary_height_logical,
                    prep_ms,
                    prep_sent_at,
                );
            }
        });
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        autoreleasepool(|_| {
            if let Some(active) = self.active.as_mut() {
                ApplicationHandler::window_event(active, event_loop, window_id, event);
                self.finish_active_if_done(event_loop);
                return;
            }
            if let Some(pending) = self.pending.as_mut() {
                match event {
                    WindowEvent::KeyboardInput { event: key_ev, .. }
                        if key_ev.state == ElementState::Pressed
                            && matches!(key_ev.logical_key, Key::Named(NamedKey::Escape)) =>
                    {
                        self.deactivate_session();
                        event_loop.set_control_flow(ControlFlow::Wait);
                    }
                    WindowEvent::CursorMoved { position, .. } => {
                        pending.last_cursor = Some((window_id, position.x, position.y));
                    }
                    _ => {}
                }
            }
        });
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        autoreleasepool(|_| {
            if let Some(active) = self.active.as_mut() {
                ApplicationHandler::about_to_wait(active, event_loop);
                self.finish_active_if_done(event_loop);
            } else {
                event_loop.set_control_flow(ControlFlow::Wait);
            }
        });
    }
}

pub(super) fn run_warm_standby_server_macos() -> Result<(), String> {
    let mut builder = EventLoop::<WarmEvent>::with_user_event();
    builder
        .with_activation_policy(ActivationPolicy::Accessory)
        .with_default_menu(false);
    let event_loop = builder
        .build()
        .map_err(|e| format!("failed to build warm standby event loop: {e}"))?;
    let proxy = event_loop.create_proxy();
    let mut app = WarmStandbyApp::new(proxy);
    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("warm standby event loop failed: {e}"))?;
    app.deactivate_session();
    Ok(())
}
