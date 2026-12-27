use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Command as ProcessCommand, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};
use winit::window::{CursorIcon, Window, WindowAttributes, WindowId};

#[cfg(target_os = "macos")]
use winit::platform::macos::{
    ActivationPolicy, EventLoopBuilderExtMacOS, WindowAttributesExtMacOS,
};

use crate::compositor::{
    ActiveTool, AspectBarParams, ElementVariantHit, EmojiPickerLayoutParams, EnabledToolbarTools,
    HandleKind, MAG_PRESETS, MonitorCanvasCache, OverlayRenderState, OverlayScratch,
    SnapDetectMode, ToolbarButton, ToolbarHit, ToolbarLayout, composite_crop_rgba,
    compute_element_variant_bar, compute_hover_settings_rect, export_selection_rgba_from_cache,
    render_overlay_frame, selection_handles,
};
use crate::config::{
    CaptureHistoryEntry, CaptureMode, RuntimeSessionConfig, WindowBackgroundMode,
    execute_external_action, load_capture_history, load_config, main_config_mtime,
    record_capture_history, save_config,
};
use crate::coords::{
    CanvasLocalPt, LogicalRect, MonitorMeta, PhysicalPx, PhysicalRect, WindowInfo, hit_test_window,
};
use crate::export::{
    OutputFormat, apply_1px_border_rgba, downscale_retina_if_enabled, encode_fast_png,
    encode_standard_image, encode_with_optional_plugin,
};
use crate::export_queue::{ExportJobRequest, enqueue_export_job};
use crate::i18n::{LangPref, Locale, V4UiStrings, resolve_locale};
use crate::lock::SingleInstanceLock;
use crate::ocr::{TextLineBox, detect_text_lines_from_argb_crop};
use crate::pal::{self, CaptureErrorKind, MonitorSnapshot};
use crate::pin::{PIN_READY_TOKEN, write_pin_raw_rgba_v2};
use crate::plugin::aspect::{
    AspectRatioPreset, apply_aspect_to_rect, constrained_rect_from_drag, set_explicit_dimensions,
    swap_dimensions,
};
use crate::plugin::backdrop::{BackdropStyle, apply_backdrop_rgba};
use crate::plugin::emoji::{EMOJI_PICKER_COLS, EMOJI_PICKER_VISIBLE_ROWS, filter_unicode_emojis};
use crate::plugin::mosaic::MosaicMode;
use crate::plugin::optimize::LosslessLevel;
use crate::plugin::pixel_snap::compute_tight_content_bounds;
use crate::plugin::{
    ARROW_PALETTE, ARROW_WIDTHS, AnnotateShapeKind, ArrowStyle, COUNTER_SIZES, CanvasToolPlugin,
    DEFAULT_LOUPE_RADIUS_PT, DrawPrimitive, EMOJI_SIZES, ExportOptimizePlugin,
    HIGHLIGHT_DIM_PRESETS, HIGHLIGHT_OUTLINE_PALETTE, HIGHLIGHT_OUTLINE_WIDTHS,
    LOUPE_BORDER_WIDTHS, LOUPE_ZOOMS, LoadedPlugins, LoupeDragMode, MARKER_WIDTHS,
    MAX_HIGHLIGHT_OUTLINE_PT, MIN_HIGHLIGHT_OUTLINE_PT, MOSAIC_BLOCK_SIZES, MOSAIC_BRUSH_RADII,
    MarkerStyle, Modifiers, StickerKind, TEXT_FONT_SIZES, TextStyle, ToolEvent, ToolOutput,
};
use crate::render::DisplaySurface;
use crate::render::sketch::{
    clamp_char_boundary, hit_test_text_cursor_styled, measure_text_sticker_styled,
    text_badge_padding, text_cursor_visual_offset_styled, text_edit_box_padding,
};
use crate::scene::{CanvasBounds, SceneHistory, SelectionShape};
use crate::text::TextEngine;

const TOOLTIP_DELAY: Duration = Duration::from_millis(550);

