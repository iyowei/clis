#![allow(unsafe_code)]

use std::cell::RefCell;
use std::ffi::c_void;
use std::io::{BufRead, BufReader, Read};
use std::process::{Command as ProcessCommand, Stdio};
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSBezelStyle, NSBezierPath,
    NSButton, NSColor, NSEvent, NSFont, NSFontWeightMedium, NSScreen, NSTextField, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
    NSWindow, NSWindowCollectionBehavior, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_core_foundation::CGPoint;
use objc2_foundation::{
    NSDate, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSTimer,
};
use objc2_quartz_core::kCACornerCurveContinuous;

use crate::config::{load_config, save_config};
use crate::coords::LogicalRect;
use crate::export::{OutputFormat, downscale_retina_if_enabled, encode_with_optional_plugin};
use crate::export_queue::{ExportJobRequest, enqueue_export_job};
use crate::i18n::{Locale, V6UiStrings, format_scroll_perm_hint};
use crate::overlay::{default_pictures_path_for, short_id, write_png_bytes};
use crate::pal;
use crate::pin::{PIN_READY_TOKEN, write_pin_raw_rgba_v2};
use crate::plugin::ExportOptimizePlugin;
use crate::plugin::optimize::{LosslessLevel, OptimizePlugin};
use crate::scroll::{ScrollStepOutcome, ScrollStitcher};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventCreateScrollWheelEvent2(
        source: *const c_void,
        units: u32,
        wheel_count: u32,
        wheel1: i32,
        wheel2: i32,
        wheel3: i32,
    ) -> *mut c_void;
    fn CGEventSetLocation(event: *mut c_void, location: CGPoint);
    fn CGEventPost(tap: u32, event: *mut c_void);
    fn CGWarpMouseCursorPosition(new_cursor_position: CGPoint) -> i32;
    fn CFRelease(cf: *const c_void);
}

const GUIDE_OUTSET_PT: f64 = 8.0;
const HUD_HEIGHT_PT: f64 = 42.0;

/// 手动滚动监听的基础周期 (120ms), 无变化时温和退避至 240ms.
const MANUAL_TICK_BASE_SECS: f64 = 0.12;
const MANUAL_TICK_MAX_BACKOFF: u32 = 1;

/// 自动滚动状态机节拍: 发送大步距滚轮 -> 等待 180ms 惯性/弹性回弹稳定 -> 抓帧拼接 -> 立即下一跳.
const AUTO_NEXT_STEP_SECS: f64 = 0.03;
const AUTO_SETTLE_SECS: f64 = 0.18;
const AUTO_RETRY_SETTLE_SECS: f64 = 0.22;
const AUTO_BOTTOM_CONFIRM_SECS: f64 = 0.18;

/// 自动滚动期间若用户主动将鼠标移离中心超过此距离 (pt), 立刻安全暂停自动滚动, 绝不抢鼠标或误滚其他窗口.
const USER_MOUSE_ESCAPE_PT: f64 = 52.0;

/// 自动滚动单步期望推进的可滚动视口比例 (~46%, 保留 >50% 重叠供无损精匹配).
const TARGET_VIEWPORT_FRACTION: f64 = 0.46;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScrollPhase {
    /// 手动待机/暂停: 静默监听用户手滚并自动拼接, 不发送合成滚轮事件.
    Manual,
    /// 自动滚动中 - 准备发送下一次自适应大步距滚轮.
    AutoScrolling,
    /// 自动滚动中 - 已发送滚轮事件, 等待页面平滑滚动与回弹稳定后再抓帧.
    AutoSettling,
    /// 疑似触底确认态: 停止一切滚轮输出, 再静候一次复核帧; 确认无增量即自动保存并复制.
    BottomConfirming,
    /// 已收口 (不可重入).
    Finished,
}

#[derive(Clone, Copy)]
struct LockedCrop {
    crop_w: u32,
    crop_h: u32,
    effective_scale: f64,
}

struct ScrollSessionState {
    mtm: MainThreadMarker,
    rect: LogicalRect,
    primary_h: f64,
    format: OutputFormat,
    lossless: LosslessLevel,
    downscale_2x: bool,
    locale: Locale,
    locked_crop: Option<LockedCrop>,
    stitcher: Option<ScrollStitcher>,
    phase: ScrollPhase,
    scroll_gain: f64,
    unchanged_streak: u32,
    paused_by_mouse: bool,
    auto_cursor_cg: CGPoint,
    limit_reached: bool,
    guide_win: Option<Retained<NSWindow>>,
    hud_win: Option<Retained<NSWindow>>,
    guide_banner_win: Option<Retained<NSWindow>>,
    banner_visible: bool,
    onboarding_dismissed: bool,
    screen_perm_ok: bool,
    ax_perm_ok: bool,
    host_app_name: Option<String>,
    perm_label: Option<Retained<NSTextField>>,
    perm_btn: Option<Retained<NSButton>>,
    dim_label: Option<Retained<NSTextField>>,
    auto_btn: Option<Retained<NSButton>>,
    timer: Option<Retained<NSTimer>>,
    global_esc: Option<pal::macos::MacosGlobalEscMonitor>,
    esc_triggered: Arc<AtomicBool>,
    capture_scratch: Vec<u8>,
    manual_backoff_step: u32,
    started_at: std::time::Instant,
    used_auto_scroll: bool,
}

impl ScrollSessionState {
    fn is_auto_active(&self) -> bool {
        matches!(
            self.phase,
            ScrollPhase::AutoScrolling | ScrollPhase::AutoSettling | ScrollPhase::BottomConfirming
        )
    }

    fn scroll_center_cg(&self) -> CGPoint {
        CGPoint::new(
            self.rect.x + self.rect.w * 0.5,
            self.rect.y + self.rect.h * 0.5,
        )
    }

    fn current_mouse_cg(&self) -> CGPoint {
        let loc = NSEvent::mouseLocation();
        CGPoint::new(loc.x, self.primary_h - loc.y)
    }

