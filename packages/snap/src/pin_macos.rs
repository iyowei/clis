#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::io::Write;
use std::ptr;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSBezierPath, NSBitmapFormat,
    NSBitmapImageRep, NSColor, NSDeviceRGBColorSpace, NSEvent, NSEventModifierFlags, NSEventType,
    NSFont, NSFontWeightSemibold, NSMenu, NSMenuItem, NSStringDrawing, NSTrackingArea,
    NSTrackingAreaOptions, NSView, NSWindow, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{
    NSAttributedStringKey, NSDictionary, NSPoint, NSRect, NSSize, NSString, NSTimer,
};
use objc2_quartz_core::{CALayer, CATransaction, kCACornerCurveContinuous};

use crate::coords::LogicalRect;
use crate::export::{OutputFormat, downscale_retina_if_enabled, encode_with_optional_plugin};
use crate::i18n::{Locale, V6UiStrings};
use crate::overlay::{default_pictures_path_for, write_png_bytes};
use crate::pal;
use crate::pin::{PIN_READY_TOKEN, PinImageInput};
use crate::plugin::ExportOptimizePlugin;
use crate::plugin::optimize::{LosslessLevel, OptimizePlugin};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum PinHoverZone {
    #[default]
    None,
    Close,
    Copy,
    Zoom,
    Opacity,
}

const MIN_ZOOM: f64 = 0.25;
const MAX_ZOOM: f64 = 4.0;
const MIN_OPACITY: f64 = 0.15;

#[derive(Clone, Copy)]
struct PinColors;

impl PinColors {
    fn font_attr_key() -> &'static NSAttributedStringKey {
        // SAFETY: AppKit `NSFontAttributeName` 全局静态字符串键, 只读引用.
        unsafe {
            unsafe extern "C" {
                static NSFontAttributeName: &'static NSAttributedStringKey;
            }
            NSFontAttributeName
        }
    }

    fn fg_attr_key() -> &'static NSAttributedStringKey {
        // SAFETY: AppKit `NSForegroundColorAttributeName` 全局静态字符串键, 只读引用.
        unsafe {
            unsafe extern "C" {
                static NSForegroundColorAttributeName: &'static NSAttributedStringKey;
            }
            NSForegroundColorAttributeName
        }
    }
}

struct PinHudState {
    locale: Locale,
    zoom: Cell<f64>,
    opacity: Cell<f64>,
    hovered: Cell<bool>,
    hover_zone: Cell<PinHoverZone>,
    hud_text: RefCell<Option<String>>,
}

struct PinHudViewIvars {
    hud: Rc<PinHudState>,
}

struct PinViewIvars {
    mtm: MainThreadMarker,
    input: PinImageInput,
    _bitmap_rep: Retained<NSBitmapImageRep>,
    image_layer: Retained<CALayer>,
    hud_view: Retained<PinHudView>,
    has_transparency: bool,
    base_w: f64,
    base_h: f64,
    hud: Rc<PinHudState>,
    hud_timer: RefCell<Option<Retained<NSTimer>>>,
}

define_class!(
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    #[name = "SnapPinWindow"]
    struct PinWindow;

    impl PinWindow {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            true
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main_window(&self) -> bool {
            true
        }
    }
);