/// 本次交互会话的 CLI 覆盖来源 (用于配置热重载时重解析预设/语言).
#[derive(Debug, Clone, Default)]
pub struct InteractiveSessionSource {
    pub preset: Option<String>,
    pub plugins: Option<String>,
    pub no_plugins: bool,
    pub lang_override: Option<LangPref>,
}

/// 交互式截图退出结果.
#[derive(Debug, Clone)]
pub enum InteractiveOutcome {
    Copied {
        width: u32,
        height: u32,
    },
    Saved {
        path: PathBuf,
        width: u32,
        height: u32,
    },
    Queued {
        path: Option<PathBuf>,
        width: u32,
        height: u32,
    },
    PickedColor {
        hex: String,
    },
    OpenSettings,
    OpenHistory,
    Pinned {
        width: u32,
        height: u32,
    },
    OcrCopied {
        chars: usize,
        lines: usize,
    },
    ScrollStarted,
    ExternalAction {
        plugin_id: String,
        message: Option<String>,
        copied_text: bool,
    },
    Cancelled,
    AlreadyRunning,
}

#[derive(Debug, Clone)]
pub struct OverlayError {
    pub code: &'static str,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq)]
enum InteractionMode {
    Hovering,
    DraggingSelection {
        monitor_idx: usize,
        start_px: PhysicalPx,
        cur_px: PhysicalPx,
    },
    Selected {
        monitor_idx: usize,
        rect: PhysicalRect,
    },
    MovingSelection {
        monitor_idx: usize,
        origin_rect: PhysicalRect,
        start_px: PhysicalPx,
    },
    ResizingSelection {
        monitor_idx: usize,
        origin_rect: PhysicalRect,
        handle: HandleKind,
        start_px: PhysicalPx,
    },
    DrawingTool {
        monitor_idx: usize,
        rect: PhysicalRect,
    },
}

#[derive(Debug, Clone)]
enum SelectDragMode {
    MovingItems {
        start_local: CanvasLocalPt,
        origins: Vec<(u64, DrawPrimitive)>,
    },
    PanningLoupeContent {
        item_id: u64,
        start_local: CanvasLocalPt,
        origin: DrawPrimitive,
        canvas_w: f32,
        canvas_h: f32,
    },
    ArrowHandle {
        item_id: u64,
        is_start: bool,
        origin: DrawPrimitive,
    },
    StickerPointerHandle {
        item_id: u64,
        origin: DrawPrimitive,
    },
    ResizeAnnotation {
        item_id: u64,
        handle: HandleKind,
        origin: DrawPrimitive,
        canvas_w: f32,
        canvas_h: f32,
    },
    Marquee {
        start_local: CanvasLocalPt,
        cur_local: CanvasLocalPt,
    },
}

#[derive(Debug, Clone)]
struct ActiveTextSession {
    item_id: Option<u64>,
    pos: CanvasLocalPt,
    text: String,
    cursor: usize,
    preedit: String,
}

#[derive(Debug, Clone, Default)]
struct EmojiPickerState {
    open: bool,
    group_idx: usize,
    scroll_row: usize,
    search_query: String,
    search_preedit: String,
    search_focused: bool,
    anchor_rect: Option<PhysicalRect>,
}

/// 多显示器脏位掩码追踪器: 拖拽/标注停留在同一块屏幕时仅标记该屏脏, 跨屏切换时同时标脏上一活跃屏,
/// 彻底避免多屏 4K 环境下每次点击/拖拽重复重绘未发生变化的副屏.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MonitorDirtyMask {
    bits: u64,
    last_active: Option<usize>,
}

impl MonitorDirtyMask {
    const fn all() -> Self {
        Self {
            bits: u64::MAX,
            last_active: None,
        }
    }

    fn mark_all(&mut self) {
        self.bits = u64::MAX;
    }