    fn user_moved_mouse_away(&self) -> bool {
        let cur = self.current_mouse_cg();
        let dx = cur.x - self.auto_cursor_cg.x;
        let dy = cur.y - self.auto_cursor_cg.y;
        (dx * dx + dy * dy).sqrt() > USER_MOUSE_ESCAPE_PT
    }

    /// 抓取当前裁剪区域到复用的 `capture_scratch` 缓冲 (避免每 tick 重新分配整帧像素).
    /// 返回稳定后的物理裁剪尺寸 `(w, h)`; 若尚未锁定裁剪则锁定为本次抓取的原始尺寸.
    fn capture_interior_frame_into(&mut self) -> Option<(u32, u32)> {
        let below_win = self.guide_win.as_ref().and_then(|w| {
            if w.isVisible() {
                u32::try_from(w.windowNumber()).ok().filter(|&n| n > 0)
            } else {
                None
            }
        });
        let (raw_w, raw_h) = pal::macos::capture_macos_rect_rgba_into(
            self.rect,
            below_win,
            &mut self.capture_scratch,
        )?;
        if raw_w < 16 || raw_h < 16 {
            return None;
        }

        let locked = match self.locked_crop {
            Some(c) => c,
            None => {
                let effective_scale = (f64::from(raw_w) / self.rect.w.max(1.0)).max(1.0);
                let c = LockedCrop {
                    crop_w: raw_w,
                    crop_h: raw_h,
                    effective_scale,
                };
                self.locked_crop = Some(c);
                return Some((raw_w, raw_h));
            }
        };

        if raw_w == locked.crop_w && raw_h == locked.crop_h {
            return Some((raw_w, raw_h));
        }
        if raw_w.abs_diff(locked.crop_w) > 8 || raw_h.abs_diff(locked.crop_h) > 8 {
            return None;
        }
        let dst_w = locked.crop_w as usize;
        let dst_h = locked.crop_h as usize;
        let src_w = raw_w as usize;
        let src_h = raw_h as usize;
        let copy_w = dst_w.min(src_w);
        let copy_h = dst_h.min(src_h);
        let out = {
            let raw_rgba = &self.capture_scratch;
            let mut out = vec![0_u8; dst_w * dst_h * 4];
            for r in 0..copy_h {
                let src_row = &raw_rgba[r * src_w * 4..r * src_w * 4 + copy_w * 4];
                let dst_row = &mut out[r * dst_w * 4..r * dst_w * 4 + dst_w * 4];
                dst_row[..copy_w * 4].copy_from_slice(src_row);
                if copy_w < dst_w && copy_w > 0 {
                    let edge_px = &src_row[(copy_w - 1) * 4..copy_w * 4];
                    for x in copy_w..dst_w {
                        dst_row[x * 4..(x + 1) * 4].copy_from_slice(edge_px);
                    }
                }
            }
            if copy_h < dst_h && copy_h > 0 {
                let last_row_start = (copy_h - 1) * dst_w * 4;
                let last_row = out[last_row_start..last_row_start + dst_w * 4].to_vec();
                for r in copy_h..dst_h {
                    out[r * dst_w * 4..(r + 1) * dst_w * 4].copy_from_slice(&last_row);
                }
            }
            out
        };
        self.capture_scratch = out;
        Some((locked.crop_w, locked.crop_h))
    }

    fn update_hud_labels(&self) {
        let zh = self.locale.is_zh();
        if let Some(lbl) = &self.dim_label {
            let text = if let Some(st) = &self.stitcher {
                let status = if self.limit_reached {
                    if zh { "已达上限" } else { "Limit" }
                } else {
                    match self.phase {
                        ScrollPhase::AutoScrolling | ScrollPhase::AutoSettling => {
                            if zh {
                                "自动滚动中…"
                            } else {
                                "Scrolling…"
                            }
                        }
                        ScrollPhase::BottomConfirming => {
                            if zh {
                                "确认底部…"
                            } else {
                                "Finishing…"
                            }
                        }
                        ScrollPhase::Manual if self.paused_by_mouse => {
                            if zh {
                                "已暂停"
                            } else {
                                "Paused"
                            }
                        }
                        ScrollPhase::Manual => {
                            if zh {
                                "可手滚"
                            } else {
                                "Ready"
                            }
                        }
                        ScrollPhase::Finished => {
                            if zh {
                                "保存中…"
                            } else {
                                "Saving…"
                            }
                        }
                    }
                };
                format!("{} × {} · {status}", st.width, st.total_height_px())
            } else {
                "...".to_string()
            };
            lbl.setStringValue(&NSString::from_str(&text));
        }
        if let Some(btn) = &self.auto_btn {
            let title = match (self.is_auto_active(), zh) {
                (true, true) => "⏸ 暂停",
                (true, false) => "⏸ Pause",
                (false, true) => "▶ 自动滚动",
                (false, false) => "▶ Auto",
            };
            btn.setTitle(&NSString::from_str(title));
        }
    }

    /// 计算并发送一次平滑自适应大步距向下滚轮 (约 46% 视口高度, 分 4 枚像素脉冲投递, 兼顾高速与跨 App 稳定性).
    fn post_adaptive_scroll_step(&self, nudge_mult: f64) {
        let base_pt = (self.rect.h * TARGET_VIEWPORT_FRACTION).clamp(160.0, 440.0);
        let total_px = (base_pt * self.scroll_gain * nudge_mult)
            .round()
            .clamp(140.0, 720.0) as i32;
        let pulses = 4_i32;
        let base_pulse = total_px / pulses;
        let rem = total_px - base_pulse * pulses;
        let pt = self.scroll_center_cg();

        // SAFETY: CoreGraphics `CGEventCreateScrollWheelEvent2` / `CGEventSetLocation` / `CGEventPost` / `CFRelease` 均传有效参数并即时释放.
        unsafe {
            for i in 0..pulses {
                let delta = -(base_pulse + if i == pulses - 1 { rem } else { 0 });
                if delta == 0 {
                    continue;
                }
                let ev = CGEventCreateScrollWheelEvent2(ptr::null(), 0, 1, delta, 0, 0);
                if !ev.is_null() {
                    CGEventSetLocation(ev, pt);
                    CGEventPost(0, ev);
                    CFRelease(ev.cast_const());
                }
            }
        }
    }