// 轻量透明 HUD 浮层视图: 仅在悬停控键或 Toast 提示变动时绘制极小胶囊, 鼠标事件 100% 穿透至底层 `PinView`,
// 避免任何悬停/缩放/透明度变化触发 4K 贴图 CPU 重绘.
define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = PinHudViewIvars]
    #[name = "SnapPinHudView"]
    struct PinHudView;

    impl PinHudView {
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _point: NSPoint) -> *mut AnyObject {
            ptr::null_mut()
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let hud = &self.ivars().hud;
            let bounds = self.bounds();
            let has_hud = hud.hud_text.borrow().as_ref().is_some_and(|t| !t.is_empty());
            if !hud.hovered.get() && !has_hud {
                return;
            }

            // 悬浮时展示 Apple 级透明浮动控键: 左上 × (仅关此枚) / 顶部缩放徽章 / 右上透明度 / 底部居中 Copy 胶囊 (复制后不关闭)
            if hud.hovered.get() && bounds.size.width >= 38.0 && bounds.size.height >= 38.0 {
                let z = hud.hover_zone.get();
                let c_rect = close_button_rect(bounds);
                let pill = NSBezierPath::bezierPathWithOvalInRect(c_rect);
                if z == PinHoverZone::Close {
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.92, 0.24, 0.22, 0.94).setFill();
                } else {
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.11, 0.11, 0.13, 0.78).setFill();
                }
                pill.fill();
                pill.setLineWidth(0.75);
                NSColor::whiteColor().colorWithAlphaComponent(0.32).setStroke();
                pill.stroke();

                let cx = c_rect.origin.x + c_rect.size.width * 0.5;
                let cy = c_rect.origin.y + c_rect.size.height * 0.5;
                let arm = c_rect.size.width * 0.22;
                let x_path = NSBezierPath::bezierPath();
                x_path.moveToPoint(NSPoint::new(cx - arm, cy - arm));
                x_path.lineToPoint(NSPoint::new(cx + arm, cy + arm));
                x_path.moveToPoint(NSPoint::new(cx + arm, cy - arm));
                x_path.lineToPoint(NSPoint::new(cx - arm, cy + arm));
                x_path.setLineWidth(1.55);
                x_path.setLineCapStyle(objc2_app_kit::NSLineCapStyle::Round);
                NSColor::whiteColor().colorWithAlphaComponent(0.95).setStroke();
                x_path.stroke();

                if let Some(zr) = zoom_pill_rect(bounds) {
                    draw_pin_pill_text(
                        zr,
                        &format!("{:.0}%", hud.zoom.get() * 100.0),
                        z == PinHoverZone::Zoom,
                        false,
                    );
                }
                if let Some(or) = opacity_pill_rect(bounds) {
                    draw_pin_pill_text(
                        or,
                        &format!("α{:.0}%", hud.opacity.get() * 100.0),
                        z == PinHoverZone::Opacity,
                        false,
                    );
                }
                if let Some(cr) = copy_button_rect(bounds) {
                    let label = if hud.locale.is_zh() { "复制" } else { "Copy" };
                    draw_pin_pill_text(cr, label, z == PinHoverZone::Copy, true);
                }
            }

            // 滚轮缩放 / 透明度 / 复制提示胶囊 HUD
            if let Some(ref text) = *hud.hud_text.borrow()
                && !text.is_empty()
            {
                let font = NSFont::monospacedDigitSystemFontOfSize_weight(
                    11.5,
                    unsafe { NSFontWeightSemibold },
                );
                let fg = NSColor::whiteColor();
                let keys = [PinColors::font_attr_key(), PinColors::fg_attr_key()];
                let font_obj: &AnyObject =
                    unsafe { &*((&*font) as *const NSFont as *const AnyObject) };
                let fg_obj: &AnyObject =
                    unsafe { &*((&*fg) as *const NSColor as *const AnyObject) };
                let vals = [font_obj, fg_obj];
                let attrs =
                    NSDictionary::<NSAttributedStringKey, AnyObject>::from_slices(&keys, &vals);
                let ns_str = NSString::from_str(text);
                let text_sz = unsafe { ns_str.sizeWithAttributes(Some(&attrs)) };
                let pill_w = (text_sz.width + 18.0).min((bounds.size.width - 12.0).max(40.0));
                let pill_h = 22.0;
                let px = ((bounds.size.width - pill_w) * 0.5).max(4.0);
                let bottom_offset: f64 =
                    if hud.hovered.get() && copy_button_rect(bounds).is_some() {
                        42.0
                    } else {
                        10.0
                    };
                let py = bottom_offset
                    .min((bounds.size.height - pill_h) * 0.5)
                    .max(4.0);
                let pill_rect = NSRect::new(NSPoint::new(px, py), NSSize::new(pill_w, pill_h));
                let bg =
                    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(pill_rect, 11.0, 11.0);
                NSColor::colorWithSRGBRed_green_blue_alpha(0.08, 0.08, 0.10, 0.84).setFill();
                bg.fill();
                bg.setLineWidth(0.6);
                NSColor::whiteColor().colorWithAlphaComponent(0.22).setStroke();
                bg.stroke();

                let tx = px + (pill_w - text_sz.width) * 0.5;
                let ty = py + (pill_h - text_sz.height) * 0.5;
                unsafe {
                    ns_str.drawAtPoint_withAttributes(NSPoint::new(tx, ty), Some(&attrs));
                }
            }
        }
    }
);

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = PinViewIvars]
    #[name = "SnapPinView"]
    struct PinView;

    impl PinView {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, event: &NSEvent) {
            let iv = self.ivars();
            iv.hud.hovered.set(true);
            let pt = self.convertPoint_fromView(event.locationInWindow(), None);
            iv.hud.hover_zone.set(hit_pin_hover_zone(self.bounds(), pt));
            iv.hud_view.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            let iv = self.ivars();
            iv.hud.hovered.set(true);
            let pt = self.convertPoint_fromView(event.locationInWindow(), None);
            let zone = hit_pin_hover_zone(self.bounds(), pt);
            if zone != iv.hud.hover_zone.get() {
                iv.hud.hover_zone.set(zone);
                iv.hud_view.setNeedsDisplay(true);
            }
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            let iv = self.ivars();
            iv.hud.hovered.set(false);
            iv.hud.hover_zone.set(PinHoverZone::None);
            iv.hud_view.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let bounds = self.bounds();
            let pt = self.convertPoint_fromView(event.locationInWindow(), None);
            match hit_pin_hover_zone(bounds, pt) {
                PinHoverZone::Close => {
                    self.close_this_pin();
                    return;
                }
                PinHoverZone::Copy => {
                    self.copy_to_clipboard();
                    return;
                }
                PinHoverZone::Zoom => {
                    self.apply_zoom(1.0);
                    self.show_hud("100%");
                    return;
                }
                PinHoverZone::Opacity => {
                    self.cycle_opacity();
                    return;
                }
                PinHoverZone::None => {}
            }
            if event.clickCount() == 2 {
                self.copy_to_clipboard();
                return;
            }
            if let Some(win) = self.window() {
                win.performWindowDragWithEvent(event);
            }
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            let iv = self.ivars();
            let flags = event.modifierFlags();
            let opacity_mode = flags.contains(NSEventModifierFlags::Shift)
                || flags.contains(NSEventModifierFlags::Option);

            // Shift + 滚轮时 macOS 可能将纵向滚轮重映射为横向 deltaX, 故取主轴幅度较大者
            let dy = if event.scrollingDeltaY().abs() >= event.scrollingDeltaX().abs() {
                event.scrollingDeltaY()
            } else {
                event.scrollingDeltaX()
            };
            if dy.abs() < f64::EPSILON {
                return;
            }

            let step = if event.hasPreciseScrollingDeltas() {
                dy * 0.0045
            } else {
                dy * 0.08
            };

            if opacity_mode {
                let next_alpha = (iv.hud.opacity.get() + step).clamp(MIN_OPACITY, 1.0);
                iv.hud.opacity.set(next_alpha);
                if let Some(win) = self.window() {
                    win.setAlphaValue(next_alpha);
                }
                self.show_hud(&format!("α {:.0}%", next_alpha * 100.0));
                return;
            }

            let factor = (1.0 + step).clamp(0.75, 1.32);
            let old_zoom = iv.hud.zoom.get();
            let next_zoom = (old_zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
            if (next_zoom - old_zoom).abs() < 0.0005 {
                self.show_hud(&format!("{:.0}%", next_zoom * 100.0));
                return;
            }
            self.apply_zoom(next_zoom);
            self.show_hud(&format!("{:.0}%", next_zoom * 100.0));
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            // 禁止长按连击穿透; Esc 关闭全部钉选贴图, Backspace/Delete/Cmd+W 仅关此枚
            if event.isARepeat() {
                return;
            }
            let code = event.keyCode();
            let cmd = event.modifierFlags().contains(NSEventModifierFlags::Command);
            match code {
                // Esc (53) 关闭屏幕上的全部 Pin
                53 => self.close_all_pins(),
                // Backspace (51) / Forward Delete (117) / Cmd+W (13) 仅关闭当前 Pin
                51 | 117 => self.close_this_pin(),
                13 if cmd => self.close_this_pin(),
                // '0' (29) / KP 0 (82)
                29 | 82 if !cmd => self.reset_view(),
                // 'c' (8)
                8 if cmd => self.copy_to_clipboard(),
                // 's' (1)
                1 if cmd => self.save_to_disk(),
                // 'o' (31)
                31 if cmd => self.run_local_ocr(),
                _ => {}
            }
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            let mtm = self.ivars().mtm;
            let locale = self.ivars().hud.locale;
            let zh = locale.is_zh();
            let v6 = V6UiStrings::for_locale(locale);
            let menu = NSMenu::new(mtm);
            let items = if zh {
                [
                    (v6.pin_copy_tip, sel!(onMenuCopy:)),
                    ("保存文件 (⌘S)", sel!(onMenuSave:)),
                    ("本地离线 OCR 取字 (⌘O)", sel!(onMenuOcr:)),
                    ("重置缩放与透明度 (0)", sel!(onMenuReset:)),
                    (v6.pin_close_tip, sel!(onMenuClose:)),
                    (v6.pin_esc_hint, sel!(onMenuCloseAll:)),
                ]
            } else {
                [
                    (v6.pin_copy_tip, sel!(onMenuCopy:)),
                    ("Save to Pictures (⌘S)", sel!(onMenuSave:)),
                    ("Local Offline OCR (⌘O)", sel!(onMenuOcr:)),
                    ("Reset Zoom & Opacity (0)", sel!(onMenuReset:)),
                    (v6.pin_close_tip, sel!(onMenuClose:)),
                    (v6.pin_esc_hint, sel!(onMenuCloseAll:)),
                ]
            };
            for (title, action) in items {
                let item = unsafe {
                    NSMenuItem::initWithTitle_action_keyEquivalent(
                        NSMenuItem::alloc(mtm),
                        &NSString::from_str(title),
                        Some(action),
                        &NSString::from_str(""),
                    )
                };
                unsafe { item.setTarget(Some(self)) };
                menu.addItem(&item);
            }
            NSMenu::popUpContextMenu_withEvent_forView(&menu, event, self);
        }

        #[unsafe(method(onMenuCopy:))]
        fn on_menu_copy(&self, _sender: &AnyObject) {
            self.copy_to_clipboard();
        }

        #[unsafe(method(onMenuSave:))]
        fn on_menu_save(&self, _sender: &AnyObject) {
            self.save_to_disk();
        }

        #[unsafe(method(onMenuOcr:))]
        fn on_menu_ocr(&self, _sender: &AnyObject) {
            self.run_local_ocr();
        }

        #[unsafe(method(onMenuReset:))]
        fn on_menu_reset(&self, _sender: &AnyObject) {
            self.reset_view();
        }

        #[unsafe(method(onMenuClose:))]
        fn on_menu_close(&self, _sender: &AnyObject) {
            self.close_this_pin();
        }

        #[unsafe(method(onMenuCloseAll:))]
        fn on_menu_close_all(&self, _sender: &AnyObject) {
            self.close_all_pins();
        }

        #[unsafe(method(onHudTimeout:))]
        fn on_hud_timeout(&self, _timer: &NSTimer) {
            let iv = self.ivars();
            *iv.hud.hud_text.borrow_mut() = None;
            *iv.hud_timer.borrow_mut() = None;
            iv.hud_view.setNeedsDisplay(true);
        }
    }
);

