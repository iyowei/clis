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
    CaptureHistoryEntry, RuntimeSessionConfig, WindowBackgroundMode, execute_external_action,
    load_capture_history, load_config, main_config_mtime, record_capture_history, save_config,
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
    HIGHLIGHT_DIM_PRESETS, LOUPE_BORDER_WIDTHS, LOUPE_ZOOMS, LoadedPlugins, LoupeDragMode,
    MARKER_WIDTHS, MOSAIC_BLOCK_SIZES, MOSAIC_BRUSH_RADII, Modifiers, StickerKind, TEXT_FONT_SIZES,
    ToolEvent, ToolOutput,
};
use crate::render::DisplaySurface;
use crate::render::sketch::{
    clamp_char_boundary, hit_test_text_cursor, measure_text_sticker, text_cursor_visual_offset,
    text_edit_box_padding,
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

struct OverlayApp {
    warm_mode: bool,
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
    outcome: Result<InteractiveOutcome, OverlayError>,
    finished: bool,
}

impl OverlayApp {
    fn current_modifiers(&self) -> Modifiers {
        Modifiers {
            shift: self.modifiers.shift_key(),
            cmd_or_ctrl: self.modifiers.super_key() || self.modifiers.control_key(),
            alt: self.modifiers.alt_key(),
        }
    }

    fn selected_monitor_and_rect(&self) -> Option<(usize, PhysicalRect)> {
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

    fn sync_tool_scale(&mut self, monitor_idx: usize) {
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

    fn poll_and_reload_config(&mut self, force: bool) {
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

    fn set_hovered_toolbar(&mut self, next: Option<ToolbarHit>) {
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

    fn request_redraw_all(&mut self) {
        for i in 0..self.surfaces.len() {
            self.update_cursor_icon(i);
            self.surfaces[i].window.request_redraw();
        }
    }

    fn captured_cursor_on_monitor(&self, mon_idx: usize) -> Option<PhysicalPx> {
        if self.show_captured_cursor {
            self.captured_cursor
                .and_then(|(m, px)| (m == mon_idx).then_some(px))
        } else {
            None
        }
    }

    fn captured_cursor_for_selection(
        &self,
        mon_idx: usize,
        sel: PhysicalRect,
    ) -> Option<CanvasLocalPt> {
        self.captured_cursor_on_monitor(mon_idx)
            .filter(|&px| sel.contains(px))
            .map(|px| sel.to_canvas_local(px))
    }

    fn record_selection_history(&self, mon_idx: usize, sel: PhysicalRect) {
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

    fn apply_history_entry(&mut self, entry_idx: usize) -> bool {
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

    fn nudge_cursor_by_1px(&mut self, idx: usize, dx: i32, dy: i32) {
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

    fn update_hover(&mut self, monitor_idx: usize, pos_px: PhysicalPx) {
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
            (entry.monitor_idx == monitor_idx
                && (entry.ts.elapsed() < Duration::from_millis(16)
                    || ((entry.pos_px.x - pos_px.x).abs() < 2
                        && (entry.pos_px.y - pos_px.y).abs() < 2)))
                .then(|| (entry.win_id, entry.hit.clone(), entry.snap_wid))
        });

        let mut fresh_ax_cache: Option<AxSnapCacheEntry> = None;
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
                        let is_whole = el_hit.is_none();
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

    fn has_active_preedit(&self) -> bool {
        self.active_text_session
            .as_ref()
            .is_some_and(|ts| !ts.preedit.is_empty())
            || !self.shape_text_preedit.is_empty()
            || !self.emoji_picker.search_preedit.is_empty()
    }

    fn sync_ime_state(&mut self) {
        let want_ime = self.active_text_session.is_some()
            || self.shape_text_editing
            || (self.emoji_picker.open && self.emoji_picker.search_focused);
        let selected_rect = self.selected_monitor_and_rect();
        let focus_mon = selected_rect.map_or(self.hovered_monitor, |(m, _)| m);
        let text_font_px_opt = self.plugins.text.as_ref().map(|p| p.font_px());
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
                    let (cx_off, cy_off) = text_cursor_visual_offset(&ts.text, ts.cursor, font_px);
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

    fn update_cursor_icon(&mut self, idx: usize) {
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

    fn redraw_dirty_monitors(&mut self) {
        for i in 0..self.surfaces.len() {
            if self.dirty_mask.take_dirty(i) {
                self.redraw_monitor(i);
                self.update_cursor_icon(i);
            }
        }
        self.sync_ime_state();
    }

    fn redraw_active_monitor(&mut self, idx: usize) {
        self.dirty_mask.mark_active(idx);
        self.redraw_dirty_monitors();
    }

    fn redraw_all(&mut self) {
        self.dirty_mask.mark_all();
        self.redraw_dirty_monitors();
    }

    fn redraw_monitor(&mut self, idx: usize) {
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

        let cache = &surf.cache;
        let scratch = &mut self.scratch;
        let _ = surf
            .display
            .render_frame_dirty(mw, mh, dirty_rect, |buffer| {
                render_overlay_frame(buffer, cache, &state, scratch);
            });
    }

    fn copy_hovered_color_and_finish(&mut self, event_loop: &ActiveEventLoop) {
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

    /// 统一「截取 → 标注 → 1px边框 → 背景美化」输出管线 (全选/Pin/快速捕捉/外部动作共享).
    fn compose_final_export_rgba(
        &self,
        mon_idx: usize,
        sel: PhysicalRect,
    ) -> Option<(u32, u32, Vec<u8>)> {
        let captured_cursor = self.captured_cursor_for_selection(mon_idx, sel);
        let surf = self.surfaces.get(mon_idx)?;
        let scale = surf.meta.scale_factor as f32;

        let (mut raw_w, mut raw_h, mut raw_rgba) = if let Some(wid) = self.selected_window_id
            && self.session.window_background == WindowBackgroundMode::Transparent
            && matches!(self.selection_shape, SelectionShape::Rect)
            && let Some((ww, wh, mut win_rgba)) = pal::capture_isolated_window(wid)
            && ww > 0
            && wh > 0
        {
            if (ww == sel.w && wh == sel.h)
                || (self.history.items().is_empty() && captured_cursor.is_none())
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

    fn ensure_ax_trusted(&mut self) -> bool {
        *self
            .ax_trusted
            .get_or_insert_with(pal::has_accessibility_permission)
    }

    /// 立即释放交互单实例锁, 确保导出压缩 / OCR / 贴图 / 设置交接等后台收尾动作绝不阻塞下一次快捷键唤醒,
    /// 也避免下一次快捷键抢占误杀正在收尾的导出进程.
    fn release_instance_lock(&mut self) {
        let _ = self.lock.take();
    }

    /// 显式释放本轮交互会话持有的全部大像素缓冲 (`MonitorCanvasCache` / `MetalSurface` / 窗口列表 / OCR 缓存 / scratch),
    /// 确保热待机会话一结束即刻归还全部内存与 GPU 资源.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn release_session_buffers(&mut self) {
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
        self.invalidate_marker_ocr();
        self.toolbar_layouts.clear();
        self.toolbar_keys.clear();
        self.preview_prims.clear();
        self.selected_ids.clear();
        self.scratch = OverlayScratch::default();
    }

    fn finish_session(&mut self, event_loop: &ActiveEventLoop) {
        self.finished = true;
        if !self.warm_mode {
            event_loop.exit();
        }
    }

    fn record_interactive_history(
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

    fn hide_all_overlay_windows(&mut self) {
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

    fn export_and_finish(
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
        let Some((raw_w, raw_h, raw_rgba)) = self.compose_final_export_rgba(mon_idx, sel) else {
            return;
        };
        let Some(scale_factor) = self.surfaces.get(mon_idx).map(|s| s.meta.scale_factor) else {
            return;
        };
        self.hide_all_overlay_windows();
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

        if save_to_disk || self.output_path.is_some() {
            let target = self
                .output_path
                .clone()
                .unwrap_or_else(|| default_pictures_path_for(format));
            match write_png_bytes(&target, &encoded_bytes) {
                Ok(()) => {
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

    fn spawn_pin_helper(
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

        if let Ok(mut child) = cmd.spawn() {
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
        }
        Ok(())
    }

    fn execute_quick_capture_and_finish(&mut self, event_loop: &ActiveEventLoop) {
        let Some((mon_idx, sel)) = self.selected_monitor_and_rect() else {
            return;
        };
        self.record_selection_history(mon_idx, sel);
        let Some((raw_w, raw_h, raw_rgba)) = self.compose_final_export_rgba(mon_idx, sel) else {
            return;
        };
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
        if do_copy {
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
                    match encode_with_optional_plugin(w, h, &rgba, format, plugin_ref) {
                        Ok(b) => b,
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

    fn pin_and_finish(&mut self, event_loop: &ActiveEventLoop) {
        self.commit_active_text_session();
        self.commit_aspect_field_edit();
        let Some((mon_idx, sel)) = self.selected_monitor_and_rect() else {
            return;
        };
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

    fn ocr_and_finish(&mut self, event_loop: &ActiveEventLoop) {
        self.commit_active_text_session();
        let Some((mon_idx, sel)) = self.selected_monitor_and_rect() else {
            return;
        };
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
        match crate::ocr::recognize_text_local(w, h, &rgba, self.locale) {
            Ok(text) => {
                let chars = text.chars().count();
                let lines = if text.is_empty() {
                    0
                } else {
                    text.lines().count()
                };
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
                self.outcome = Err(OverlayError {
                    code: "OCR_FAILED",
                    message: msg,
                });
            }
        }
        self.finish_session(event_loop);
    }

    fn scroll_and_finish(&mut self, event_loop: &ActiveEventLoop) {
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

    fn open_settings_and_finish(&mut self, event_loop: &ActiveEventLoop) {
        self.release_instance_lock();
        self.outcome = Ok(InteractiveOutcome::OpenSettings);
        self.finish_session(event_loop);
    }

    fn open_history_and_finish(&mut self, event_loop: &ActiveEventLoop) {
        self.release_instance_lock();
        self.outcome = Ok(InteractiveOutcome::OpenHistory);
        self.finish_session(event_loop);
    }

    fn external_and_finish(&mut self, ext_idx: usize, event_loop: &ActiveEventLoop) {
        let Some(manifest) = self.plugins.external_actions.get(ext_idx).cloned() else {
            return;
        };
        let Some((mon_idx, sel)) = self.selected_monitor_and_rect() else {
            return;
        };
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
            file.write_all(&png_bytes)
                .map_err(|e| format!("failed to write temp file {}: {e}", tmp.display()))
        };
        if let Err(msg) = write_tmp() {
            self.outcome = Err(OverlayError {
                code: "EXPORT_FAILED",
                message: msg,
            });
            self.finish_session(event_loop);
            return;
        }
        let res = execute_external_action(&manifest, &tmp, w, h, self.locale);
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

    fn handle_escape_key(&mut self, event_loop: &ActiveEventLoop) {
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

    fn cancel_and_exit(&mut self, event_loop: &ActiveEventLoop) {
        self.release_instance_lock();
        self.outcome = Ok(InteractiveOutcome::Cancelled);
        self.finish_session(event_loop);
    }

    fn reset_tool_state(&mut self) {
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

    fn commit_active_text_session(&mut self) {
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
            let new_ids = self.history.push_op(op);
            self.selected_ids = new_ids;
        }
    }

    fn deactivate_tool(&mut self) {
        self.active_tool = None;
        self.selected_ids.clear();
        self.reset_tool_state();
    }

    fn reset_to_hovering(&mut self) {
        self.mode = InteractionMode::Hovering;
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

    fn toggle_tool(&mut self, tool: ActiveTool) {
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

    fn restyle_selected_arrows(&mut self) {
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

    fn restyle_selected_shapes(&mut self) {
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

    fn restyle_selected_texts(&mut self) {
        let Some(tp) = self.plugins.text.as_ref() else {
            return;
        };
        if self.selected_ids.is_empty() {
            return;
        }
        let editing_id = self.active_text_session.as_ref().and_then(|ts| ts.item_id);
        let color = tp.color;
        let font_px = tp.font_px();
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
                };
                edits.push((item.id, item.primitive.clone(), after));
            }
        }
        self.history.commit_replace(edits);
    }

    fn hit_test_active_text(&self, local_pt: CanvasLocalPt, tol: f32) -> bool {
        let Some(ts) = self.active_text_session.as_ref() else {
            return false;
        };
        let font_px = self
            .plugins
            .text
            .as_ref()
            .map_or(24.0, crate::plugin::TextAnnotatePlugin::font_px);
        let (pad_x, pad_y) = text_edit_box_padding(font_px);
        let combined = compose_text_with_preedit(&ts.text, ts.cursor, &ts.preedit);
        let (tw, th) = if combined.is_empty() {
            let ph = V4UiStrings::for_locale(self.locale).text_placeholder;
            let (pw, ph_h) = measure_text_sticker(ph, font_px);
            (pw.max(font_px * 3.0), ph_h)
        } else {
            measure_text_sticker(&combined, font_px)
        };
        local_pt.x >= ts.pos.x - pad_x - tol
            && local_pt.x <= ts.pos.x + tw + pad_x + tol
            && local_pt.y >= ts.pos.y - pad_y - tol
            && local_pt.y <= ts.pos.y + th + pad_y + tol
    }

    fn is_double_click_on_text(&mut self, item_id: u64, pos: PhysicalPx) -> bool {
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

    fn open_text_item_for_editing(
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
        } = &item.primitive
        else {
            return false;
        };
        let tpos = *tpos;
        let text = text.clone();
        let color = *color;
        let font_px = *font_px;
        let Some(tp) = self.plugins.text.as_mut() else {
            return false;
        };
        tp.font_pt = (font_px / scale.max(1.0)).clamp(12.0, 72.0);
        tp.color = color;
        if let Some(c_idx) = ARROW_PALETTE.iter().position(|c| *c == color) {
            self.text_color_idx = c_idx;
        }
        let cursor = click_local.map_or(text.len(), |pt| {
            hit_test_text_cursor(&text, tpos, font_px, pt)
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

    fn restyle_selected_callouts(&mut self) {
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

    fn restyle_selected_emojis(&mut self) {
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

    fn restyle_selected_emojis_glyph(&mut self, next_emoji: &str) {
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
    fn apply_element_variant(&mut self, variant: ElementVariantHit) {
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

    fn restyle_selected_loupes(&mut self, update_zoom: bool, update_border: bool) {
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

    fn restyle_selected_highlights(&mut self) {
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
                };
                edits.push((item.id, item.primitive.clone(), after));
            }
        }
        self.history.commit_replace(edits);
    }

    fn restyle_selected_markers(&mut self, update_width: bool) {
        let Some(marker) = self.plugins.marker.as_ref() else {
            return;
        };
        if self.selected_ids.is_empty() {
            return;
        }
        let color = marker.color;
        let next_width_px = marker.width_px();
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
                };
                edits.push((item.id, item.primitive.clone(), after));
            }
        }
        self.history.commit_replace(edits);
    }

    fn restyle_selected_counters(&mut self) {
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

    fn apply_pixel_snap(&mut self) {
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

    fn invalidate_marker_ocr(&mut self) {
        self.marker_ocr_generation.fetch_add(1, Ordering::AcqRel);
        self.marker_ocr_key = None;
        self.marker_ocr_pending = None;
        // 保留 marker_ocr_rx 作为单飞行哨兵: 仍在运行的旧 worker 结果到达后会被丢弃,
        // 期间新请求只排队最新选区, 不再并发 spawn 更多 Vision OCR 线程.
        if let Some(marker) = self.plugins.marker.as_mut() {
            marker.clear_text_lines();
        }
    }

    fn on_selection_changed(&mut self) {
        self.invalidate_marker_ocr();
        if self.active_tool == Some(ActiveTool::Marker) {
            self.ensure_marker_text_lines();
        }
    }

    fn ensure_marker_text_lines(&mut self) {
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

    fn start_marker_ocr_worker(&mut self) {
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
            let lines = detect_text_lines_from_argb_crop(&orig_argb, stride_px, key.1, locale);
            if generation.load(Ordering::Acquire) != token {
                return;
            }
            let _ = tx.send((key, token, lines));
        });
    }

    fn poll_marker_ocr(&mut self) {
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

    fn hovered_marker_line_for_monitor(&self, idx: usize) -> Option<CanvasBounds> {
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

    fn commit_aspect_field_edit(&mut self) {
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
    fn hit_test_interactive_annotation(&self, local_pt: CanvasLocalPt, tol: f32) -> Option<u64> {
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

    fn keep_active_text_in_canvas(&mut self, include_placeholder: bool) {
        let Some((idx, rect)) = self.selected_monitor_and_rect() else {
            return;
        };
        let scale = self
            .surfaces
            .get(idx)
            .map_or(1.0, |s| s.meta.scale_factor as f32);
        let font_px = self.plugins.text.as_ref().map_or(
            24.0 * scale.max(1.0),
            crate::plugin::TextAnnotatePlugin::font_px,
        );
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
                rect.w as f32,
                rect.h as f32,
                scale,
            );
        }
    }

    fn begin_annotation_selection(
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

    fn handle_toolbar_hit(&mut self, hit: ToolbarHit, event_loop: &ActiveEventLoop) {
        if !matches!(
            hit,
            ToolbarHit::ToolColor(_)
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
    fn dispatch_tool_event(&mut self, event: ToolEvent) -> bool {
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

    fn find_loupe_at(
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

    fn find_arrow_handle_at(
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

    fn find_sticker_pointer_handle_at(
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

    fn update_highlight_slider_at(&mut self, slider_rect: PhysicalRect, pos: PhysicalPx) {
        let pad = (7.0 * self.selected_monitor_scale()) as i32;
        let x0 = slider_rect.x + pad;
        let span = (i32::try_from(slider_rect.w).unwrap_or(1) - pad * 2).max(8);
        let frac = (f32::from((pos.x - x0) as i16) / (span as f32)).clamp(0.0, 1.0);
        if let Some(highlight) = self.plugins.highlight.as_mut() {
            highlight.set_corner_radius_pt(frac * 36.0);
            self.restyle_selected_highlights();
        }
    }

    fn selected_monitor_scale(&self) -> f32 {
        self.selected_monitor_and_rect()
            .and_then(|(idx, _)| self.surfaces.get(idx))
            .map_or(1.0, |s| s.meta.scale_factor as f32)
    }

    fn find_annotation_resize_handle_at(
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

    fn handle_left_press(&mut self, idx: usize, pos: PhysicalPx, event_loop: &ActiveEventLoop) {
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
                            let font_px = self
                                .plugins
                                .text
                                .as_ref()
                                .map_or(24.0, crate::plugin::TextAnnotatePlugin::font_px);
                            if let Some(ts) = self.active_text_session.as_mut() {
                                ts.preedit.clear();
                                ts.cursor =
                                    hit_test_text_cursor(&ts.text, ts.pos, font_px, local_pt);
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

    fn handle_pointer_move(&mut self, idx: usize, pos: PhysicalPx) {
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

    fn handle_left_release(&mut self, idx: usize, pos: PhysicalPx, event_loop: &ActiveEventLoop) {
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
                    self.selected_window_id = self.snapped_window_id_per_mon[idx];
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

    fn handle_mouse_wheel(&mut self, idx: usize, delta: MouseScrollDelta) {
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
                            let combined =
                                compose_text_with_preedit(&ts.text, ts.cursor, &ts.preedit);
                            let (ow, oh) = measure_text_sticker(&combined, old_px);
                            let (nw, nh) = measure_text_sticker(&combined, new_px);
                            ts.pos.x = (ts.pos.x + (ow - nw) * 0.5).clamp(0.0, (cw - nw).max(0.0));
                            ts.pos.y = (ts.pos.y + (oh - nh) * 0.5).clamp(0.0, (ch - nh).max(0.0));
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
                if let Some(highlight) = self.plugins.highlight.as_mut() {
                    if adjust_radius {
                        let next_rad = highlight.corner_radius_pt + dy * 1.8;
                        highlight.set_corner_radius_pt(next_rad);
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

fn clamp_to_canvas(rect: PhysicalRect, pos: PhysicalPx) -> CanvasLocalPt {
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

fn cursor_for_handle(handle: HandleKind) -> CursorIcon {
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
                .with_transparent(false)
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
            pal::macos::prepare_macos_overlay_window(
                &window,
                snap.meta.display_id,
                mon_rect,
                self.primary_height_logical,
                snap.meta.scale_factor,
            );

            let display = match DisplaySurface::create(
                window.clone(),
                snap.meta.width_px,
                snap.meta.height_px,
                snap.meta.scale_factor,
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
            let cache = MonitorCanvasCache::from_snapshot(&snap);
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
            self.captured_cursor = Some((focus_idx, px));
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
                    let font_px = self
                        .plugins
                        .text
                        .as_ref()
                        .map_or(24.0, crate::plugin::TextAnnotatePlugin::font_px);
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
                        self.export_and_finish(
                            event_loop,
                            shift,
                            self.modifiers.alt_key() && self.plugins.optimize.is_some(),
                        );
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
                                if let Some(surf) = self.surfaces.get(target_mon) {
                                    let rect = PhysicalRect {
                                        x: 0,
                                        y: 0,
                                        w: surf.cache.width_px,
                                        h: surf.cache.height_px,
                                    };
                                    self.hovered_monitor = target_mon;
                                    self.history_cursor = None;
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

fn is_backspace_key(key_ev: &winit::event::KeyEvent) -> bool {
    matches!(key_ev.logical_key, Key::Named(NamedKey::Backspace))
        || matches!(key_ev.physical_key, PhysicalKey::Code(KeyCode::Backspace))
}

fn is_forward_delete_key(key_ev: &winit::event::KeyEvent) -> bool {
    matches!(key_ev.logical_key, Key::Named(NamedKey::Delete))
        || matches!(key_ev.physical_key, PhysicalKey::Code(KeyCode::Delete))
}

fn is_delete_key(key_ev: &winit::event::KeyEvent) -> bool {
    is_backspace_key(key_ev) || is_forward_delete_key(key_ev)
}

fn compose_text_with_preedit(text: &str, cursor: usize, preedit: &str) -> String {
    if preedit.is_empty() {
        return text.to_string();
    }
    let cur = clamp_char_boundary(text, cursor);
    let mut out = String::with_capacity(text.len() + preedit.len());
    out.push_str(&text[..cur]);
    out.push_str(preedit);
    out.push_str(&text[cur..]);
    out
}

/// 将编辑中文字左上角坐标夹紧在选区画布内, 确保占位提示、光标与输入文本不越过虚线选区框线被裁切.
#[allow(clippy::too_many_arguments)]
fn clamp_text_pos_in_canvas(
    pos: CanvasLocalPt,
    text: &str,
    cursor: usize,
    preedit: &str,
    placeholder: &str,
    font_px: f32,
    canvas_w: f32,
    canvas_h: f32,
    scale: f32,
) -> CanvasLocalPt {
    let s = scale.max(1.0);
    let (pad_x, pad_y) = text_edit_box_padding(font_px);
    let margin_x = (pad_x + 4.0 * s).min(canvas_w * 0.25).max(0.0);
    let margin_y = (pad_y + 4.0 * s).min(canvas_h * 0.25).max(0.0);
    let combined = compose_text_with_preedit(text, cursor, preedit);
    let measure_str = if combined.is_empty() {
        placeholder
    } else {
        combined.as_str()
    };
    let (content_w, content_h) = if measure_str.is_empty() {
        (4.0 * s, (font_px * 1.24).max(16.0))
    } else {
        let (w, h) = measure_text_sticker(measure_str, font_px);
        (w + 8.0 * s, h)
    };
    let max_x = (canvas_w - content_w - margin_x).max(margin_x);
    let max_y = (canvas_h - content_h - margin_y).max(margin_y);
    CanvasLocalPt {
        x: pos.x.clamp(margin_x, max_x),
        y: pos.y.clamp(margin_y, max_y),
    }
}

/// 跨工具统一元素命中检测纯函数 (按顶层到底层优先前景元素, 再回退高亮框边框/全区).
fn hit_test_interactive_items(
    items: &[crate::scene::AnnotationItem],
    local_pt: CanvasLocalPt,
    tol: f32,
    marker_tight_tol: f32,
    editing_id: Option<u64>,
    skip_mosaic_brush_stroke: bool,
    highlight_full_area: bool,
) -> Option<u64> {
    if let Some(it) = items.iter().rev().find(|it| {
        if editing_id == Some(it.id) {
            return false;
        }
        if matches!(it.primitive, DrawPrimitive::SpotlightHighlight { .. }) {
            return false;
        }
        if skip_mosaic_brush_stroke && matches!(it.primitive, DrawPrimitive::PixelateStroke { .. })
        {
            return false;
        }
        let item_tol = if matches!(it.primitive, DrawPrimitive::MarkerStroke { .. }) {
            marker_tight_tol
        } else {
            tol
        };
        it.primitive.hit_test(local_pt, item_tol)
    }) {
        return Some(it.id);
    }

    items
        .iter()
        .rev()
        .find(|it| {
            let DrawPrimitive::SpotlightHighlight { x, y, w, h, .. } = it.primitive else {
                return false;
            };
            if highlight_full_area || w < 48.0 || h < 48.0 {
                return it.primitive.hit_test(local_pt, tol);
            }
            let reach = tol.max(10.0);
            let outer = local_pt.x >= x - reach
                && local_pt.x <= x + w + reach
                && local_pt.y >= y - reach
                && local_pt.y <= y + h + reach;
            let inner = local_pt.x >= x + reach
                && local_pt.x <= x + w - reach
                && local_pt.y >= y + reach
                && local_pt.y <= y + h - reach;
            outer && !inner
        })
        .map(|it| it.id)
}

/// 在光标字节偏移处插入文本 (按字符上限截断, 过滤控制字符与 macOS PUA 功能键码点).
fn insert_text_at_cursor(
    text: &mut String,
    cursor: &mut usize,
    raw: &str,
    max_chars: usize,
    allow_newline: bool,
) -> bool {
    let cur = clamp_char_boundary(text, *cursor);
    *cursor = cur;
    let mut existing = text.chars().count();
    let mut buf = String::new();
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if existing >= max_chars {
            break;
        }
        let normalized = if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                let _ = chars.next();
            }
            if allow_newline { '\n' } else { continue }
        } else {
            ch
        };
        let is_pua_fn = ('\u{F700}'..='\u{F8FF}').contains(&normalized);
        if (!normalized.is_control() && !is_pua_fn) || (allow_newline && normalized == '\n') {
            buf.push(normalized);
            existing += 1;
        }
    }
    if buf.is_empty() {
        return false;
    }
    text.insert_str(cur, &buf);
    *cursor = cur + buf.len();
    true
}

/// 在光标处执行向左退格: 普通退格删前 1 个字符, `Cmd+Backspace` 删除当前行内光标前内容 (若在行首则删前一个换行符).
fn backspace_at_cursor(text: &mut String, cursor: &mut usize, cmd: bool) -> bool {
    let cur = clamp_char_boundary(text, *cursor);
    *cursor = cur;
    if cur == 0 {
        return false;
    }
    if cmd {
        let line_start = text[..cur].rfind('\n').map_or(0, |nl| nl + 1);
        let del_start = if line_start < cur {
            line_start
        } else {
            cur - 1
        };
        text.drain(del_start..cur);
        *cursor = del_start;
        return true;
    }
    let Some((prev_idx, _)) = text[..cur].char_indices().next_back() else {
        return false;
    };
    text.drain(prev_idx..cur);
    *cursor = prev_idx;
    true
}

/// 在光标处执行向前删除 (`Fn+Delete`): 删除光标右侧 1 个字符.
fn delete_forward_at_cursor(text: &mut String, cursor: &mut usize) -> bool {
    let cur = clamp_char_boundary(text, *cursor);
    *cursor = cur;
    let Some(ch) = text[cur..].chars().next() else {
        return false;
    };
    text.drain(cur..(cur + ch.len_utf8()));
    true
}

fn char_jump_class(ch: char) -> u8 {
    if ch == '\n' {
        0
    } else if ch.is_whitespace() {
        1
    } else if ch.is_ascii_alphanumeric() || ch == '_' {
        2
    } else if ch.is_ascii_punctuation() {
        3
    } else {
        4
    }
}

/// 水平移动光标: 普通按字符, `word_jump` (`Option`) 按词类边界, `line_edge` (`Cmd` / `Home` / `End`) 跳当前行首/行尾.
fn move_cursor_horizontal(
    text: &str,
    cursor: &mut usize,
    right: bool,
    line_edge: bool,
    word_jump: bool,
) -> bool {
    let cur = clamp_char_boundary(text, *cursor);
    let next = if line_edge {
        if right {
            text[cur..].find('\n').map_or(text.len(), |off| cur + off)
        } else {
            text[..cur].rfind('\n').map_or(0, |nl| nl + 1)
        }
    } else if word_jump {
        if right {
            let mut pos = cur;
            while let Some(ch) = text[pos..].chars().next() {
                if ch == '\n' {
                    if pos == cur {
                        pos += 1;
                    }
                    break;
                }
                if ch.is_whitespace() {
                    pos += ch.len_utf8();
                } else {
                    break;
                }
            }
            if let Some(first) = text[pos..].chars().next()
                && first != '\n'
            {
                let cls = char_jump_class(first);
                while let Some(ch) = text[pos..].chars().next() {
                    if char_jump_class(ch) != cls {
                        break;
                    }
                    pos += ch.len_utf8();
                }
            }
            pos
        } else {
            let mut pos = cur;
            while let Some((idx, ch)) = text[..pos].char_indices().next_back() {
                if ch == '\n' {
                    if pos == cur {
                        pos = idx;
                    }
                    break;
                }
                if ch.is_whitespace() {
                    pos = idx;
                } else {
                    break;
                }
            }
            if let Some((_, last)) = text[..pos].char_indices().next_back()
                && last != '\n'
            {
                let cls = char_jump_class(last);
                while let Some((idx, ch)) = text[..pos].char_indices().next_back() {
                    if char_jump_class(ch) != cls {
                        break;
                    }
                    pos = idx;
                }
            }
            pos
        }
    } else if right {
        text[cur..]
            .chars()
            .next()
            .map_or(text.len(), |ch| cur + ch.len_utf8())
    } else {
        text[..cur].char_indices().next_back().map_or(0, |(i, _)| i)
    };
    *cursor = next;
    next != cur
}

/// 垂直移动光标: 普通按相邻行保持视觉 X 对齐 (首行向上到文首, 末行向下到文尾), `doc_edge` (`Cmd`) 跳全文首/尾.
fn move_cursor_vertical(
    text: &str,
    cursor: &mut usize,
    down: bool,
    font_px: f32,
    doc_edge: bool,
) -> bool {
    let cur = clamp_char_boundary(text, *cursor);
    let next = if doc_edge {
        if down { text.len() } else { 0 }
    } else {
        let cur_line = text[..cur].matches('\n').count();
        let total_lines = text.matches('\n').count() + 1;
        let line_h = (font_px * 1.24).max(16.0);
        let (cur_x, _) = text_cursor_visual_offset(text, cur, font_px);
        if !down {
            if cur_line == 0 {
                0
            } else {
                let target_y = ((cur_line - 1) as f32 + 0.5) * line_h;
                hit_test_text_cursor(
                    text,
                    CanvasLocalPt { x: 0.0, y: 0.0 },
                    font_px,
                    CanvasLocalPt {
                        x: cur_x,
                        y: target_y,
                    },
                )
            }
        } else if cur_line + 1 >= total_lines {
            text.len()
        } else {
            let target_y = ((cur_line + 1) as f32 + 0.5) * line_h;
            hit_test_text_cursor(
                text,
                CanvasLocalPt { x: 0.0, y: 0.0 },
                font_px,
                CanvasLocalPt {
                    x: cur_x,
                    y: target_y,
                },
            )
        }
    };
    *cursor = next;
    next != cur
}

/// 退格删除文本内容: 普通退格删除最后一个 Unicode 标量值, `Cmd+Backspace` 删除当前行 (到上一个换行符).
fn delete_last_line_or_char(text: &mut String, cmd: bool) -> bool {
    if text.is_empty() {
        return false;
    }
    if cmd {
        if text.ends_with('\n') {
            text.pop();
        } else if let Some(nl) = text.rfind('\n') {
            text.truncate(nl + 1);
        } else {
            text.clear();
        }
        return true;
    }
    text.pop().is_some()
}

fn hit_test_selection_handle(
    rect: PhysicalRect,
    pos: PhysicalPx,
    scale: f64,
) -> Option<HandleKind> {
    for (kind, hbox) in selection_handles(rect, scale) {
        if hbox.contains(pos) {
            return Some(kind);
        }
    }
    let reach = (5.5 * scale.clamp(1.0, 3.0)).round() as i32;
    let x1 = rect.x;
    let y1 = rect.y;
    let x2 = rect.x + i32::try_from(rect.w).unwrap_or(0);
    let y2 = rect.y + i32::try_from(rect.h).unwrap_or(0);

    if pos.x >= x1 && pos.x <= x2 {
        if (pos.y - y1).abs() <= reach {
            return Some(HandleKind::Top);
        }
        if (pos.y - y2).abs() <= reach {
            return Some(HandleKind::Bottom);
        }
    }
    if pos.y >= y1 && pos.y <= y2 {
        if (pos.x - x1).abs() <= reach {
            return Some(HandleKind::Left);
        }
        if (pos.x - x2).abs() <= reach {
            return Some(HandleKind::Right);
        }
    }
    None
}

fn handle_edge_focus_px(
    rect: PhysicalRect,
    handle: HandleKind,
    cursor_px: Option<PhysicalPx>,
) -> PhysicalPx {
    let x1 = rect.x;
    let y1 = rect.y;
    let x2 = (rect.x + i32::try_from(rect.w).unwrap_or(1) - 1).max(x1);
    let y2 = (rect.y + i32::try_from(rect.h).unwrap_or(1) - 1).max(y1);
    let cx = cursor_px.map_or((x1 + x2) / 2, |c| c.x).clamp(x1, x2);
    let cy = cursor_px.map_or((y1 + y2) / 2, |c| c.y).clamp(y1, y2);
    match handle {
        HandleKind::TopLeft => PhysicalPx { x: x1, y: y1 },
        HandleKind::Top => PhysicalPx { x: cx, y: y1 },
        HandleKind::TopRight => PhysicalPx { x: x2, y: y1 },
        HandleKind::Right => PhysicalPx { x: x2, y: cy },
        HandleKind::BottomRight => PhysicalPx { x: x2, y: y2 },
        HandleKind::Bottom => PhysicalPx { x: cx, y: y2 },
        HandleKind::BottomLeft => PhysicalPx { x: x1, y: y2 },
        HandleKind::Left => PhysicalPx { x: x1, y: cy },
    }
}

fn apply_resize(
    rect: PhysicalRect,
    handle: HandleKind,
    dx: i32,
    dy: i32,
    mon_w: u32,
    mon_h: u32,
) -> PhysicalRect {
    let min_sz = 12_i32;
    let mw = i32::try_from(mon_w).unwrap_or(i32::MAX);
    let mh = i32::try_from(mon_h).unwrap_or(i32::MAX);
    let mut x1 = rect.x;
    let mut y1 = rect.y;
    let mut x2 = rect.x + i32::try_from(rect.w).unwrap_or(0);
    let mut y2 = rect.y + i32::try_from(rect.h).unwrap_or(0);

    match handle {
        HandleKind::TopLeft => {
            x1 = (x1 + dx).clamp(0, x2 - min_sz);
            y1 = (y1 + dy).clamp(0, y2 - min_sz);
        }
        HandleKind::Top => {
            y1 = (y1 + dy).clamp(0, y2 - min_sz);
        }
        HandleKind::TopRight => {
            x2 = (x2 + dx).clamp(x1 + min_sz, mw);
            y1 = (y1 + dy).clamp(0, y2 - min_sz);
        }
        HandleKind::Right => {
            x2 = (x2 + dx).clamp(x1 + min_sz, mw);
        }
        HandleKind::BottomRight => {
            x2 = (x2 + dx).clamp(x1 + min_sz, mw);
            y2 = (y2 + dy).clamp(y1 + min_sz, mh);
        }
        HandleKind::Bottom => {
            y2 = (y2 + dy).clamp(y1 + min_sz, mh);
        }
        HandleKind::BottomLeft => {
            x1 = (x1 + dx).clamp(0, x2 - min_sz);
            y2 = (y2 + dy).clamp(y1 + min_sz, mh);
        }
        HandleKind::Left => {
            x1 = (x1 + dx).clamp(0, x2 - min_sz);
        }
    }

    PhysicalRect {
        x: x1,
        y: y1,
        w: u32::try_from(x2 - x1).unwrap_or(min_sz as u32),
        h: u32::try_from(y2 - y1).unwrap_or(min_sz as u32),
    }
}

pub fn write_png_bytes(path: &std::path::Path, png_bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create directory {}: {e}", parent.display()))?;
    }
    std::fs::write(path, png_bytes).map_err(|e| format!("failed to write {}: {e}", path.display()))
}

fn read_clipboard_text() -> Option<String> {
    crate::pal::read_text_from_clipboard()
}

#[cfg(test)]
#[must_use]
pub fn default_pictures_path() -> PathBuf {
    default_pictures_path_for(OutputFormat::Png)
}

#[must_use]
pub fn default_pictures_path_for(format: OutputFormat) -> PathBuf {
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("USERPROFILE")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .map(|h| h.join("Pictures"))
        .unwrap_or_else(std::env::temp_dir);

    #[cfg(not(target_os = "windows"))]
    let base = std::env::var_os("XDG_PICTURES_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|h| !h.is_empty())
                .map(PathBuf::from)
                .map(|h| h.join("Pictures"))
        })
        .unwrap_or_else(std::env::temp_dir);

    let ext = format.extension();
    for _ in 0..16 {
        let candidate = base.join(format!("snap-{}.{ext}", short_id()));
        if !candidate.exists() {
            return candidate;
        }
    }
    base.join(format!("snap-{}.{ext}", short_id()))
}

pub fn short_id() -> String {
    const ALPHABET: &[u8; 31] = b"23456789abcdefghjkmnpqrstuvwxyz";
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0_u64, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = u64::from(std::process::id());

    let mut z =
        nanos ^ pid.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ seq.wrapping_mul(0x517c_c1b7_2722_0a95);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^= z >> 31;

    let mut out = String::with_capacity(7);
    let mut n = z;
    for _ in 0..7 {
        let idx = (n % 31) as usize;
        out.push(char::from(ALPHABET[idx]));
        n /= 31;
    }
    out
}

impl OverlayApp {
    #[allow(clippy::too_many_arguments)]
    fn new_common(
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
            text_color_idx: 0,
            text_size_idx: Some(1),
            sticker_color_idx: 0,
            emoji_size_idx: Some(1),
            emoji_picker: EmojiPickerState::default(),
            mosaic_block_idx: Some(1),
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
            outcome: Ok(InteractiveOutcome::Cancelled),
            finished: false,
        }
    }
}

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

    #[allow(unused_mut)]
    let mut app = OverlayApp::new_common(
        false,
        Some(lock),
        locale,
        source,
        session,
        output_path,
        capture.monitors,
        capture.windows,
        capture.primary_height_logical,
    );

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

#[cfg(target_os = "macos")]
mod warm_macos {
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

    fn trim_macos_idle_heap() {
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

    enum WarmEvent {
        Command(WarmServerCommand),
        GlobalEscape,
        PrepReady {
            generation: u64,
            lock: Option<SingleInstanceLock>,
            session: RuntimeSessionConfig,
            source: InteractiveSessionSource,
            locale: Locale,
            output_path: Option<PathBuf>,
            monitors_argb: Vec<(MonitorMeta, crate::compositor::PixelU32Buffer)>,
            windows: Vec<WindowInfo>,
            primary_height_logical: f64,
        },
        PrepFailed {
            generation: u64,
        },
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
        focus_idx: usize,
        cursor_logical: Option<LogicalPt>,
        last_cursor: Option<(WindowId, f64, f64)>,
        tcc_host_app: Option<String>,
        tcc_host_path: Option<String>,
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

        fn handle_trigger(&mut self, event_loop: &ActiveEventLoop, req: WarmTriggerRequest) {
            // 若当前已处于截图交互态或正在进入截图态, 严格忽略重复触发, 绝不销毁正在编辑中的截图会话
            if self.active.is_some() || self.pending.is_some() {
                return;
            }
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

            // Phase 1 (极速 <=16ms 响应): 先无激活置前轻量 42% 暗幕底板 (不打断前台 App 焦点, 避免 hidesOnDeactivate 浮窗在抓屏前消失),
            // 紧接着原子完成下方抓屏 + `collect_window_rects_only` (~0.7ms), 挂接冻结层后再激活键盘焦点, 兼顾极速显露与窗口吸附 100% 同步!
            let (captures, windows, primary_h, cursor_logical, focus_idx) = if !self
                .warm_windows
                .is_empty()
            {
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
                let metas: Vec<MonitorMeta> = captures.iter().map(|c| c.meta.clone()).collect();
                let windows = pal::collect_window_rects_only(&metas);
                let primary_h = captures
                    .iter()
                    .find(|c| c.meta.is_primary)
                    .map_or_else(
                        || captures[0].meta.height_logical,
                        |c| c.meta.height_logical,
                    )
                    .max(1.0);
                if self.windows_match_captures(&captures) {
                    self.primary_height_logical = primary_h;
                    for (i, (slot, cap)) in self.warm_windows.iter().zip(&captures).enumerate() {
                        if i != pre_focus {
                            let _ = pal::macos::attach_fast_freeze_layer(&slot.window, cap);
                        }
                    }
                    if let (Some(focus_slot), Some(focus_cap)) =
                        (self.warm_windows.get(pre_focus), captures.get(pre_focus))
                    {
                        let _ = pal::macos::attach_fast_freeze_and_activate_macos_overlay(
                            &focus_slot.window,
                            focus_cap,
                        );
                    }
                    (captures, windows, primary_h, cursor_logical, pre_focus)
                } else {
                    if !self.ensure_warm_windows(event_loop, &captures, primary_h) {
                        self.deactivate_session();
                        return;
                    }
                    let cursor_logical = pal::cursor_logical_position(primary_h);
                    let mut focus_idx = 0_usize;
                    for (i, cap) in captures.iter().enumerate() {
                        if let Some(pt) = cursor_logical
                            && cap.meta.logical_rect().contains(pt)
                        {
                            focus_idx = i;
                        } else if cap.meta.is_primary && cursor_logical.is_none() {
                            focus_idx = i;
                        }
                    }
                    for (i, (slot, cap)) in self.warm_windows.iter().zip(&captures).enumerate() {
                        slot.window.set_cursor(CursorIcon::Crosshair);
                        pal::macos::restore_macos_overlay_frame(
                            &slot.window,
                            slot.display_id,
                            slot.rect,
                            self.primary_height_logical,
                            slot.scale,
                        );
                        let _ = pal::macos::attach_fast_freeze_layer(&slot.window, cap);
                        pal::macos::reveal_macos_overlay_window(&slot.window, i == focus_idx);
                    }
                    (captures, windows, primary_h, cursor_logical, focus_idx)
                }
            } else {
                let Ok(captures) = pal::macos::capture_macos_cg_displays() else {
                    self.deactivate_session();
                    return;
                };
                if captures.is_empty() {
                    self.deactivate_session();
                    return;
                }
                let metas: Vec<MonitorMeta> = captures.iter().map(|c| c.meta.clone()).collect();
                let windows = pal::collect_window_rects_only(&metas);
                let primary_h = captures
                    .iter()
                    .find(|c| c.meta.is_primary)
                    .map_or_else(
                        || captures[0].meta.height_logical,
                        |c| c.meta.height_logical,
                    )
                    .max(1.0);
                if !self.ensure_warm_windows(event_loop, &captures, primary_h) {
                    self.deactivate_session();
                    return;
                }
                let cursor_logical = pal::cursor_logical_position(primary_h);
                let mut focus_idx = 0_usize;
                for (i, cap) in captures.iter().enumerate() {
                    if let Some(pt) = cursor_logical
                        && cap.meta.logical_rect().contains(pt)
                    {
                        focus_idx = i;
                    } else if cap.meta.is_primary && cursor_logical.is_none() {
                        focus_idx = i;
                    }
                }
                for (i, (slot, cap)) in self.warm_windows.iter().zip(&captures).enumerate() {
                    slot.window.set_cursor(CursorIcon::Crosshair);
                    pal::macos::restore_macos_overlay_frame(
                        &slot.window,
                        slot.display_id,
                        slot.rect,
                        self.primary_height_logical,
                        slot.scale,
                    );
                    let _ = pal::macos::attach_fast_freeze_layer(&slot.window, cap);
                    pal::macos::reveal_macos_overlay_window(&slot.window, i == focus_idx);
                }
                (captures, windows, primary_h, cursor_logical, focus_idx)
            };

            self.pending = Some(PendingWarmSession {
                generation,
                focus_idx,
                cursor_logical,
                last_cursor: None,
                tcc_host_app: req.tcc_host_app.clone(),
                tcc_host_path: req.tcc_host_path.clone(),
            });

            // 首帧与窗口栈已原子冻结上屏: 后台线程异步获取单实例锁、解析配置与单遍 BGRA 拷贝
            let proxy = self.proxy.clone();
            let _ = std::thread::Builder::new()
                .name("snap-warm-prep".to_string())
                .spawn(move || {
                    autoreleasepool(|_| {
                        let Some(lock) = SingleInstanceLock::try_acquire().ok().flatten() else {
                            let _ = proxy.send_event(WarmEvent::PrepFailed { generation });
                            return;
                        };
                        let lock = Some(lock);
                        let lang_override = req.locale.as_deref().and_then(LangPref::parse);
                        let locale = resolve_locale(lang_override);
                        let _ = std::thread::Builder::new()
                            .name("snap-preload".to_string())
                            .spawn(move || TextEngine::preload_for_locale(locale));

                        let cfg = load_config();
                        let mut session = match RuntimeSessionConfig::resolve(
                            &cfg,
                            req.preset.as_deref(),
                            req.plugins.as_deref(),
                            req.no_plugins,
                        ) {
                            Ok(s) => s,
                            Err(_) => {
                                let _ = proxy.send_event(WarmEvent::PrepFailed { generation });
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

                        let expected_count = captures.len();
                        let monitors_argb: Vec<(MonitorMeta, crate::compositor::PixelU32Buffer)> =
                            std::thread::scope(|scope| {
                                let cap_handles: Vec<_> = captures
                                    .into_iter()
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
                            let _ = proxy.send_event(WarmEvent::PrepFailed { generation });
                            return;
                        }

                        let _ = proxy.send_event(WarmEvent::PrepReady {
                            generation,
                            lock,
                            session,
                            source,
                            locale,
                            output_path,
                            monitors_argb,
                            windows,
                            primary_height_logical: primary_h,
                        });
                    });
                });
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
        ) {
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

            for (i, (slot, (meta, argb))) in self.warm_windows.iter().zip(monitors_argb).enumerate()
            {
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
            app.redraw_all();
            for (i, surf) in app.surfaces.iter_mut().enumerate() {
                pal::macos::detach_fast_freeze_layer(&surf.window);
                surf.display.finish_initial_reveal();
                if i == pending.focus_idx {
                    pal::macos::activate_macos_overlay_window(&surf.window);
                }
            }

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
                WarmEvent::PrepReady {
                    generation,
                    lock,
                    session,
                    source,
                    locale,
                    output_path,
                    monitors_argb,
                    windows,
                    primary_height_logical,
                } => {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_id_produces_seven_unambiguous_distinct_chars() {
        let a = short_id();
        let b = short_id();
        assert_eq!(a.len(), 7);
        assert_eq!(b.len(), 7);
        assert_ne!(a, b);
        for id in [&a, &b] {
            assert!(
                id.bytes()
                    .all(|ch| b"23456789abcdefghjkmnpqrstuvwxyz".contains(&ch)),
                "unexpected char in short id: {id}"
            );
        }
    }

    #[test]
    fn default_pictures_path_uses_short_id_png_name() {
        let path = default_pictures_path();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .expect("valid utf8 filename");
        assert!(name.starts_with("snap-"), "got {name}");
        assert!(name.ends_with(".png"), "got {name}");
        let id_part = &name[5..name.len() - 4];
        assert_eq!(id_part.len(), 7, "expected 7-char short id in {name}");
    }

    #[test]
    fn export_plugin_gate_separates_fast_and_optimized_modes() {
        let (w, h) = (64_u32, 48_u32);
        let mut rgba = vec![0_u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                rgba[idx] = if (x / 8 + y / 8) % 2 == 0 { 28 } else { 220 };
                rgba[idx + 1] = 132;
                rgba[idx + 2] = 255;
                rgba[idx + 3] = 255;
            }
        }
        let standard =
            encode_interactive_export(w, h, &rgba, OutputFormat::Png, None).expect("fast");
        let off_plugin = crate::plugin::OptimizePlugin::new(LosslessLevel::Off);
        let explicit_from_off =
            encode_interactive_export(w, h, &rgba, OutputFormat::Png, Some(&off_plugin))
                .expect("explicit optimize upgrades Off to Balanced");
        assert!(explicit_from_off.len() <= standard.len());

        let max_plugin = crate::plugin::OptimizePlugin::new(LosslessLevel::Max);
        let max_bytes =
            encode_interactive_export(w, h, &rgba, OutputFormat::Png, Some(&max_plugin))
                .expect("max optimize");
        assert!(max_bytes.len() <= explicit_from_off.len());
    }

    #[test]
    fn multi_monitor_dirty_mask_skips_unchanged_displays_and_clears_previous_on_switch() {
        let mut mask = MonitorDirtyMask::all();
        // Initial frame paints every display
        assert!(mask.take_dirty(0));
        assert!(mask.take_dirty(1));
        assert!(mask.take_dirty(2));

        // Staying on display 1 marks only display 1 dirty (displays 0 & 2 skipped)
        mask.mark_active(1);
        assert!(!mask.take_dirty(0));
        assert!(mask.take_dirty(1));
        assert!(!mask.take_dirty(2));

        // Switching to display 2 marks both previous (1) and new (2) dirty, skipping display 0
        mask.mark_active(2);
        assert!(!mask.take_dirty(0));
        assert!(mask.take_dirty(1));
        assert!(mask.take_dirty(2));

        // Subsequent interaction on display 2 marks only display 2
        mask.mark_active(2);
        assert!(!mask.take_dirty(0));
        assert!(!mask.take_dirty(1));
        assert!(mask.take_dirty(2));
    }

    #[test]
    fn delete_last_line_or_char_handles_cjk_and_cmd_line_delete() {
        let mut s = "你好世界".to_string();
        assert!(delete_last_line_or_char(&mut s, false));
        assert_eq!(s, "你好世");
        assert!(delete_last_line_or_char(&mut s, true));
        assert!(s.is_empty());
        assert!(!delete_last_line_or_char(&mut s, false));

        let mut multi = "第一行\n第二行文字".to_string();
        assert!(delete_last_line_or_char(&mut multi, true));
        assert_eq!(multi, "第一行\n");
        assert!(delete_last_line_or_char(&mut multi, true));
        assert_eq!(multi, "第一行");
        assert!(delete_last_line_or_char(&mut multi, true));
        assert!(multi.is_empty());
    }

    #[test]
    fn text_cursor_insert_delete_and_navigation_work_in_middle_with_cjk_and_multiline() {
        let mut text = "你好世界\nhello world".to_string();
        let mut cursor = "你好".len();

        // 光标中间插入文字 (含换行与控制字符过滤)
        assert!(insert_text_at_cursor(
            &mut text,
            &mut cursor,
            "，\x07中文",
            240,
            false
        ));
        assert_eq!(text, "你好，中文世界\nhello world");
        assert_eq!(cursor, "你好，中文".len());

        // 向左退格只删光标左侧字符
        assert!(backspace_at_cursor(&mut text, &mut cursor, false));
        assert_eq!(text, "你好，中世界\nhello world");
        assert_eq!(cursor, "你好，中".len());

        // 向前删除只删光标右侧字符
        assert!(delete_forward_at_cursor(&mut text, &mut cursor));
        assert_eq!(text, "你好，中界\nhello world");
        assert_eq!(cursor, "你好，中".len());

        // 左右移动 (普通 / Cmd 行首尾 / Option 词边界)
        assert!(move_cursor_horizontal(
            &text,
            &mut cursor,
            false,
            false,
            false
        ));
        assert_eq!(cursor, "你好，".len());
        assert!(move_cursor_horizontal(
            &text,
            &mut cursor,
            false,
            true,
            false
        ));
        assert_eq!(cursor, 0);
        assert!(move_cursor_horizontal(
            &text,
            &mut cursor,
            true,
            true,
            false
        ));
        assert_eq!(cursor, "你好，中界".len());

        // 向下移动跨行, 再用 Option+Right 按词跳转
        assert!(move_cursor_vertical(&text, &mut cursor, true, 24.0, false));
        let line2_start = "你好，中界\n".len();
        assert!(cursor >= line2_start);
        cursor = line2_start;
        assert!(move_cursor_horizontal(
            &text,
            &mut cursor,
            true,
            false,
            true
        ));
        assert_eq!(cursor, line2_start + "hello".len());
        assert!(move_cursor_horizontal(
            &text,
            &mut cursor,
            true,
            false,
            true
        ));
        assert_eq!(cursor, text.len());

        // Cmd+Backspace 删当前行内光标前内容, 行首再按删换行符
        cursor = line2_start + "hello".len();
        assert!(backspace_at_cursor(&mut text, &mut cursor, true));
        assert_eq!(text, "你好，中界\n world");
        assert_eq!(cursor, line2_start);
        assert!(backspace_at_cursor(&mut text, &mut cursor, true));
        assert_eq!(text, "你好，中界 world");
        assert_eq!(cursor, "你好，中界".len());

        // Cmd+Up / Cmd+Down 跳文首/文尾
        assert!(move_cursor_vertical(&text, &mut cursor, false, 24.0, true));
        assert_eq!(cursor, 0);
        assert!(move_cursor_vertical(&text, &mut cursor, true, 24.0, true));
        assert_eq!(cursor, text.len());
    }

    #[test]
    fn closing_unbounded_popover_forces_one_clean_full_frame_before_resuming_dirty_upload() {
        let mut prev_mode = 2_u8;
        let mut prev_unbounded = false;
        let mut prev_bounds = Some(PhysicalRect {
            x: 100,
            y: 100,
            w: 400,
            h: 300,
        });
        let small = Some(PhysicalRect {
            x: 100,
            y: 100,
            w: 400,
            h: 300,
        });

        // Frame 1: Emoji 选择器打开 (`cur_supports_dirty = false`) -> 全帧上传
        assert_eq!(
            resolve_surface_dirty_rect(
                &mut prev_mode,
                &mut prev_unbounded,
                &mut prev_bounds,
                2,
                false,
                small,
                3840,
                2160,
            ),
            None
        );
        assert!(prev_unbounded);

        // Frame 2: 切换至高亮工具/关闭 Emoji 选择器 (`cur_supports_dirty = true`) ->
        // 必须强制返回 `None` 刷新交换链, 避免旧纹理残留半截 Emoji 选择器并随帧闪烁
        assert_eq!(
            resolve_surface_dirty_rect(
                &mut prev_mode,
                &mut prev_unbounded,
                &mut prev_bounds,
                2,
                true,
                small,
                3840,
                2160,
            ),
            None
        );
        assert!(!prev_unbounded);

        // Frame 3: 交换链重置后的后续悬停帧可安全恢复脏矩形局部上传
        assert_eq!(
            resolve_surface_dirty_rect(
                &mut prev_mode,
                &mut prev_unbounded,
                &mut prev_bounds,
                2,
                true,
                small,
                3840,
                2160,
            ),
            small
        );
    }

    #[test]
    fn clamp_text_pos_keeps_placeholder_and_typed_text_inside_selection_canvas() {
        let clamped = clamp_text_pos_in_canvas(
            CanvasLocalPt { x: 580.0, y: 380.0 },
            "",
            0,
            "",
            "输入标注文字...",
            32.0,
            600.0,
            400.0,
            2.0,
        );
        let (pw, ph) = measure_text_sticker("输入标注文字...", 32.0);
        assert!(
            clamped.x + pw < 600.0,
            "placeholder must not cross right border"
        );
        assert!(
            clamped.y + ph < 400.0,
            "placeholder must not cross bottom border"
        );
        assert!(clamped.x >= 12.0 && clamped.y >= 12.0);
    }

    #[test]
    fn cross_tool_hit_test_detects_emoji_and_other_elements_from_loupe_mode() {
        let items = vec![
            crate::scene::AnnotationItem {
                id: 1,
                tool_id: "builtin.highlight",
                primitive: DrawPrimitive::SpotlightHighlight {
                    x: 40.0,
                    y: 40.0,
                    w: 300.0,
                    h: 220.0,
                    corner_radius_px: 12.0,
                    dim_alpha: 150,
                    show_outline: false,
                },
            },
            crate::scene::AnnotationItem {
                id: 2,
                tool_id: "builtin.emoji",
                primitive: DrawPrimitive::EmojiSticker {
                    center: CanvasLocalPt { x: 180.0, y: 140.0 },
                    size_px: 64.0,
                    emoji: "🔥".to_string(),
                },
            },
        ];

        // 处于放大镜等前景工具时 (`highlight_full_area = false`), 指针移到 Emoji 上须优先命中 Emoji
        assert_eq!(
            hit_test_interactive_items(
                &items,
                CanvasLocalPt { x: 180.0, y: 140.0 },
                12.0,
                12.0,
                None,
                false,
                false,
            ),
            Some(2)
        );
        // 移到高亮框边线上仍可抓取高亮框
        assert_eq!(
            hit_test_interactive_items(
                &items,
                CanvasLocalPt { x: 42.0, y: 140.0 },
                12.0,
                12.0,
                None,
                false,
                false,
            ),
            Some(1)
        );
        // 移到高亮框内部空白处返回 None, 允许在聚光区域内新建放大镜/箭头/Emoji
        assert_eq!(
            hit_test_interactive_items(
                &items,
                CanvasLocalPt { x: 260.0, y: 200.0 },
                12.0,
                12.0,
                None,
                false,
                false,
            ),
            None
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_ime_window_level_sits_below_scim_candidate_bar_and_above_normal_apps() {
        const {
            assert!(pal::macos::OVERLAY_NORMAL_WINDOW_LEVEL == 1000);
            // macOS 简体中文输入方式 (SCIM) 候选框窗口层级为 kCGDockWindowLevel (20),
            // IME 激活期覆盖窗须严格低于 20 且高于普通/浮动/模态/手势层 (0..=16).
            assert!(pal::macos::OVERLAY_IME_WINDOW_LEVEL < 20);
            assert!(pal::macos::OVERLAY_IME_WINDOW_LEVEL > 16);
        }
    }
}