    fn warp_cursor_to_scroll_center(&mut self) {
        let pt = self.scroll_center_cg();
        self.auto_cursor_cg = pt;
        // SAFETY: 有效屏幕坐标.
        unsafe {
            let _ = CGWarpMouseCursorPosition(pt);
        }
    }

    fn adapt_scroll_gain(&mut self, delta_y: u32) {
        let content_h = self
            .stitcher
            .as_ref()
            .map_or(480, ScrollStitcher::scrollable_content_height_px)
            .max(120) as f64;
        let target_px = (content_h * TARGET_VIEWPORT_FRACTION).clamp(140.0, 960.0);
        let dy = f64::from(delta_y);
        if dy < target_px * 0.42 {
            self.scroll_gain = (self.scroll_gain * 1.45).clamp(0.45, 3.2);
        } else if dy > content_h * 0.65 {
            self.scroll_gain = (self.scroll_gain * 0.72).clamp(0.45, 3.2);
        }
    }

    fn pause_auto(&mut self, by_mouse: bool) {
        self.phase = ScrollPhase::Manual;
        self.unchanged_streak = 0;
        self.paused_by_mouse = by_mouse;
        self.manual_backoff_step = 0;
        self.update_hud_labels();
    }

    fn shutdown(&mut self) {
        if self.phase == ScrollPhase::Finished {
            return;
        }
        self.phase = ScrollPhase::Finished;
        self.global_esc = None;
        if let Some(t) = self.timer.take() {
            t.invalidate();
        }
        if let Some(w) = self.hud_win.take() {
            w.orderOut(None);
        }
        if let Some(w) = self.guide_banner_win.take() {
            w.orderOut(None);
        }
        if let Some(w) = self.guide_win.take() {
            w.orderOut(None);
        }
        let app = NSApplication::sharedApplication(self.mtm);
        app.stop(None);
        app.hide(None);
        if let Some(ev) = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
            objc2_app_kit::NSEventType::ApplicationDefined,
            NSPoint::ZERO,
            objc2_app_kit::NSEventModifierFlags::empty(),
            0.0,
            0,
            None,
            0,
            0,
            0,
        ) {
            app.postEvent_atStart(&ev, true);
        }
    }

    fn finish_with_action(&mut self, action: FinishAction) {
        if self.phase == ScrollPhase::Finished {
            return;
        }
        let scale = self.locked_crop.map_or(2.0, |c| c.effective_scale).max(1.0);
        let stitched = self
            .stitcher
            .take()
            .map(ScrollStitcher::finalize)
            .or_else(|| {
                self.capture_interior_frame_into()
                    .map(|(w, h)| (w, h, std::mem::take(&mut self.capture_scratch)))
            });

        self.shutdown();

        let Some((raw_w, raw_h, raw_rgba)) = stitched else {
            return;
        };

        let action_label = match action {
            FinishAction::SaveAndCopy => "save_and_copy",
            FinishAction::Pin => "pin",
            FinishAction::Cancel => "cancel",
        };
        crate::telemetry::track(crate::telemetry::TelemetryEvent::ScrollFinished {
            action: action_label,
            height_px: u64::from(raw_h),
            auto_scroll: self.used_auto_scroll,
            duration_ms: u64::try_from(self.started_at.elapsed().as_millis()).unwrap_or(u64::MAX),
        });
        crate::telemetry::flush();

        match action {
            FinishAction::SaveAndCopy => {
                let target = default_pictures_path_for(self.format);
                let cfg = load_config();
                let req = ExportJobRequest {
                    width: raw_w,
                    height: raw_h,
                    rgba: raw_rgba.clone(),
                    scale_factor: scale,
                    downscale_retina_2x: self.downscale_2x,
                    format: self.format,
                    lossless_level: self.lossless,
                    explicit_optimize_action: false,
                    save_to_disk: true,
                    output_path: Some(target.clone()),
                    copy_to_clipboard: true,
                    save_capture_history: cfg.save_capture_history,
                    locale: self.locale,
                    lang_override: Some(crate::i18n::LangPref::Fixed(self.locale)),
                };
                if enqueue_export_job(req).is_ok() {
                    if self.locale.is_zh() {
                        println!(
                            "已自动保存并复制滚动长图 {raw_w}x{raw_h} 到 {}",
                            target.display()
                        );
                    } else {
                        println!(
                            "Saved & copied {raw_w}x{raw_h} scrolling capture to {}",
                            target.display()
                        );
                    }
                    return;
                }
                // 队列投递异常时同步落盘 + 复制剪贴板, 绝不丢图
                let (w, h, rgba) =
                    downscale_retina_if_enabled(raw_w, raw_h, raw_rgba, scale, self.downscale_2x);
                let opt = (self.lossless != LosslessLevel::Off)
                    .then(|| OptimizePlugin::new(self.lossless));
                let opt_ref = opt.as_ref().map(|p| p as &dyn ExportOptimizePlugin);
                if let Ok(bytes) = encode_with_optional_plugin(w, h, &rgba, self.format, opt_ref) {
                    let _ = write_png_bytes(&target, &bytes);
                    let _ = pal::copy_image_to_clipboard(w, h, &rgba, &bytes, self.format);
                    crate::history::record_capture(
                        cfg.save_capture_history,
                        w,
                        h,
                        &rgba,
                        &bytes,
                        self.format,
                    );
                    if self.locale.is_zh() {
                        println!("已保存并复制滚动长图 {w}x{h} 到 {}", target.display());
                    } else {
                        println!(
                            "Saved & copied {w}x{h} scrolling capture to {}",
                            target.display()
                        );
                    }
                }
            }
            FinishAction::Pin => {
                let tmp_path = std::env::temp_dir().join(format!(
                    "snap-pin-{}-{}.rgba",
                    std::process::id(),
                    short_id()
                ));
                if write_pin_raw_rgba_v2(
                    &tmp_path,
                    raw_w,
                    raw_h,
                    self.lossless,
                    self.format,
                    self.downscale_2x,
                    scale as f32,
                    &raw_rgba,
                )
                .is_ok()
                {
                    if let Ok(exe) = std::env::current_exe() {
                        let init_w = (f64::from(raw_w) / scale).clamp(160.0, 520.0);
                        let init_h = (f64::from(raw_h) / scale).clamp(160.0, 760.0);
                        let mut cmd = ProcessCommand::new(exe);
                        cmd.args([
                            "_pin",
                            &tmp_path.display().to_string(),
                            &self.rect.x.to_string(),
                            &self.rect.y.to_string(),
                            &init_w.to_string(),
                            &init_h.to_string(),
                            &self.primary_h.to_string(),
                        ]);
                        cmd.args(["--lang", self.locale.as_str()]);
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
                        } else {
                            let _ = std::fs::remove_file(&tmp_path);
                        }
                    } else {
                        let _ = std::fs::remove_file(&tmp_path);
                    }
                }
            }
            FinishAction::Cancel => {}
        }
    }
}

