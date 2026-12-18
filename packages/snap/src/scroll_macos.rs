#![allow(unsafe_code)]

use std::cell::RefCell;
use std::ffi::c_void;
use std::io::{BufRead, BufReader, Read};
use std::process::{Command as ProcessCommand, Stdio};
use std::ptr;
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
use crate::export::{
    OutputFormat, downscale_retina_if_enabled, encode_standard_image, encode_with_optional_plugin,
};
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
const AUTO_SCROLL_STOP_AFTER_UNCHANGED: u32 = 8;
/// 滚动截长图定时抓屏基础周期 (110ms); 连续 Unchanged 时按 2x 指数退避, 最多退到 4x (440ms).
const SCROLL_TICK_BASE_SECS: f64 = 0.11;
const SCROLL_TICK_MAX_BACKOFF_STEP: u32 = 2;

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
    auto_scroll: bool,
    unchanged_ticks: u32,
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
    capture_scratch: Vec<u8>,
    capture_backoff_step: u32,
    finished: bool,
}

impl ScrollSessionState {
    /// 抓取当前裁剪区域到复用的 `capture_scratch` 缓冲 (避免每 tick 重新分配整帧像素).
    /// 返回稳定后的逻辑裁剪尺寸 `(w, h)`; 若尚未锁定裁剪则锁定为本次抓取的原始尺寸.
    fn capture_interior_frame_into(&mut self) -> Option<(u32, u32)> {
        // 第 0 帧在引导框显示前走 OptionOnScreenOnly; 第 1..N 帧严格抓取 guide_win (level=1000) 下方,
        // 自动排除 guide_win (1000)、hud_win (1001) 与 guide_banner_win (1001) 全部 3 个自身浮窗.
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
        // 兼容跨屏或亚像素舍入导致的 ±1..8px 尺寸微抖动, 保持与第 0 帧完全一致的列宽供 ScrollStitcher 拼接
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
                if self.limit_reached {
                    if zh {
                        format!("{} × {} px · 已达上限", st.width, st.total_height_px())
                    } else {
                        format!("{} × {} px · Limit", st.width, st.total_height_px())
                    }
                } else {
                    format!("{} × {} px", st.width, st.total_height_px())
                }
            } else {
                "...".to_string()
            };
            lbl.setStringValue(&NSString::from_str(&text));
        }
        if let Some(btn) = &self.auto_btn {
            let title = match (self.auto_scroll, zh) {
                (true, true) => "⏸ 暂停滚动",
                (true, false) => "⏸ Pause",
                (false, true) => "▶ 自动滚动",
                (false, false) => "▶ Auto",
            };
            btn.setTitle(&NSString::from_str(title));
        }
    }

    fn post_scroll_step(&self) {
        let pt = CGPoint::new(
            self.rect.x + self.rect.w * 0.5,
            self.rect.y + self.rect.h * 0.5,
        );
        // SAFETY: CoreGraphics event API takes non-null valid source optional and returns owned CF object released immediately below.
        unsafe {
            let ev = CGEventCreateScrollWheelEvent2(ptr::null(), 0, 1, -44, 0, 0);
            if !ev.is_null() {
                CGEventSetLocation(ev, pt);
                CGEventPost(0, ev);
                CFRelease(ev.cast_const());
            }
        }
    }

    fn warp_cursor_to_scroll_center(&self) {
        let pt = CGPoint::new(
            self.rect.x + self.rect.w * 0.5,
            self.rect.y + self.rect.h * 0.5,
        );
        // SAFETY: Valid finite coordinates within display space.
        unsafe {
            let _ = CGWarpMouseCursorPosition(pt);
        }
    }

    fn shutdown(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        self.auto_scroll = false;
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

        match action {
            FinishAction::Copy => {
                let (w, h, rgba) =
                    downscale_retina_if_enabled(raw_w, raw_h, raw_rgba, scale, self.downscale_2x);
                if let Ok(bytes) = encode_standard_image(w, h, &rgba, self.format)
                    && pal::copy_image_to_clipboard(w, h, &rgba, &bytes, self.format).is_ok()
                {
                    crate::history::record_capture(
                        load_config().save_capture_history,
                        w,
                        h,
                        &rgba,
                        &bytes,
                        self.format,
                    );
                    if self.locale.is_zh() {
                        println!("已复制滚动长图 {w}x{h} 到剪贴板");
                    } else {
                        println!("Copied {w}x{h} scrolling capture to clipboard");
                    }
                }
            }
            FinishAction::Save => {
                let (w, h, rgba) =
                    downscale_retina_if_enabled(raw_w, raw_h, raw_rgba, scale, self.downscale_2x);
                let target = default_pictures_path_for(self.format);
                let opt = (self.lossless != LosslessLevel::Off)
                    .then(|| OptimizePlugin::new(self.lossless));
                let opt_ref = opt.as_ref().map(|p| p as &dyn ExportOptimizePlugin);
                if let Ok(bytes) = encode_with_optional_plugin(w, h, &rgba, self.format, opt_ref)
                    && write_png_bytes(&target, &bytes).is_ok()
                {
                    crate::history::record_capture(
                        load_config().save_capture_history,
                        w,
                        h,
                        &rgba,
                        &bytes,
                        self.format,
                    );
                    if self.locale.is_zh() {
                        println!("已保存滚动长图 {w}x{h} 到 {}", target.display());
                    } else {
                        println!("Saved {w}x{h} scrolling capture to {}", target.display());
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
                    && let Ok(exe) = std::env::current_exe()
                {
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
                        std::mem::forget(child);
                    }
                }
            }
            FinishAction::Cancel => {}
        }
    }
}