impl PinView {
    fn apply_zoom(&self, zoom: f64) {
        let iv = self.ivars();
        iv.hud.zoom.set(zoom);
        if let Some(win) = self.window() {
            let old = win.frame();
            let mid_x = old.origin.x + old.size.width * 0.5;
            let mid_y = old.origin.y + old.size.height * 0.5;
            let nw = (iv.base_w * zoom).round().max(32.0);
            let nh = (iv.base_h * zoom).round().max(32.0);
            let next = NSRect::new(
                NSPoint::new((mid_x - nw * 0.5).round(), (mid_y - nh * 0.5).round()),
                NSSize::new(nw, nh),
            );
            let local_bounds = NSRect::new(NSPoint::ZERO, NSSize::new(nw, nh));
            CATransaction::begin();
            CATransaction::setDisableActions(true);
            win.setFrame_display(next, true);
            iv.image_layer.setFrame(local_bounds);
            if !iv.has_transparency {
                let r = 8.0_f64.min(nw * 0.25).min(nh * 0.25);
                iv.image_layer.setCornerRadius(r);
            }
            iv.hud_view.setFrame(local_bounds);
            CATransaction::commit();
            win.invalidateShadow();
        }
        iv.hud_view.setNeedsDisplay(true);
    }

    fn cycle_opacity(&self) {
        let iv = self.ivars();
        let cur = iv.hud.opacity.get();
        let next = if cur > 0.85 {
            0.70
        } else if cur > 0.55 {
            0.40
        } else {
            1.0
        };
        iv.hud.opacity.set(next);
        if let Some(win) = self.window() {
            win.setAlphaValue(next);
        }
        self.show_hud(&format!("α {:.0}%", next * 100.0));
        iv.hud_view.setNeedsDisplay(true);
    }