#[derive(Clone, Copy)]
enum FinishAction {
    SaveAndCopy,
    Pin,
    Cancel,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "SnapScrollGuideView"]
    struct ScrollGuideView;

    impl ScrollGuideView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            NSColor::clearColor().setFill();
            NSBezierPath::fillRect(bounds);

            // 仅在外扩边距内绘制发光导向边框, 确保框选内部像素 100% 干净不被污染
            let frame_rect = NSRect::new(
                NSPoint::new(GUIDE_OUTSET_PT - 2.5, GUIDE_OUTSET_PT - 2.5),
                NSSize::new(
                    (bounds.size.width - (GUIDE_OUTSET_PT - 2.5) * 2.0).max(8.0),
                    (bounds.size.height - (GUIDE_OUTSET_PT - 2.5) * 2.0).max(8.0),
                ),
            );
            let outer =
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(frame_rect, 6.0, 6.0);
            outer.setLineWidth(2.5);
            NSColor::systemBlueColor()
                .colorWithAlphaComponent(0.92)
                .setStroke();
            outer.stroke();

            let halo_rect = NSRect::new(
                NSPoint::new(GUIDE_OUTSET_PT - 5.0, GUIDE_OUTSET_PT - 5.0),
                NSSize::new(
                    (bounds.size.width - (GUIDE_OUTSET_PT - 5.0) * 2.0).max(8.0),
                    (bounds.size.height - (GUIDE_OUTSET_PT - 5.0) * 2.0).max(8.0),
                ),
            );
            let halo =
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(halo_rect, 8.0, 8.0);
            halo.setLineWidth(1.5);
            NSColor::whiteColor()
                .colorWithAlphaComponent(0.42)
                .setStroke();
            halo.stroke();
        }
    }
);