    fn mark_active(&mut self, idx: usize) {
        if let Some(prev) = self.last_active
            && prev != idx
        {
            self.bits |= 1_u64 << prev.min(63);
        }
        self.bits |= 1_u64 << idx.min(63);
        self.last_active = Some(idx);
    }

    fn take_dirty(&mut self, idx: usize) -> bool {
        let bit = 1_u64 << idx.min(63);
        let dirty = (self.bits & bit) != 0;
        self.bits &= !bit;
        dirty
    }
}

struct MonitorSurface {
    meta: MonitorMeta,
    cache: MonitorCanvasCache,
    window: Arc<Window>,
    display: DisplaySurface,
    last_cursor: CursorIcon,
    ime_allowed: bool,
    ime_level_lowered: bool,
    prev_dirty_bounds: Option<PhysicalRect>,
    prev_unbounded_full: bool,
    prev_mode_tag: u8,
}

fn pad_dirty_rect(r: PhysicalRect, pad: i32, mw: u32, mh: u32) -> PhysicalRect {
    pad_dirty_rect_xy(r, pad, pad, mw, mh)
}

fn pad_dirty_rect_xy(r: PhysicalRect, pad_x: i32, pad_y: i32, mw: u32, mh: u32) -> PhysicalRect {
    let x1 = r.x.saturating_sub(pad_x);
    let y1 = r.y.saturating_sub(pad_y);
    let x2 =
        r.x.saturating_add(i32::try_from(r.w).unwrap_or(0))
            .saturating_add(pad_x);
    let y2 =
        r.y.saturating_add(i32::try_from(r.h).unwrap_or(0))
            .saturating_add(pad_y);
    PhysicalRect {
        x: x1,
        y: y1,
        w: u32::try_from(x2.saturating_sub(x1).max(0)).unwrap_or(0),
        h: u32::try_from(y2.saturating_sub(y1).max(0)).unwrap_or(0),
    }
    .clamp_to_bounds(mw, mh)
}

#[allow(clippy::too_many_arguments)]
fn resolve_surface_dirty_rect(
    prev_mode_tag: &mut u8,
    prev_unbounded_full: &mut bool,
    prev_dirty_bounds: &mut Option<PhysicalRect>,
    cur_mode_tag: u8,
    cur_supports_dirty: bool,
    cur_bounds: Option<PhysicalRect>,
    mw: u32,
    mh: u32,
) -> Option<PhysicalRect> {
    // 只有当前帧与上一帧均处于有界脏区状态 (`!*prev_unbounded_full`) 时才能使用局部上传;
    // 刚从无界全帧 UI (如关闭 Emoji 选择器、比例下拉菜单、文字编辑、背景框、历史条) 切回时,
    // 须强制走一次干净的 `None` 全帧上传以重置三缓冲 `DrawableDirtyTracker`,
    // 避免其余交换链纹理保留旧弹窗像素并只擦除顶部导致半截残影闪烁.
    let can_use_dirty =
        cur_supports_dirty && !*prev_unbounded_full && *prev_mode_tag == cur_mode_tag;
    let dirty_rect = if can_use_dirty {
        union_dirty_rects(*prev_dirty_bounds, cur_bounds).filter(|r| {
            let area = u64::from(r.w).saturating_mul(u64::from(r.h));
            let total = u64::from(mw).saturating_mul(u64::from(mh)).max(1);
            area.saturating_mul(4) < total.saturating_mul(3)
        })
    } else {
        None
    };
    *prev_mode_tag = cur_mode_tag;
    *prev_unbounded_full = !cur_supports_dirty;
    *prev_dirty_bounds = if cur_supports_dirty { cur_bounds } else { None };
    dirty_rect
}