    fn reset_view(&self) {
        let iv = self.ivars();
        iv.hud.opacity.set(1.0);
        if let Some(win) = self.window() {
            win.setAlphaValue(1.0);
        }
        self.apply_zoom(1.0);
        self.show_hud("100%");
    }

    fn show_hud(&self, msg: &str) {
        let iv = self.ivars();
        if let Some(prev) = iv.hud_timer.borrow_mut().take() {
            prev.invalidate();
        }
        *iv.hud.hud_text.borrow_mut() = Some(msg.to_string());
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
                1.2,
                self,
                sel!(onHudTimeout:),
                None,
                false,
            )
        };
        *iv.hud_timer.borrow_mut() = Some(timer);
        iv.hud_view.setNeedsDisplay(true);
    }

    fn encoded_export(&self, level: LosslessLevel) -> Result<(u32, u32, Vec<u8>, Vec<u8>), String> {
        let iv = self.ivars();
        let (w, h, rgba) = downscale_retina_if_enabled(
            iv.input.width,
            iv.input.height,
            iv.input.rgba.clone(),
            iv.input.source_scale,
            iv.input.downscale_2x,
        );
        if iv.input.output_format == OutputFormat::Png
            && level == iv.input.lossless_level
            && w == iv.input.width
            && h == iv.input.height
            && let Some(ref pre) = iv.input.pre_encoded_png
        {
            return Ok((w, h, rgba, pre.clone()));
        }
        let opt = (level != LosslessLevel::Off).then(|| OptimizePlugin::new(level));
        let opt_ref = opt.as_ref().map(|p| p as &dyn ExportOptimizePlugin);
        let bytes = encode_with_optional_plugin(w, h, &rgba, iv.input.output_format, opt_ref)?;
        Ok((w, h, rgba, bytes))
    }

    fn copy_to_clipboard(&self) {
        let iv = self.ivars();
        if let Ok((w, h, rgba, bytes)) = self.encoded_export(LosslessLevel::Off)
            && pal::copy_image_to_clipboard(w, h, &rgba, &bytes, iv.input.output_format).is_ok()
        {
            crate::history::record_capture(
                crate::config::load_config().save_capture_history,
                w,
                h,
                &rgba,
                &bytes,
                iv.input.output_format,
            );
            self.show_hud(V6UiStrings::for_locale(iv.hud.locale).pin_copied);
        }
    }

    fn save_to_disk(&self) {
        let iv = self.ivars();
        if let Ok((w, h, rgba, bytes)) = self.encoded_export(iv.input.lossless_level) {
            let target = default_pictures_path_for(iv.input.output_format);
            if write_png_bytes(&target, &bytes).is_ok() {
                crate::history::record_capture(
                    crate::config::load_config().save_capture_history,
                    w,
                    h,
                    &rgba,
                    &bytes,
                    iv.input.output_format,
                );
                self.show_hud(if iv.hud.locale.is_zh() {
                    "已保存 ✓"
                } else {
                    "Saved ✓"
                });
            }
        }
    }

    fn run_local_ocr(&self) {
        let iv = self.ivars();
        match crate::ocr::recognize_text_local(
            iv.input.width,
            iv.input.height,
            &iv.input.rgba,
            iv.hud.locale,
        ) {
            Ok(txt) if !txt.is_empty() && pal::copy_text_to_clipboard(&txt).is_ok() => {
                self.show_hud("OCR ✓");
            }
            _ => {
                self.show_hud(if iv.hud.locale.is_zh() {
                    "无文字"
                } else {
                    "No Text"
                });
            }
        }
    }

    fn close_this_pin(&self) {
        let iv = self.ivars();
        unregister_pin_pid();
        if let Some(prev) = iv.hud_timer.borrow_mut().take() {
            prev.invalidate();
        }
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        // SAFETY: 退出前显式清空 GPU `CALayer.contents` 引用再移出层级, 避免贴图 CGImage 残留.
        unsafe {
            iv.image_layer.setContents(None);
        }
        iv.image_layer.removeFromSuperlayer();
        CATransaction::commit();
        if let Some(win) = self.window() {
            win.orderOut(None);
        }
        let app = NSApplication::sharedApplication(iv.mtm);
        // 先隐藏自身把键盘焦点平顺归还下方窗户, 避免其余 Pin 兄弟进程误收连带关闭信号
        app.hide(None);
        app.stop(None);
        if let Some(ev) = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
            NSEventType::ApplicationDefined,
            NSPoint::ZERO,
            NSEventModifierFlags::empty(),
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

    fn close_all_pins(&self) {
        let my_pid = std::process::id();
        if let Some(dir) = verified_pin_registry_dir()
            && let Ok(entries) = std::fs::read_dir(&dir)
        {
            for entry in entries.flatten() {
                if !entry.file_type().is_ok_and(|t| t.is_file()) {
                    continue;
                }
                let name = entry.file_name();
                if let Ok(pid) = name.to_string_lossy().parse::<u32>()
                    && pid > 1
                    && pid != my_pid
                    && let Ok(pid_i32) = i32::try_from(pid)
                {
                    let _ = std::fs::remove_file(entry.path());
                    if pid_matches_current_snap_exe(pid_i32) {
                        // SAFETY: 上行已通过 `proc_pidpath` 确认目标进程与当前 `snap` 可执行文件一致且 PID > 1.
                        unsafe {
                            let _ = libc::kill(pid_i32, libc::SIGTERM);
                        }
                    }
                }
            }
        }
        self.close_this_pin();
    }
}