struct ControllerIvars {
    state: RefCell<ScrollSessionState>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ControllerIvars]
    #[name = "SnapScrollController"]
    struct ScrollController;

    unsafe impl NSObjectProtocol for ScrollController {}

    unsafe impl NSWindowDelegate for ScrollController {
        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _notification: &NSNotification) {
            self.ivars().state.borrow_mut().shutdown();
        }

        #[unsafe(method(windowDidMove:))]
        fn window_did_move(&self, _notification: &NSNotification) {
            let st = self.ivars().state.borrow();
            if let (Some(hud), Some(bw)) = (st.hud_win.as_ref(), st.guide_banner_win.as_ref()) {
                let hf = hud.frame();
                let mut bf = bw.frame();
                bf.origin.x = hf.origin.x;
                bf.origin.y = hf.origin.y + hf.size.height + 8.0;
                bw.setFrame_display(bf, true);
            }
        }
    }

    impl ScrollController {
        #[unsafe(method(onTick:))]
        fn on_tick(&self, timer: &NSTimer) {
            let mut st = self.ivars().state.borrow_mut();
            if st.phase == ScrollPhase::Finished {
                return;
            }
            if st.esc_triggered.swap(false, Ordering::Relaxed) {
                st.finish_with_action(FinishAction::Cancel);
                return;
            }
            if !st.ax_perm_ok && pal::macos::has_accessibility_permission() {
                st.ax_perm_ok = true;
                if st.screen_perm_ok {
                    if let Some(lbl) = st.perm_label.as_ref() {
                        lbl.setHidden(true);
                    }
                    if let Some(btn) = st.perm_btn.as_ref() {
                        btn.setHidden(true);
                    }
                    if st.onboarding_dismissed {
                        st.banner_visible = false;
                        if let Some(bw) = st.guide_banner_win.as_ref() {
                            bw.orderOut(None);
                        }
                    }
                }
            }

            let next_delay = match st.phase {
                ScrollPhase::Finished => return,
                ScrollPhase::Manual => {
                    let mut changed = false;
                    if let Some((w, h)) = st.capture_interior_frame_into() {
                        if st.stitcher.is_none() {
                            let rgba = std::mem::take(&mut st.capture_scratch);
                            st.stitcher = Some(ScrollStitcher::new(w, h, rgba));
                            st.update_hud_labels();
                            changed = true;
                        } else {
                            let outcome = {
                                let ScrollSessionState {
                                    stitcher,
                                    capture_scratch,
                                    ..
                                } = &mut *st;
                                stitcher
                                    .as_mut()
                                    .map(|s| s.push_frame(h, capture_scratch))
                            };
                            match outcome {
                                Some(ScrollStepOutcome::Appended { .. }) => {
                                    st.paused_by_mouse = false;
                                    st.update_hud_labels();
                                    changed = true;
                                }
                                Some(ScrollStepOutcome::LimitReached { .. }) => {
                                    st.limit_reached = true;
                                    st.update_hud_labels();
                                    st.finish_with_action(FinishAction::SaveAndCopy);
                                    return;
                                }
                                _ => {}
                            }
                        }
                    }
                    if changed {
                        st.manual_backoff_step = 0;
                    } else {
                        st.manual_backoff_step =
                            (st.manual_backoff_step + 1).min(MANUAL_TICK_MAX_BACKOFF);
                    }
                    MANUAL_TICK_BASE_SECS * f64::from(1_u32 << st.manual_backoff_step)
                }
                ScrollPhase::AutoScrolling => {
                    st.used_auto_scroll = true;
                    if st.user_moved_mouse_away() {
                        st.pause_auto(true);
                        MANUAL_TICK_BASE_SECS
                    } else {
                        let nudge = if st.unchanged_streak > 0 { 1.35 } else { 1.0 };
                        st.post_adaptive_scroll_step(nudge);
                        st.phase = ScrollPhase::AutoSettling;
                        if st.unchanged_streak > 0 {
                            AUTO_RETRY_SETTLE_SECS
                        } else {
                            AUTO_SETTLE_SECS
                        }
                    }
                }
                ScrollPhase::AutoSettling => {
                    if st.user_moved_mouse_away() {
                        st.pause_auto(true);
                        MANUAL_TICK_BASE_SECS
                    } else if let Some((w, h)) = st.capture_interior_frame_into() {
                        if st.stitcher.is_none() {
                            let rgba = std::mem::take(&mut st.capture_scratch);
                            st.stitcher = Some(ScrollStitcher::new(w, h, rgba));
                            st.phase = ScrollPhase::AutoScrolling;
                            st.update_hud_labels();
                            AUTO_NEXT_STEP_SECS
                        } else {
                            let outcome = {
                                let ScrollSessionState {
                                    stitcher,
                                    capture_scratch,
                                    ..
                                } = &mut *st;
                                stitcher
                                    .as_mut()
                                    .map(|s| s.push_frame(h, capture_scratch))
                            };
                            match outcome {
                                Some(ScrollStepOutcome::Appended { delta_y, .. }) => {
                                    st.unchanged_streak = 0;
                                    st.adapt_scroll_gain(delta_y);
                                    st.phase = ScrollPhase::AutoScrolling;
                                    st.update_hud_labels();
                                    AUTO_NEXT_STEP_SECS
                                }
                                Some(ScrollStepOutcome::LimitReached { .. }) => {
                                    st.limit_reached = true;
                                    st.update_hud_labels();
                                    st.finish_with_action(FinishAction::SaveAndCopy);
                                    return;
                                }
                                Some(ScrollStepOutcome::Unchanged) | None => {
                                    st.unchanged_streak = st.unchanged_streak.saturating_add(1);
                                    if st.unchanged_streak == 1 {
                                        // 首次无变化: 稍微加力试探一次, 排除懒加载瞬间卡顿
                                        st.phase = ScrollPhase::AutoScrolling;
                                        AUTO_NEXT_STEP_SECS
                                    } else {
                                        // 二次仍无变化: 立即停止发送任何滚轮事件, 进入纯静默触底复核
                                        st.phase = ScrollPhase::BottomConfirming;
                                        st.update_hud_labels();
                                        AUTO_BOTTOM_CONFIRM_SECS
                                    }
                                }
                            }
                        }
                    } else {
                        st.phase = ScrollPhase::BottomConfirming;
                        st.update_hud_labels();
                        AUTO_BOTTOM_CONFIRM_SECS
                    }
                }
                ScrollPhase::BottomConfirming => {
                    // 此阶段绝不再发滚轮事件, 仅静默复核一次确保弹性回弹已完全落稳
                    if let Some((_, h)) = st.capture_interior_frame_into() {
                        let outcome = {
                            let ScrollSessionState {
                                stitcher,
                                capture_scratch,
                                ..
                            } = &mut *st;
                            stitcher
                                .as_mut()
                                .map(|s| s.push_frame(h, capture_scratch))
                        };
                        if let Some(ScrollStepOutcome::Appended { delta_y, .. }) = outcome {
                            st.unchanged_streak = 0;
                            st.adapt_scroll_gain(delta_y);
                            st.phase = ScrollPhase::AutoScrolling;
                            st.update_hud_labels();
                            AUTO_NEXT_STEP_SECS
                        } else {
                            // 确认已到底部: 立即自动保存到默认截屏目录 + 复制剪贴板 + 弹出原生完成 HUD
                            st.finish_with_action(FinishAction::SaveAndCopy);
                            return;
                        }
                    } else {
                        st.finish_with_action(FinishAction::SaveAndCopy);
                        return;
                    }
                }
            };

            if st.phase != ScrollPhase::Finished {
                timer.setFireDate(&NSDate::dateWithTimeIntervalSinceNow(next_delay));
            }
        }

        #[unsafe(method(onToggleAuto:))]
        fn on_toggle_auto(&self, _sender: &AnyObject) {
            let mut st = self.ivars().state.borrow_mut();
            if st.phase == ScrollPhase::Finished {
                return;
            }
            if st.is_auto_active() {
                st.pause_auto(false);
                if let Some(t) = st.timer.as_ref() {
                    t.setFireDate(&NSDate::dateWithTimeIntervalSinceNow(MANUAL_TICK_BASE_SECS));
                }
                return;
            }
            let ax_ok = pal::macos::has_accessibility_permission();
            st.ax_perm_ok = ax_ok;
            if !ax_ok {
                let hint = format_scroll_perm_hint(
                    st.locale,
                    st.screen_perm_ok,
                    false,
                    st.host_app_name.as_deref(),
                );
                if let Some(lbl) = st.perm_label.as_ref() {
                    lbl.setStringValue(&NSString::from_str(&hint));
                    lbl.setHidden(false);
                }
                if let Some(btn) = st.perm_btn.as_ref() {
                    btn.setHidden(false);
                }
                st.banner_visible = true;
                if let Some(bw) = st.guide_banner_win.as_ref() {
                    bw.orderFrontRegardless();
                }
                drop(st);
                let _ = pal::macos::request_accessibility_permission_prompt();
                return;
            }
            // 启动自动滚动前将鼠标移入滚动区域中心并立刻发送第一记大步距滚轮
            st.unchanged_streak = 0;
            st.paused_by_mouse = false;
            st.scroll_gain = 1.0;
            st.warp_cursor_to_scroll_center();
            st.post_adaptive_scroll_step(1.0);
            st.phase = ScrollPhase::AutoSettling;
            st.update_hud_labels();
            if let Some(t) = st.timer.as_ref() {
                t.setFireDate(&NSDate::dateWithTimeIntervalSinceNow(AUTO_SETTLE_SECS));
            }
        }

        #[unsafe(method(onFinishSave:))]
        fn on_finish_save(&self, _sender: &AnyObject) {
            self.ivars()
                .state
                .borrow_mut()
                .finish_with_action(FinishAction::SaveAndCopy);
        }

        #[unsafe(method(onPin:))]
        fn on_pin(&self, _sender: &AnyObject) {
            self.ivars()
                .state
                .borrow_mut()
                .finish_with_action(FinishAction::Pin);
        }

        #[unsafe(method(onCancel:))]
        fn on_cancel(&self, _sender: &AnyObject) {
            self.ivars()
                .state
                .borrow_mut()
                .finish_with_action(FinishAction::Cancel);
        }

        #[unsafe(method(onOpenPerm:))]
        fn on_open_perm(&self, _sender: &AnyObject) {
            let screen_ok = self.ivars().state.borrow().screen_perm_ok;
            if !screen_ok {
                let _ = pal::macos::open_screen_recording_permission_flow();
            } else {
                let _ = pal::macos::open_accessibility_permission_flow();
            }
        }

        #[unsafe(method(onDismissGuide:))]
        fn on_dismiss_guide(&self, _sender: &AnyObject) {
            let mut cfg = load_config();
            cfg.scroll_onboarding_dismissed = true;
            let _ = save_config(&cfg);
            let mut st = self.ivars().state.borrow_mut();
            st.onboarding_dismissed = true;
            st.banner_visible = false;
            if let Some(bw) = st.guide_banner_win.as_ref() {
                bw.orderOut(None);
            }
        }

        #[unsafe(method(onToggleGuide:))]
        fn on_toggle_guide(&self, _sender: &AnyObject) {
            let mut st = self.ivars().state.borrow_mut();
            st.banner_visible = !st.banner_visible;
            let show = st.banner_visible;
            if let Some(bw) = st.guide_banner_win.as_ref() {
                if show {
                    bw.orderFrontRegardless();
                } else {
                    bw.orderOut(None);
                }
            }
        }
    }
);