fn union_dirty_rects(a: Option<PhysicalRect>, b: Option<PhysicalRect>) -> Option<PhysicalRect> {
    match (a, b) {
        (Some(ra), Some(rb)) => {
            let x1 = ra.x.min(rb.x);
            let y1 = ra.y.min(rb.y);
            let ax2 = ra.x.saturating_add(i32::try_from(ra.w).unwrap_or(0));
            let ay2 = ra.y.saturating_add(i32::try_from(ra.h).unwrap_or(0));
            let bx2 = rb.x.saturating_add(i32::try_from(rb.w).unwrap_or(0));
            let by2 = rb.y.saturating_add(i32::try_from(rb.h).unwrap_or(0));
            Some(PhysicalRect {
                x: x1,
                y: y1,
                w: u32::try_from(ax2.max(bx2).saturating_sub(x1).max(0)).unwrap_or(0),
                h: u32::try_from(ay2.max(by2).saturating_sub(y1).max(0)).unwrap_or(0),
            })
        }
        (Some(r), None) | (None, Some(r)) => Some(r),
        (None, None) => None,
    }
}

type ToolbarCacheKey = (
    PhysicalRect,
    Option<ActiveTool>,
    EnabledToolbarTools,
    bool,
    usize,
    usize,
    String,
    Option<PhysicalRect>,
    bool,
    bool,
);

struct AxSnapCacheEntry {
    ts: Instant,
    pos_px: PhysicalPx,
    monitor_idx: usize,
    win_id: u32,
    hit: Option<(PhysicalRect, String)>,
    snap_wid: Option<u32>,
}

type AxSnapCache = Option<AxSnapCacheEntry>;

const MARKER_OCR_DEBOUNCE: Duration = Duration::from_millis(80);

#[derive(Clone, Copy)]
struct MarkerOcrPending {
    key: (usize, PhysicalRect),
    due: Instant,
}

type MarkerOcrRx = mpsc::Receiver<((usize, PhysicalRect), u64, Vec<TextLineBox>)>;

/// 解析本次运行是否启用真实透明实时透视叠加层 (目前仅 macOS Metal 原生通道支持透明 `CAMetalLayer` + 锁帧切换).
#[must_use]
pub(super) const fn effective_live_preview(mode: CaptureMode) -> bool {
    #[cfg(target_os = "macos")]
    {
        matches!(mode, CaptureMode::Live)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = mode;
        false
    }
}