pub fn run_pin_window_macos(
    input: PinImageInput,
    initial_rect: LogicalRect,
    primary_height_logical: f64,
    locale: Locale,
) -> Result<(), String> {
    let mtm = MainThreadMarker::new()
        .ok_or_else(|| "macOS pin window requires main thread".to_string())?;
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let has_transparency = input.rgba.as_chunks::<4>().0.iter().any(|px| px[3] < 250);
    let bitmap_rep = build_premultiplied_bitmap_rep(input.width, input.height, &input.rgba)?;

    let ns_y = primary_height_logical - (initial_rect.y + initial_rect.h);
    let frame = NSRect::new(
        NSPoint::new(initial_rect.x, ns_y),
        NSSize::new(initial_rect.w.max(32.0), initial_rect.h.max(32.0)),
    );

    let window: Retained<PinWindow> = unsafe {
        msg_send![
            PinWindow::alloc(mtm),
            initWithContentRect: frame,
            styleMask: NSWindowStyleMask::Borderless,
            backing: NSBackingStoreType::Buffered,
            defer: false
        ]
    };
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    window.setHasShadow(true);
    window.setLevel(999);
    window.setAcceptsMouseMovedEvents(true);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary,
    );

    let base_w = initial_rect.w.max(32.0);
    let base_h = initial_rect.h.max(32.0);
    let view_frame = NSRect::new(NSPoint::ZERO, NSSize::new(base_w, base_h));
    let hud_state = Rc::new(PinHudState {
        locale,
        zoom: Cell::new(1.0),
        opacity: Cell::new(1.0),
        hovered: Cell::new(false),
        hover_zone: Cell::new(PinHoverZone::None),
        hud_text: RefCell::new(None),
    });
    let hud_view: Retained<PinHudView> = {
        let this = PinHudView::alloc(mtm).set_ivars(PinHudViewIvars {
            hud: Rc::clone(&hud_state),
        });
        unsafe { msg_send![super(this), initWithFrame: view_frame] }
    };
    hud_view.setWantsLayer(true);

    // GPU-backed `CALayer` 承载贴图 `CGImage`, 悬停/缩放/透明度变化零 CPU 重绘
    let image_layer = CALayer::layer();
    image_layer.setFrame(view_frame);
    let cg_ptr: *mut AnyObject = unsafe { msg_send![&*bitmap_rep, CGImage] };
    if !cg_ptr.is_null() {
        // SAFETY: `NSBitmapImageRep.CGImage` 返回有效 `CGImageRef`, `CALayer::setContents` 会对其执行 retain.
        unsafe {
            image_layer.setContents(Some(&*cg_ptr));
        }
    }
    if !has_transparency {
        let r = 8.0_f64.min(base_w * 0.25).min(base_h * 0.25);
        image_layer.setCornerRadius(r);
        unsafe {
            image_layer.setCornerCurve(kCACornerCurveContinuous);
        }
        image_layer.setMasksToBounds(true);
        let border_c = NSColor::whiteColor()
            .colorWithAlphaComponent(0.24)
            .CGColor();
        image_layer.setBorderColor(Some(&border_c));
        image_layer.setBorderWidth(0.75);
    }

    let view: Retained<PinView> = {
        let this = PinView::alloc(mtm).set_ivars(PinViewIvars {
            mtm,
            input,
            _bitmap_rep: bitmap_rep,
            image_layer: image_layer.clone(),
            hud_view: hud_view.clone(),
            has_transparency,
            base_w,
            base_h,
            hud: hud_state,
            hud_timer: RefCell::new(None),
        });
        unsafe { msg_send![super(this), initWithFrame: view_frame] }
    };
    view.setWantsLayer(true);
    if let Some(root_layer) = view.layer() {
        root_layer.addSublayer(&image_layer);
    }
    view.addSubview(&hud_view);

    let track_opts = NSTrackingAreaOptions::MouseEnteredAndExited
        | NSTrackingAreaOptions::MouseMoved
        | NSTrackingAreaOptions::ActiveAlways
        | NSTrackingAreaOptions::InVisibleRect;
    let track = unsafe {
        NSTrackingArea::initWithRect_options_owner_userInfo(
            NSTrackingArea::alloc(),
            NSRect::ZERO,
            track_opts,
            Some(&view),
            None,
        )
    };
    view.addTrackingArea(&track);

    window.setContentView(Some(&view));
    let _ = window.makeFirstResponder(Some(&view));
    window.orderFrontRegardless();
    window.invalidateShadow();

    register_pin_pid();
    println!("{PIN_READY_TOKEN}");
    let _ = std::io::stdout().flush();

    app.run();
    unregister_pin_pid();
    Ok(())
}