#[derive(Clone, Copy)]
enum FinishAction {
    Copy,
    Save,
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
            let outer = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(frame_rect, 6.0, 6.0);
            outer.setLineWidth(2.5);
            NSColor::systemBlueColor().colorWithAlphaComponent(0.92).setStroke();
            outer.stroke();

            let halo_rect = NSRect::new(
                NSPoint::new(GUIDE_OUTSET_PT - 5.0, GUIDE_OUTSET_PT - 5.0),
                NSSize::new(
                    (bounds.size.width - (GUIDE_OUTSET_PT - 5.0) * 2.0).max(8.0),
                    (bounds.size.height - (GUIDE_OUTSET_PT - 5.0) * 2.0).max(8.0),
                ),
            );
            let halo = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(halo_rect, 8.0, 8.0);
            halo.setLineWidth(1.5);
            NSColor::whiteColor().colorWithAlphaComponent(0.42).setStroke();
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
    }

    impl ScrollController {
        #[unsafe(method(onTick:))]
        fn on_tick(&self, timer: &NSTimer) {
            let mut st = self.ivars().state.borrow_mut();
            if st.finished {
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
            let mut backoff = true;
            if let Some((w, h)) = st.capture_interior_frame_into() {
                if st.stitcher.is_none() {
                    let rgba = std::mem::take(&mut st.capture_scratch);
                    st.stitcher = Some(ScrollStitcher::new(w, h, rgba));
                    st.update_hud_labels();
                    backoff = false;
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
                    if let Some(outcome) = outcome {
                        match outcome {
                            ScrollStepOutcome::Unchanged => {
                                if st.auto_scroll {
                                    st.unchanged_ticks = st.unchanged_ticks.saturating_add(1);
                                    if st.unchanged_ticks >= AUTO_SCROLL_STOP_AFTER_UNCHANGED {
                                        st.auto_scroll = false;
                                        st.unchanged_ticks = 0;
                                        st.update_hud_labels();
                                    }
                                }
                            }
                            ScrollStepOutcome::Appended { .. } => {
                                st.unchanged_ticks = 0;
                                st.update_hud_labels();
                                backoff = false;
                            }
                            ScrollStepOutcome::LimitReached { .. } => {
                                st.auto_scroll = false;
                                st.limit_reached = true;
                                st.update_hud_labels();
                            }
                        }
                    }
                }
            }
            if st.auto_scroll {
                st.post_scroll_step();
            }
            // 连续 Unchanged (或抓屏暂不可用) 按 2x 指数退避 110ms -> 220ms -> 440ms; 任意帧变化立刻恢复 110ms.
            if backoff {
                st.capture_backoff_step =
                    (st.capture_backoff_step + 1).min(SCROLL_TICK_MAX_BACKOFF_STEP);
            } else {
                st.capture_backoff_step = 0;
            }
            let delay = SCROLL_TICK_BASE_SECS * f64::from(1_u32 << st.capture_backoff_step);
            timer.setFireDate(&NSDate::dateWithTimeIntervalSinceNow(delay));
        }

        #[unsafe(method(onToggleAuto:))]
        fn on_toggle_auto(&self, _sender: &AnyObject) {
            let mut st = self.ivars().state.borrow_mut();
            if !st.auto_scroll {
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
            }
            st.auto_scroll = !st.auto_scroll;
            st.unchanged_ticks = 0;
            st.capture_backoff_step = 0;
            if let Some(t) = st.timer.as_ref() {
                t.setFireDate(&NSDate::dateWithTimeIntervalSinceNow(SCROLL_TICK_BASE_SECS));
            }
            if st.auto_scroll {
                st.warp_cursor_to_scroll_center();
                st.post_scroll_step();
            }
            st.update_hud_labels();
        }

        #[unsafe(method(onCopy:))]
        fn on_copy(&self, _sender: &AnyObject) {
            self.ivars()
                .state
                .borrow_mut()
                .finish_with_action(FinishAction::Copy);
        }

        #[unsafe(method(onSave:))]
        fn on_save(&self, _sender: &AnyObject) {
            self.ivars()
                .state
                .borrow_mut()
                .finish_with_action(FinishAction::Save);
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
    let hud_w = if zh { 552.0 } else { 532.0 };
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

    let banner_h = if !screen_ok || !ax_ok { 104.0 } else { 66.0 };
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
        let border = NSColor::whiteColor()
            .colorWithAlphaComponent(0.18)
            .CGColor();
        layer.setBorderColor(Some(&border));
        layer.setBorderWidth(1.0);
    }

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
        auto_scroll: false,
        unchanged_ticks: 0,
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
        capture_scratch: Vec::new(),
        capture_backoff_step: 0,
        finished: false,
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
        12.0,
        unsafe { NSFontWeightMedium },
    )));
    dim_lbl.setTextColor(Some(&NSColor::labelColor()));
    dim_lbl.setFrame(NSRect::new(
        NSPoint::new(14.0, 11.0),
        NSSize::new(124.0, 20.0),
    ));
    ve.addSubview(&dim_lbl);

    let (auto_t, copy_t, save_t, pin_t, cancel_t) = if zh {
        ("▶ 自动滚动", "完成复制", "保存", "贴图", "取消")
    } else {
        ("▶ Auto", "Copy", "Save", "Pin", "Cancel")
    };

    let auto_btn = make_hud_btn(
        mtm,
        auto_t,
        140.0,
        96.0,
        &controller,
        sel!(onToggleAuto:),
        false,
    );
    let copy_btn = make_hud_btn(mtm, copy_t, 242.0, 82.0, &controller, sel!(onCopy:), true);
    let save_btn = make_hud_btn(mtm, save_t, 330.0, 56.0, &controller, sel!(onSave:), false);
    let pin_btn = make_hud_btn(mtm, pin_t, 392.0, 52.0, &controller, sel!(onPin:), false);
    let cancel_btn = make_hud_btn(
        mtm,
        cancel_t,
        450.0,
        62.0,
        &controller,
        sel!(onCancel:),
        false,
    );
    let help_btn = make_hud_btn(
        mtm,
        "?",
        516.0,
        hud_w - 524.0,
        &controller,
        sel!(onToggleGuide:),
        false,
    );

    ve.addSubview(&auto_btn);
    ve.addSubview(&copy_btn);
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
        let border = NSColor::whiteColor()
            .colorWithAlphaComponent(0.18)
            .CGColor();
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

    let mut perm_label_out: Option<Retained<NSTextField>> = None;
    let mut perm_btn_out: Option<Retained<NSButton>> = None;
    if !screen_ok || !ax_ok {
        let perm_msg = format_scroll_perm_hint(locale, screen_ok, ax_ok, host_app_name.as_deref());
        let perm_lbl = NSTextField::wrappingLabelWithString(&NSString::from_str(&perm_msg), mtm);
        perm_lbl.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        perm_lbl.setTextColor(Some(&NSColor::systemOrangeColor()));
        perm_lbl.setMaximumNumberOfLines(2);
        perm_lbl.setFrame(NSRect::new(
            NSPoint::new(14.0, 8.0),
            NSSize::new(hud_w - 186.0, 32.0),
        ));
        banner_ve.addSubview(&perm_lbl);
        perm_label_out = Some(perm_lbl);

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
        banner_ve.addSubview(&perm_btn);
        perm_btn_out = Some(perm_btn);
    }
    banner_win.setContentView(Some(&banner_ve));

    hud_win.setContentView(Some(&ve));
    hud_win.setDelegate(Some(ProtocolObject::from_ref(&*controller)));

    let timer = unsafe {
        NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
            0.11,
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