struct OverlayApp {
    warm_mode: bool,
    is_live_preview: bool,
    frame_locked_from_live: bool,
    locked_isolated_window: Option<(u32, u32, u32, Vec<u8>)>,
    last_live_windows_poll: Instant,
    lock: Option<SingleInstanceLock>,
    locale: Locale,
    source: InteractiveSessionSource,
    config_mtime: Option<SystemTime>,
    last_config_poll: Instant,
    session: RuntimeSessionConfig,
    enabled_tools: EnabledToolbarTools,
    external_names: Vec<String>,
    output_path: Option<PathBuf>,
    monitors: Vec<MonitorSnapshot>,
    windows_z: Vec<WindowInfo>,
    primary_height_logical: f64,
    surfaces: Vec<MonitorSurface>,
    window_to_mon: HashMap<WindowId, usize>,
    mode: InteractionMode,
    hovered_monitor: usize,
    cursor_px_per_mon: Vec<Option<PhysicalPx>>,
    snapped_rect_per_mon: Vec<Option<PhysicalRect>>,
    snapped_app_per_mon: Vec<Option<String>>,
    snapped_window_id_per_mon: Vec<Option<u32>>,
    selected_window_id: Option<u32>,
    snap_detect_mode: SnapDetectMode,
    ax_trusted: Option<bool>,
    last_ax_cache: AxSnapCache,
    show_shortcut_hud: bool,
    captured_cursor: Option<(usize, PhysicalPx)>,
    show_captured_cursor: bool,
    capture_history: Vec<CaptureHistoryEntry>,
    history_cursor: Option<usize>,
    active_tool: Option<ActiveTool>,
    plugins: LoadedPlugins,
    arrow_color_idx: usize,
    arrow_width_idx: Option<usize>,
    shape_color_idx: usize,
    shape_width_idx: Option<usize>,
    marker_color_idx: usize,
    marker_width_idx: Option<usize>,
    counter_color_idx: usize,
    counter_size_idx: Option<usize>,
    text_color_idx: usize,
    text_size_idx: Option<usize>,
    sticker_color_idx: usize,
    emoji_size_idx: Option<usize>,
    emoji_picker: EmojiPickerState,
    mosaic_block_idx: Option<usize>,
    highlight_outline_color_idx: usize,
    highlight_outline_width_idx: Option<usize>,
    loupe_zoom_idx: Option<usize>,
    loupe_border_idx: Option<usize>,
    aspect_preset: AspectRatioPreset,
    aspect_menu_open: bool,
    aspect_editing_w: bool,
    aspect_editing_h: bool,
    aspect_width_input: String,
    aspect_height_input: String,
    active_text_session: Option<ActiveTextSession>,
    selection_shape: SelectionShape,
    custom_shape_text: String,
    shape_text_preedit: String,
    shape_text_editing: bool,
    magnifier_zoom_idx: usize,
    space_held: bool,
    drag_move_last_px: Option<PhysicalPx>,
    hovered_toolbar: Option<ToolbarHit>,
    tooltip_hover_since: Option<(ToolbarHit, Instant)>,
    tooltip_visible: bool,
    dragging_highlight_slider: Option<PhysicalRect>,
    history: SceneHistory,
    selected_ids: Vec<u64>,
    select_drag: Option<SelectDragMode>,
    preview_prims: Vec<DrawPrimitive>,
    modifiers: ModifiersState,
    last_click_at: Option<(Instant, PhysicalPx, usize)>,
    last_text_click: Option<(Instant, u64, PhysicalPx)>,
    last_wheel_scale: Option<(Instant, Vec<u64>)>,
    #[cfg(target_os = "macos")]
    last_focus_retry: Option<Instant>,
    toolbar_layouts: Vec<ToolbarLayout>,
    toolbar_keys: Vec<Option<ToolbarCacheKey>>,
    marker_ocr_key: Option<(usize, PhysicalRect)>,
    marker_ocr_rx: Option<MarkerOcrRx>,
    marker_ocr_pending: Option<MarkerOcrPending>,
    marker_ocr_generation: Arc<AtomicU64>,
    scratch: OverlayScratch,
    dirty_mask: MonitorDirtyMask,
    frame_perf: crate::perf::FramePerfAccumulator,
    ax_perf: crate::perf::AxPerfAccumulator,
    session_started_at: Instant,
    outcome: Result<InteractiveOutcome, OverlayError>,
    finished: bool,
}

mod actions;
mod input;
mod io_util;
mod session;
#[cfg(test)]
mod tests;
mod text_edit;
mod tools;
#[cfg(target_os = "macos")]
mod warm_macos;
#[cfg(target_os = "macos")]
pub(crate) use warm_macos::trim_macos_idle_heap as trim_warm_idle_heap;

use input::{clamp_to_canvas, cursor_for_handle};
#[cfg(test)]
pub use io_util::default_pictures_path;
use io_util::read_clipboard_text;
pub use io_util::{default_pictures_path_for, short_id, write_png_bytes};
use text_edit::*;

#[cfg(target_os = "macos")]
enum ColdOverlayEvent {
    GlobalEscape,
}

#[cfg(target_os = "macos")]
struct ColdOverlayRunner {
    app: OverlayApp,
    proxy: winit::event_loop::EventLoopProxy<ColdOverlayEvent>,
    esc_monitor: Option<pal::macos::MacosGlobalEscMonitor>,
}