unsafe extern "C" {
    fn proc_pidpath(
        pid: libc::c_int,
        buffer: *mut std::ffi::c_void,
        buffersize: u32,
    ) -> libc::c_int;
}

fn pid_matches_current_snap_exe(pid: i32) -> bool {
    if pid <= 1 {
        return false;
    }
    let Ok(self_exe) = std::env::current_exe() else {
        return false;
    };
    let Ok(self_canon) = std::fs::canonicalize(self_exe) else {
        return false;
    };
    let mut buf = [0_u8; 4096];
    // SAFETY: `buf` 为 4096 字节栈可写缓冲区, `proc_pidpath` 为 macOS libSystem 标准进程路径查询函数.
    let len = unsafe {
        proc_pidpath(
            pid as libc::c_int,
            buf.as_mut_ptr().cast(),
            buf.len() as u32,
        )
    };
    if len <= 0 {
        return false;
    }
    let len_u = (len as usize).min(buf.len());
    let Ok(raw_path) = std::str::from_utf8(&buf[..len_u]) else {
        return false;
    };
    std::fs::canonicalize(raw_path).is_ok_and(|target| target == self_canon)
}

fn pin_registry_dir() -> std::path::PathBuf {
    // SAFETY: POSIX `geteuid()` 无副作用.
    let uid = unsafe { libc::geteuid() };
    std::env::temp_dir().join(format!("snap-pins-{uid}"))
}