#[allow(clippy::too_many_arguments)]
pub fn run_scroll_window_macos(
    rect: LogicalRect,
    _display_id: u32,
    scale: f64,
    primary_height_logical: f64,
    format: OutputFormat,
    lossless: LosslessLevel,
    downscale_2x: bool,
    locale: Locale,
) -> Result<(), String> {
    let mtm = MainThreadMarker::new()
        .ok_or_else(|| "scroll window must run on main thread".to_string())?;
    let app = NSApplication::sharedApplication(mtm);
    // Accessory 策略保证滚动期间不会抢走下方目标窗口的前台可滚动焦点
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let ns_y = primary_height_logical - (rect.y + rect.h);
    let guide_frame = NSRect::new(
        NSPoint::new(rect.x - GUIDE_OUTSET_PT, ns_y - GUIDE_OUTSET_PT),
        NSSize::new(
            rect.w + GUIDE_OUTSET_PT * 2.0,
            rect.h + GUIDE_OUTSET_PT * 2.0,
        ),
    );

    let guide_win = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            guide_frame,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    guide_win.setOpaque(false);
    guide_win.setBackgroundColor(Some(&NSColor::clearColor()));
    guide_win.setHasShadow(false);
    guide_win.setIgnoresMouseEvents(true);
    guide_win.setLevel(1000);
    guide_win.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary,
    );

    let guide_view: Retained<ScrollGuideView> = unsafe {
        msg_send![
            ScrollGuideView::alloc(mtm),
            initWithFrame: NSRect::new(NSPoint::ZERO, guide_frame.size)
        ]
    };
    guide_win.setContentView(Some(&guide_view));

    let zh = locale.is_zh();
    let v6 = V6UiStrings::for_locale(locale);
    let screen_ok = pal::macos::has_screen_recording_permission();
    let ax_ok = pal::macos::has_accessibility_permission();
    let host_app_name = pal::macos::detect_tcc_host_app().map(|h| h.display_name);
    let cfg = load_config();
    let onboarding_dismissed = cfg.scroll_onboarding_dismissed;
    let show_guide = !onboarding_dismissed || !screen_ok || !ax_ok;
    let hud_w = if zh { 566.0 } else { 572.0 };
    let vis_bounds = active_screen_visible_frame(mtm, rect, primary_height_logical);
    let mut hud_x = rect.x + (rect.w - hud_w) * 0.5;
    hud_x = hud_x.clamp(
        vis_bounds.origin.x + 8.0,
        (vis_bounds.origin.x + vis_bounds.size.width - hud_w - 8.0).max(vis_bounds.origin.x + 8.0),
    );
    let below_y = ns_y - HUD_HEIGHT_PT - 10.0;
    let above_y = ns_y + rect.h + 10.0;
    let hud_y = if below_y >= vis_bounds.origin.y + 8.0 {
        below_y
    } else if above_y + HUD_HEIGHT_PT <= vis_bounds.origin.y + vis_bounds.size.height - 8.0 {
        above_y
    } else {
        vis_bounds.origin.y + 18.0
    };

    let banner_h = 104.0;
    let banner_y = if hud_y + HUD_HEIGHT_PT + 8.0 + banner_h
        <= vis_bounds.origin.y + vis_bounds.size.height - 6.0
    {
        hud_y + HUD_HEIGHT_PT + 8.0
    } else {
        (hud_y - banner_h - 8.0).max(vis_bounds.origin.y + 6.0)
    };
    let banner_frame = NSRect::new(NSPoint::new(hud_x, banner_y), NSSize::new(hud_w, banner_h));
    let banner_win = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            banner_frame,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    banner_win.setOpaque(false);
    banner_win.setBackgroundColor(Some(&NSColor::clearColor()));
    banner_win.setHasShadow(true);
    banner_win.setLevel(1001);
    banner_win.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary,
    );

    let hud_frame = NSRect::new(
        NSPoint::new(hud_x, hud_y),
        NSSize::new(hud_w, HUD_HEIGHT_PT),
    );
    let hud_win = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            hud_frame,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    hud_win.setOpaque(false);
    hud_win.setBackgroundColor(Some(&NSColor::clearColor()));
    hud_win.setHasShadow(true);
    hud_win.setLevel(1001);
    hud_win.setMovableByWindowBackground(true);
    hud_win.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary,
    );

    let ve = NSVisualEffectView::initWithFrame(
        NSVisualEffectView::alloc(mtm),
        NSRect::new(NSPoint::ZERO, hud_frame.size),
    );
    ve.setMaterial(NSVisualEffectMaterial::HUDWindow);
    ve.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    ve.setState(NSVisualEffectState::Active);
    ve.setWantsLayer(true);
    if let Some(layer) = ve.layer() {
        layer.setCornerRadius(12.0);
        unsafe {
            layer.setCornerCurve(kCACornerCurveContinuous);
        }
        layer.setMasksToBounds(true);
        let border = NSColor::separatorColor().CGColor();
        layer.setBorderColor(Some(&border));
        layer.setBorderWidth(1.0);
    }

    let esc_triggered = Arc::new(AtomicBool::new(false));
    let esc_flag = Arc::clone(&esc_triggered);
    let global_esc = pal::macos::MacosGlobalEscMonitor::install(move || {
        esc_flag.store(true, Ordering::Relaxed);
    });

    let state = ScrollSessionState {
        mtm,
        rect,
        primary_h: primary_height_logical,
        format,
        lossless,
        downscale_2x,
        locale,
        locked_crop: None,
        stitcher: None,
        phase: ScrollPhase::Manual,
        scroll_gain: 1.0,
        unchanged_streak: 0,
        paused_by_mouse: false,
        auto_cursor_cg: CGPoint::new(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5),
        limit_reached: false,
        guide_win: Some(guide_win.clone()),
        hud_win: Some(hud_win.clone()),
        guide_banner_win: Some(banner_win.clone()),
        banner_visible: show_guide,
        onboarding_dismissed,
        screen_perm_ok: screen_ok,
        ax_perm_ok: ax_ok,
        host_app_name: host_app_name.clone(),
        perm_label: None,
        perm_btn: None,
        dim_label: None,
        auto_btn: None,
        timer: None,
        global_esc,
        esc_triggered,
        capture_scratch: Vec::new(),
        manual_backoff_step: 0,
        started_at: std::time::Instant::now(),
        used_auto_scroll: false,
    };

    let controller: Retained<ScrollController> = {
        let this = ScrollController::alloc(mtm).set_ivars(ControllerIvars {
            state: RefCell::new(state),
        });
        // SAFETY: `NSObject` 继承初始化, 已通过 `set_ivars` 完成字段初始化.
        unsafe { msg_send![super(this), init] }
    };

    // 预先抓取第 0 帧用于锁定物理裁剪边界及显示初始分辨率
    {
        let mut st = controller.ivars().state.borrow_mut();
        if let Some((w, h)) = st.capture_interior_frame_into() {
            let rgba = std::mem::take(&mut st.capture_scratch);
            st.stitcher = Some(ScrollStitcher::new(w, h, rgba));
        } else {
            st.locked_crop = Some(LockedCrop {
                crop_w: (rect.w * scale).round().max(16.0) as u32,
                crop_h: (rect.h * scale).round().max(16.0) as u32,
                effective_scale: scale,
            });
        }
    }

    let dim_lbl = NSTextField::labelWithString(&NSString::from_str("..."), mtm);
    dim_lbl.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
        11.5,
        unsafe { NSFontWeightMedium },
    )));
    dim_lbl.setTextColor(Some(&NSColor::labelColor()));
    dim_lbl.setFrame(NSRect::new(
        NSPoint::new(14.0, 12.5),
        NSSize::new(196.0, 17.0),
    ));
    ve.addSubview(&dim_lbl);

    let (auto_t, save_t, pin_t, cancel_t, cancel_w) = if zh {
        ("▶ 自动滚动", "完成保存", "贴图", "取消", 56.0)
    } else {
        ("▶ Auto", "Save", "Pin", "Cancel", 64.0)
    };

    let auto_btn = make_hud_btn(
        mtm,
        auto_t,
        214.0,
        96.0,
        &controller,
        sel!(onToggleAuto:),
        false,
    );
    let save_btn = make_hud_btn(
        mtm,
        save_t,
        316.0,
        88.0,
        &controller,
        sel!(onFinishSave:),
        true,
    );
    let pin_btn = make_hud_btn(mtm, pin_t, 410.0, 52.0, &controller, sel!(onPin:), false);
    let cancel_x = 468.0;
    let cancel_btn = make_hud_btn(
        mtm,
        cancel_t,
        cancel_x,
        cancel_w,
        &controller,
        sel!(onCancel:),
        false,
    );
    cancel_btn.setKeyEquivalent(&NSString::from_str("\u{1b}"));
    let help_x = cancel_x + cancel_w + 6.0;
    let help_btn = make_hud_btn(
        mtm,
        "?",
        help_x,
        (hud_w - help_x - 8.0).max(26.0),
        &controller,
        sel!(onToggleGuide:),
        false,
    );

    ve.addSubview(&auto_btn);
    ve.addSubview(&save_btn);
    ve.addSubview(&pin_btn);
    ve.addSubview(&cancel_btn);
    ve.addSubview(&help_btn);

    let banner_ve = NSVisualEffectView::initWithFrame(
        NSVisualEffectView::alloc(mtm),
        NSRect::new(NSPoint::ZERO, banner_frame.size),
    );
    banner_ve.setMaterial(NSVisualEffectMaterial::HUDWindow);
    banner_ve.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    banner_ve.setState(NSVisualEffectState::Active);
    banner_ve.setWantsLayer(true);
    if let Some(layer) = banner_ve.layer() {
        layer.setCornerRadius(12.0);
        unsafe {
            layer.setCornerCurve(kCACornerCurveContinuous);
        }
        layer.setMasksToBounds(true);
        let border = NSColor::separatorColor().CGColor();
        layer.setBorderColor(Some(&border));
        layer.setBorderWidth(1.0);
    }

    let b_title = NSTextField::labelWithString(&NSString::from_str(v6.scroll_guide_title), mtm);
    b_title.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
        12.5,
        unsafe { NSFontWeightMedium },
    )));
    b_title.setTextColor(Some(&NSColor::labelColor()));
    b_title.setFrame(NSRect::new(
        NSPoint::new(14.0, banner_h - 24.0),
        NSSize::new(hud_w - 130.0, 18.0),
    ));
    banner_ve.addSubview(&b_title);

    let dismiss_btn = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str(v6.scroll_guide_dismiss),
            Some(&*controller),
            Some(sel!(onDismissGuide:)),
            mtm,
        )
    };
    dismiss_btn.setBezelStyle(NSBezelStyle::Push);
    dismiss_btn.setFrame(NSRect::new(
        NSPoint::new(hud_w - 102.0, banner_h - 28.0),
        NSSize::new(90.0, 22.0),
    ));
    banner_ve.addSubview(&dismiss_btn);

    let b_steps = NSTextField::labelWithString(&NSString::from_str(v6.scroll_guide_steps), mtm);
    b_steps.setFont(Some(&NSFont::systemFontOfSize(11.5)));
    b_steps.setTextColor(Some(&NSColor::secondaryLabelColor()));
    b_steps.setFrame(NSRect::new(
        NSPoint::new(14.0, banner_h - 46.0),
        NSSize::new(hud_w - 28.0, 18.0),
    ));
    banner_ve.addSubview(&b_steps);

    // 始终构建权限提示与授权按钮 (已授权时隐藏), 确保运行中权限撤销点击「自动滚动」也能正常展示引导
    let perm_msg = format_scroll_perm_hint(locale, screen_ok, ax_ok, host_app_name.as_deref());
    let perm_lbl = NSTextField::wrappingLabelWithString(&NSString::from_str(&perm_msg), mtm);
    perm_lbl.setFont(Some(&NSFont::systemFontOfSize(11.0)));
    perm_lbl.setTextColor(Some(&NSColor::systemOrangeColor()));
    perm_lbl.setMaximumNumberOfLines(2);
    perm_lbl.setFrame(NSRect::new(
        NSPoint::new(14.0, 8.0),
        NSSize::new(hud_w - 186.0, 32.0),
    ));
    perm_lbl.setHidden(screen_ok && ax_ok);
    banner_ve.addSubview(&perm_lbl);
    let perm_label_out = Some(perm_lbl);

    let perm_btn = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str(v6.scroll_guide_open_perm),
            Some(&*controller),
            Some(sel!(onOpenPerm:)),
            mtm,
        )
    };
    perm_btn.setBezelStyle(NSBezelStyle::Push);
    perm_btn.setBezelColor(Some(&NSColor::controlAccentColor()));
    perm_btn.setFrame(NSRect::new(
        NSPoint::new(hud_w - 164.0, 12.0),
        NSSize::new(152.0, 24.0),
    ));
    perm_btn.setHidden(screen_ok && ax_ok);
    banner_ve.addSubview(&perm_btn);
    let perm_btn_out = Some(perm_btn);
    banner_win.setContentView(Some(&banner_ve));

    hud_win.setContentView(Some(&ve));
    hud_win.setDelegate(Some(ProtocolObject::from_ref(&*controller)));

    let timer = unsafe {
        NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
            MANUAL_TICK_BASE_SECS,
            &controller,
            sel!(onTick:),
            None,
            true,
        )
    };

    {
        let mut st = controller.ivars().state.borrow_mut();
        st.perm_label = perm_label_out;
        st.perm_btn = perm_btn_out;
        st.dim_label = Some(dim_lbl);
        st.auto_btn = Some(auto_btn);
        st.timer = Some(timer);
        st.update_hud_labels();
    }

    guide_win.orderFrontRegardless();
    hud_win.orderFrontRegardless();
    if show_guide {
        banner_win.orderFrontRegardless();
    }
    app.run();
    Ok(())
}