#[cfg(target_os = "macos")]
impl ApplicationHandler<ColdOverlayEvent> for ColdOverlayRunner {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        ApplicationHandler::resumed(&mut self.app, event_loop);
        if self.esc_monitor.is_none() && !self.app.finished {
            let proxy = self.proxy.clone();
            self.esc_monitor = pal::macos::MacosGlobalEscMonitor::install(move || {
                let _ = proxy.send_event(ColdOverlayEvent::GlobalEscape);
            });
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: ColdOverlayEvent) {
        match event {
            ColdOverlayEvent::GlobalEscape => {
                if !self.app.finished {
                    self.app.handle_escape_key(event_loop);
                }
                if self.app.finished {
                    self.esc_monitor = None;
                }
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        ApplicationHandler::window_event(&mut self.app, event_loop, window_id, event);
        if self.app.finished {
            self.esc_monitor = None;
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        ApplicationHandler::about_to_wait(&mut self.app, event_loop);
        if self.app.finished {
            self.esc_monitor = None;
        }
    }
}

/// 启动冻结全屏交互截屏叠加层.
pub fn run_interactive_capture(
    output_path: Option<PathBuf>,
    locale: Locale,
    session: &RuntimeSessionConfig,
    source: InteractiveSessionSource,
) -> Result<InteractiveOutcome, OverlayError> {
    let lock = match SingleInstanceLock::try_acquire() {
        Ok(Some(l)) => l,
        Ok(None) => return Ok(InteractiveOutcome::AlreadyRunning),
        Err(msg) => {
            return Err(OverlayError {
                code: "LOCK_FAILED",
                message: msg,
            });
        }
    };

    let launch_started_at = Instant::now();
    let want_live = effective_live_preview(session.capture_mode);
    let (monitors, windows, primary_height_logical, capture_ms) = if want_live {
        #[cfg(target_os = "macos")]
        {
            let metas = pal::macos::query_macos_active_display_metas();
            if metas.is_empty() {
                return Err(OverlayError {
                    code: "CAPTURE_FAILED",
                    message: "no active macOS displays detected".to_string(),
                });
            }
            let primary_h = metas
                .iter()
                .find(|m| m.is_primary)
                .map_or_else(|| metas[0].height_logical, |m| m.height_logical)
                .max(1.0);
            let windows = pal::collect_window_rects_only(&metas);
            TextEngine::preload_for_locale(locale);
            let monitors = metas
                .into_iter()
                .map(|meta| MonitorSnapshot {
                    meta,
                    rgba: Vec::new(),
                })
                .collect();
            (monitors, windows, primary_h, 0_u64)
        }
        #[cfg(not(target_os = "macos"))]
        {
            unreachable!("effective_live_preview is macOS-only")
        }
    } else {
        let capture_started_at = Instant::now();
        let capture = pal::capture_all_displays_and_windows_with_preload(move || {
            TextEngine::preload_for_locale(locale);
        })
        .map_err(|e| {
            let code = match e.kind {
                CaptureErrorKind::PermissionDenied => "PERMISSION_DENIED",
                CaptureErrorKind::CaptureFailed => "CAPTURE_FAILED",
            };
            let message = if e.kind == CaptureErrorKind::PermissionDenied && locale.is_zh() {
                "缺少 macOS「屏幕录制」权限; 请前往 系统设置 -> 隐私与安全性 -> 屏幕录制 为 snap 或触发宿主授权后重试".to_string()
            } else if e.kind == CaptureErrorKind::PermissionDenied {
                "macOS Screen Recording permission required; grant access in System Settings -> Privacy & Security -> Screen Recording".to_string()
            } else {
                e.message
            };
            OverlayError { code, message }
        })?;
        let ms = u64::try_from(capture_started_at.elapsed().as_millis()).unwrap_or(u64::MAX);
        (
            capture.monitors,
            capture.windows,
            capture.primary_height_logical,
            ms,
        )
    };

    crate::telemetry::track(crate::telemetry::TelemetryEvent::SessionOpened {
        launch_mode: if want_live { "cold_live" } else { "cold" },
        wake_ms: u64::try_from(launch_started_at.elapsed().as_millis()).unwrap_or(u64::MAX),
        ipc_ms: None,
        capture_ms: Some(capture_ms),
        freeze_ms: None,
        prep_ms: None,
        queue_wait_ms: None,
        surface_ms: None,
        redraw_ms: None,
        monitor_count: u64::try_from(monitors.len()).unwrap_or(0),
        footprint_kb: crate::perf::current_phys_footprint_kb(),
    });

    #[allow(unused_mut)]
    let mut app = OverlayApp::new_common(
        false,
        Some(lock),
        locale,
        source,
        session,
        output_path,
        monitors,
        windows,
        primary_height_logical,
    );
    app.is_live_preview = want_live;

    #[cfg(target_os = "macos")]
    {
        let mut builder = EventLoop::<ColdOverlayEvent>::with_user_event();
        builder
            .with_activation_policy(ActivationPolicy::Accessory)
            .with_default_menu(false);
        let event_loop = builder.build().map_err(|e| OverlayError {
            code: "EVENT_LOOP_FAILED",
            message: e.to_string(),
        })?;
        let proxy = event_loop.create_proxy();
        let mut runner = ColdOverlayRunner {
            app,
            proxy,
            esc_monitor: None,
        };
        event_loop.run_app(&mut runner).map_err(|e| OverlayError {
            code: "EVENT_LOOP_FAILED",
            message: e.to_string(),
        })?;
        runner.esc_monitor = None;
        runner.app.release_instance_lock();
        runner.app.outcome
    }

    #[cfg(not(target_os = "macos"))]
    {
        let event_loop = EventLoop::builder().build().map_err(|e| OverlayError {
            code: "EVENT_LOOP_FAILED",
            message: e.to_string(),
        })?;
        event_loop.run_app(&mut app).map_err(|e| OverlayError {
            code: "EVENT_LOOP_FAILED",
            message: e.to_string(),
        })?;
        app.release_instance_lock();
        app.outcome
    }
}

/// 启动轻量热待机服务 (`snap _warm`): 预连接 WindowServer 并保留隐藏全屏窗口,
/// 空闲时 0% CPU 且零 4K 像素缓存, 快捷键触发 `<= 30ms` 零拷贝显露冻结全屏, 30 分钟空闲自动退出.
#[cfg(target_os = "macos")]
pub fn run_warm_standby_server() -> Result<(), String> {
    warm_macos::run_warm_standby_server_macos()
}

#[cfg(not(target_os = "macos"))]
pub fn run_warm_standby_server() -> Result<(), String> {
    Ok(())
}

fn crop_argb_rect_to_rgba(
    cache: &MonitorCanvasCache,
    rect: PhysicalRect,
) -> (PhysicalRect, Vec<u8>) {
    let clamped = rect.clamp_to_bounds(cache.width_px, cache.height_px);
    if clamped.w == 0 || clamped.h == 0 {
        return (clamped, Vec::new());
    }
    let mut crop_rgba = vec![0_u8; (clamped.w as usize) * (clamped.h as usize) * 4];
    let stride = cache.width_px as usize;
    for row in 0..(clamped.h as usize) {
        let src_start = ((clamped.y as usize) + row) * stride + (clamped.x as usize);
        let src_row = &cache.orig_argb[src_start..src_start + (clamped.w as usize)];
        let dst_row =
            &mut crop_rgba[row * (clamped.w as usize) * 4..(row + 1) * (clamped.w as usize) * 4];
        for (dst, &px) in dst_row
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(src_row.iter())
        {
            dst[0] = ((px >> 16) & 0xff) as u8;
            dst[1] = ((px >> 8) & 0xff) as u8;
            dst[2] = (px & 0xff) as u8;
            dst[3] = 255;
        }
    }
    (clamped, crop_rgba)
}

fn encode_interactive_export(
    width: u32,
    height: u32,
    rgba: &[u8],
    format: OutputFormat,
    optimizer: Option<&crate::plugin::OptimizePlugin>,
) -> Result<Vec<u8>, String> {
    if let Some(plugin) = optimizer {
        plugin.encode_explicit_action(width, height, rgba, format)
    } else {
        encode_standard_image(width, height, rgba, format)
    }
}