fn verified_pin_registry_dir() -> Option<std::path::PathBuf> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let dir = pin_registry_dir();
    let _ = std::fs::create_dir_all(&dir);
    let meta = std::fs::symlink_metadata(&dir).ok()?;
    // SAFETY: POSIX `geteuid()` 无副作用.
    let my_uid = unsafe { libc::geteuid() };
    if meta.file_type().is_symlink() || !meta.is_dir() || meta.uid() != my_uid {
        return None;
    }
    let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    Some(dir)
}

fn register_pin_pid() {
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = verified_pin_registry_dir() {
        let p = dir.join(std::process::id().to_string());
        let _ = std::fs::remove_file(&p);
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&p)
        {
            let _ = f.write_all(b"pin");
        }
    }
}

fn unregister_pin_pid() {
    if let Some(dir) = verified_pin_registry_dir() {
        let p = dir.join(std::process::id().to_string());
        if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_file()) {
            let _ = std::fs::remove_file(p);
        }
    }
}

fn close_button_rect(bounds: NSRect) -> NSRect {
    let d = 22.0;
    let pad = 8.0;
    NSRect::new(
        NSPoint::new(pad, (bounds.size.height - d - pad).max(4.0)),
        NSSize::new(d, d),
    )
}

fn zoom_pill_rect(bounds: NSRect) -> Option<NSRect> {
    if bounds.size.width < 118.0 || bounds.size.height < 60.0 {
        return None;
    }
    let w = 44.0;
    let h = 20.0;
    let pad = 8.0;
    Some(NSRect::new(
        NSPoint::new(
            (bounds.size.width - w) * 0.5,
            (bounds.size.height - h - pad).max(4.0),
        ),
        NSSize::new(w, h),
    ))
}

fn opacity_pill_rect(bounds: NSRect) -> Option<NSRect> {
    if bounds.size.width < 168.0 || bounds.size.height < 60.0 {
        return None;
    }
    let w = 46.0;
    let h = 20.0;
    let pad = 8.0;
    Some(NSRect::new(
        NSPoint::new(
            (bounds.size.width - w - pad).max(4.0),
            (bounds.size.height - h - pad).max(4.0),
        ),
        NSSize::new(w, h),
    ))
}

fn copy_button_rect(bounds: NSRect) -> Option<NSRect> {
    if bounds.size.width < 72.0 || bounds.size.height < 64.0 {
        return None;
    }
    let w = 72.0_f64.min(bounds.size.width - 16.0).max(52.0);
    let h = 24.0;
    Some(NSRect::new(
        NSPoint::new((bounds.size.width - w) * 0.5, 10.0),
        NSSize::new(w, h),
    ))
}

fn hit_pin_hover_zone(bounds: NSRect, pt: NSPoint) -> PinHoverZone {
    if bounds.size.width < 38.0 || bounds.size.height < 38.0 {
        return PinHoverZone::None;
    }
    if point_in_rect(pt, close_button_rect(bounds)) {
        return PinHoverZone::Close;
    }
    if copy_button_rect(bounds).is_some_and(|r| point_in_rect(pt, r)) {
        return PinHoverZone::Copy;
    }
    if zoom_pill_rect(bounds).is_some_and(|r| point_in_rect(pt, r)) {
        return PinHoverZone::Zoom;
    }
    if opacity_pill_rect(bounds).is_some_and(|r| point_in_rect(pt, r)) {
        return PinHoverZone::Opacity;
    }
    PinHoverZone::None
}