fn make_hud_btn(
    mtm: MainThreadMarker,
    title: &str,
    x: f64,
    w: f64,
    target: &ScrollController,
    action: objc2::runtime::Sel,
    accent: bool,
) -> Retained<NSButton> {
    let btn = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str(title),
            Some(target),
            Some(action),
            mtm,
        )
    };
    btn.setBezelStyle(NSBezelStyle::Push);
    btn.setFrame(NSRect::new(NSPoint::new(x, 7.0), NSSize::new(w, 28.0)));
    if accent {
        btn.setBezelColor(Some(&NSColor::controlAccentColor()));
        btn.setKeyEquivalent(&NSString::from_str("\r"));
    }
    btn
}

fn active_screen_visible_frame(mtm: MainThreadMarker, rect: LogicalRect, primary_h: f64) -> NSRect {
    let cx = rect.x + rect.w * 0.5;
    let cy = primary_h - (rect.y + rect.h * 0.5);
    let screens = NSScreen::screens(mtm);
    for screen in screens.iter() {
        let f = screen.frame();
        if cx >= f.origin.x
            && cx <= f.origin.x + f.size.width
            && cy >= f.origin.y
            && cy <= f.origin.y + f.size.height
        {
            return screen.visibleFrame();
        }
    }
    if let Some(first) = NSScreen::mainScreen(mtm) {
        return first.visibleFrame();
    }
    NSRect::new(NSPoint::ZERO, NSSize::new(1440.0, 900.0))
}