fn draw_pin_pill_text(rect: NSRect, label: &str, hovered: bool, light_style: bool) {
    let rad = rect.size.height * 0.5;
    let pill = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect, rad, rad);
    if light_style {
        let a = if hovered { 0.96 } else { 0.88 };
        NSColor::colorWithSRGBRed_green_blue_alpha(0.98, 0.98, 0.99, a).setFill();
        pill.fill();
        pill.setLineWidth(0.7);
        NSColor::blackColor()
            .colorWithAlphaComponent(0.18)
            .setStroke();
        pill.stroke();
    } else {
        let a = if hovered { 0.88 } else { 0.72 };
        NSColor::colorWithSRGBRed_green_blue_alpha(0.10, 0.10, 0.12, a).setFill();
        pill.fill();
        pill.setLineWidth(0.7);
        NSColor::whiteColor()
            .colorWithAlphaComponent(0.28)
            .setStroke();
        pill.stroke();
    }

    let font =
        NSFont::monospacedDigitSystemFontOfSize_weight(11.0, unsafe { NSFontWeightSemibold });
    let fg = if light_style {
        NSColor::colorWithSRGBRed_green_blue_alpha(0.08, 0.08, 0.10, 1.0)
    } else {
        NSColor::whiteColor()
    };
    let keys = [PinColors::font_attr_key(), PinColors::fg_attr_key()];
    let font_obj: &AnyObject = unsafe { &*((&*font) as *const NSFont as *const AnyObject) };
    let fg_obj: &AnyObject = unsafe { &*((&*fg) as *const NSColor as *const AnyObject) };
    let vals = [font_obj, fg_obj];
    let attrs = NSDictionary::<NSAttributedStringKey, AnyObject>::from_slices(&keys, &vals);
    let ns_str = NSString::from_str(label);
    let text_sz = unsafe { ns_str.sizeWithAttributes(Some(&attrs)) };
    let tx = rect.origin.x + (rect.size.width - text_sz.width) * 0.5;
    let ty = rect.origin.y + (rect.size.height - text_sz.height) * 0.5;
    unsafe {
        ns_str.drawAtPoint_withAttributes(NSPoint::new(tx, ty), Some(&attrs));
    }
}

fn point_in_rect(pt: NSPoint, r: NSRect) -> bool {
    pt.x >= r.origin.x
        && pt.x <= r.origin.x + r.size.width
        && pt.y >= r.origin.y
        && pt.y <= r.origin.y + r.size.height
}

fn build_premultiplied_bitmap_rep(
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<Retained<NSBitmapImageRep>, String> {
    let row_bytes = (width as usize)
        .checked_mul(4)
        .ok_or_else(|| "pin image width overflow".to_string())?;
    let total = row_bytes
        .checked_mul(height as usize)
        .ok_or_else(|| "pin image size overflow".to_string())?;
    if rgba.len() != total {
        return Err(format!(
            "pin buffer size mismatch: expected {total}, got {}",
            rgba.len()
        ));
    }

    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            ptr::null_mut(),
            width as isize,
            height as isize,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            NSBitmapFormat::empty(),
            row_bytes as isize,
            32,
        )
    }
    .ok_or_else(|| "failed to allocate NSBitmapImageRep".to_string())?;

    let dst_ptr = rep.bitmapData();
    if dst_ptr.is_null() {
        return Err("NSBitmapImageRep bitmapData returned null".to_string());
    }

    // 转为预乘 Alpha (NSBitmapImageRep 默认期望 premultiplied RGBA), 杜绝透明裁剪边缘黑边
    let mut premul = Vec::with_capacity(total);
    for px in rgba.as_chunks::<4>().0 {
        let a = u16::from(px[3]);
        if a == 255 {
            premul.extend_from_slice(px);
        } else if a == 0 {
            premul.extend_from_slice(&[0, 0, 0, 0]);
        } else {
            premul.push(((u16::from(px[0]) * a + 127) / 255) as u8);
            premul.push(((u16::from(px[1]) * a + 127) / 255) as u8);
            premul.push(((u16::from(px[2]) * a + 127) / 255) as u8);
            premul.push(px[3]);
        }
    }

    // SAFETY: `rep.bitmapData()` 分配了 `total` 字节 (`row_bytes * height`) 且由 `rep` 自有管理.
    unsafe {
        ptr::copy_nonoverlapping(premul.as_ptr(), dst_ptr, total);
    }

    Ok(rep)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proc_pidpath_allows_self_and_rejects_system_pid_one() {
        assert!(pid_matches_current_snap_exe(std::process::id() as i32));
        assert!(!pid_matches_current_snap_exe(1));
        assert!(!pid_matches_current_snap_exe(0));
        assert!(!pid_matches_current_snap_exe(-1));
    }
}
