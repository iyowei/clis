#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::io::Write;
use std::ptr;
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSBezierPath, NSBitmapFormat,
    NSBitmapImageRep, NSColor, NSColorSpace, NSEvent, NSEventModifierFlags, NSEventType, NSFont,
    NSFontWeightSemibold, NSGraphicsContext, NSMenu, NSMenuItem, NSScreen, NSStringDrawing,
    NSTrackingArea, NSTrackingAreaOptions, NSView, NSWindow, NSWindowCollectionBehavior,
    NSWindowDelegate, NSWindowStyleMask,
};
use objc2_foundation::{
    NSAttributedStringKey, NSDictionary, NSNotification, NSObject, NSObjectProtocol, NSPoint,
    NSRect, NSSize, NSString, NSTimer,
};
use objc2_quartz_core::{
    CALayer, CATransaction, kCACornerCurveContinuous, kCAFilterTrilinear, kCAGravityResizeAspect,
};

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
    Save,
    OpacitySlider,
}

const MIN_ZOOM: f64 = 0.25;
const MAX_ZOOM: f64 = 4.0;
const MIN_OPACITY: f64 = 0.15;

struct PinBarLayout {
    bar: NSRect,
    close: NSRect,
    copy: Option<NSRect>,
    save: Option<NSRect>,
    divider_x: Option<f64>,
    slider_hit: Option<NSRect>,
    slider_track: Option<NSRect>,
}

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
    dragging_opacity: Cell<bool>,
    hud_text: RefCell<Option<String>>,
}

struct PinHudViewIvars {
    mtm: MainThreadMarker,
    hud: Rc<PinHudState>,
}

struct PinWindowDelegateIvars {
    hud: Rc<PinHudState>,
    hud_view: Retained<PinHudView>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = PinWindowDelegateIvars]
    #[name = "SnapPinWindowDelegate"]
    struct PinWindowDelegate;

    unsafe impl NSObjectProtocol for PinWindowDelegate {}

    unsafe impl NSWindowDelegate for PinWindowDelegate {
        #[unsafe(method(windowDidMove:))]
        fn window_did_move(&self, _notification: &NSNotification) {
            self.refresh_sticky_hud();
        }

        #[unsafe(method(windowDidChangeScreen:))]
        fn window_did_change_screen(&self, _notification: &NSNotification) {
            self.refresh_sticky_hud();
        }
    }
);

impl PinWindowDelegate {
    fn refresh_sticky_hud(&self) {
        let iv = self.ivars();
        let has_hud = iv
            .hud
            .hud_text
            .borrow()
            .as_ref()
            .is_some_and(|t| !t.is_empty());
        if iv.hud.hovered.get() || iv.hud.dragging_opacity.get() || has_hud {
            iv.hud_view.setNeedsDisplay(true);
        }
    }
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
    opened_at: std::time::Instant,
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
            let iv = self.ivars();
            let hud = &iv.hud;
            let bounds = self.bounds();
            let has_hud = hud.hud_text.borrow().as_ref().is_some_and(|t| !t.is_empty());
            if !hud.hovered.get() && !hud.dragging_opacity.get() && !has_hud {
                return;
            }
            let visible_in_view = visible_rect_in_view(iv.mtm, self.window().as_deref());

            // 悬浮时在可见视口左上角展示一体化图标控键栏: [ × | 📋 | ↓ | 透明度滑杆 ] (超长图/拖出屏幕仍贴合视口内)
            if (hud.hovered.get() || hud.dragging_opacity.get())
                && let Some(lay) = compute_pin_bar_layout_in_viewport(bounds, visible_in_view)
            {
                let z = hud.hover_zone.get();
                let dragging = hud.dragging_opacity.get();
                let bar_rad = lay.bar.size.height * 0.5;
                let bar_bg = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
                    lay.bar, bar_rad, bar_rad,
                );
                NSColor::colorWithSRGBRed_green_blue_alpha(0.09, 0.09, 0.11, 0.84).setFill();
                bar_bg.fill();
                bar_bg.setLineWidth(0.75);
                NSColor::whiteColor().colorWithAlphaComponent(0.24).setStroke();
                bar_bg.stroke();

                // 1. 关闭图标按钮 (×)
                draw_pin_icon_btn_bg(
                    lay.close,
                    z == PinHoverZone::Close,
                    true,
                );
                draw_close_glyph(lay.close);

                // 2. 复制图标按钮 (双页叠放)
                if let Some(cr) = lay.copy {
                    draw_pin_icon_btn_bg(cr, z == PinHoverZone::Copy, false);
                    draw_copy_glyph(cr);
                }

                // 3. 保存图标按钮 (托盘向下箭头)
                if let Some(sr) = lay.save {
                    draw_pin_icon_btn_bg(sr, z == PinHoverZone::Save, false);
                    draw_save_glyph(sr);
                }

                // 4. 分隔线
                if let Some(dx) = lay.divider_x {
                    let div = NSBezierPath::bezierPath();
                    div.moveToPoint(NSPoint::new(dx, lay.bar.origin.y + 6.0));
                    div.lineToPoint(NSPoint::new(dx, lay.bar.origin.y + lay.bar.size.height - 6.0));
                    div.setLineWidth(0.8);
                    NSColor::whiteColor().colorWithAlphaComponent(0.22).setStroke();
                    div.stroke();
                }

                // 5. 连续透明度滑杆 (支持拖拽与点选轨道任意位置)
                if let Some(track) = lay.slider_track {
                    let alpha = hud.opacity.get().clamp(MIN_OPACITY, 1.0);
                    let frac = ((alpha - MIN_OPACITY) / (1.0 - MIN_OPACITY)).clamp(0.0, 1.0);
                    let active = dragging || z == PinHoverZone::OpacitySlider;
                    draw_opacity_slider(track, frac, active);
                }
            }

            // 仅在复制 / 保存 / OCR / 重置等操作时展示轻量 Toast 提示 (缩放不弹窗)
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
                let pill_rect =
                    compute_toast_rect_in_viewport(bounds, visible_in_view, text_sz.width + 18.0);
                let pill_w = pill_rect.size.width;
                let pill_h = pill_rect.size.height;
                let px = pill_rect.origin.x;
                let py = pill_rect.origin.y;
                let bg =
                    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(pill_rect, 11.0, 11.0);
                NSColor::colorWithSRGBRed_green_blue_alpha(0.08, 0.08, 0.10, 0.84).setFill();
                bg.fill();
                bg.setLineWidth(0.6);
                NSColor::whiteColor().colorWithAlphaComponent(0.22).setStroke();
                bg.stroke();

                let tx = (px + (pill_w - text_sz.width) * 0.5).max(px + 6.0);
                let ty = py + (pill_h - text_sz.height) * 0.5;
                // 窄 Pin 窗口下按胶囊内部安全区裁剪文字, 防止溢出边框
                let clip_rect = NSRect::new(
                    NSPoint::new(px + 6.0, py),
                    NSSize::new((pill_w - 12.0).max(4.0), pill_h),
                );
                NSGraphicsContext::saveGraphicsState_class();
                NSBezierPath::clipRect(clip_rect);
                unsafe {
                    ns_str.drawAtPoint_withAttributes(NSPoint::new(tx, ty), Some(&attrs));
                }
                NSGraphicsContext::restoreGraphicsState_class();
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
            let vis = visible_rect_in_view(iv.mtm, self.window().as_deref());
            iv.hud
                .hover_zone
                .set(hit_pin_hover_zone_in_viewport(self.bounds(), vis, pt));
            iv.hud_view.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            let iv = self.ivars();
            iv.hud.hovered.set(true);
            let pt = self.convertPoint_fromView(event.locationInWindow(), None);
            let vis = visible_rect_in_view(iv.mtm, self.window().as_deref());
            let zone = hit_pin_hover_zone_in_viewport(self.bounds(), vis, pt);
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
            let vis = visible_rect_in_view(self.ivars().mtm, self.window().as_deref());
            let pt = self.convertPoint_fromView(event.locationInWindow(), None);
            match hit_pin_hover_zone_in_viewport(bounds, vis, pt) {
                PinHoverZone::Close => {
                    self.close_this_pin();
                    return;
                }
                PinHoverZone::Copy => {
                    self.copy_to_clipboard();
                    return;
                }
                PinHoverZone::Save => {
                    self.save_to_disk();
                    return;
                }
                PinHoverZone::OpacitySlider => {
                    self.ivars().hud.dragging_opacity.set(true);
                    self.update_opacity_from_point(bounds, vis, pt);
                    return;
                }
                PinHoverZone::None => {
                    // 点击在顶栏背景间隙时吞掉事件, 避免误拖整窗
                    if compute_pin_bar_layout_in_viewport(bounds, vis)
                        .is_some_and(|l| point_in_rect(pt, l.bar))
                    {
                        return;
                    }
                }
            }
            if event.clickCount() == 2 {
                self.copy_to_clipboard();
                return;
            }
            if let Some(win) = self.window() {
                win.performWindowDragWithEvent(event);
            }
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            if self.ivars().hud.dragging_opacity.get() {
                let bounds = self.bounds();
                let vis = visible_rect_in_view(self.ivars().mtm, self.window().as_deref());
                let pt = self.convertPoint_fromView(event.locationInWindow(), None);
                self.update_opacity_from_point(bounds, vis, pt);
            }
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            let iv = self.ivars();
            if iv.hud.dragging_opacity.get() {
                iv.hud.dragging_opacity.set(false);
                let pt = self.convertPoint_fromView(event.locationInWindow(), None);
                let vis = visible_rect_in_view(iv.mtm, self.window().as_deref());
                iv.hud
                    .hover_zone
                    .set(hit_pin_hover_zone_in_viewport(self.bounds(), vis, pt));
                iv.hud_view.setNeedsDisplay(true);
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
                self.set_opacity(next_alpha);
                return;
            }

            let factor = (1.0 + step).clamp(0.75, 1.32);
            let old_zoom = iv.hud.zoom.get();
            let next_zoom = (old_zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
            if (next_zoom - old_zoom).abs() < 0.0005 {
                return;
            }
            self.apply_zoom(next_zoom);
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

    fn set_opacity(&self, next_alpha: f64) {
        let iv = self.ivars();
        let clamped = next_alpha.clamp(MIN_OPACITY, 1.0);
        iv.hud.opacity.set(clamped);
        if let Some(win) = self.window() {
            win.setAlphaValue(clamped);
        }
        iv.hud_view.setNeedsDisplay(true);
    }

    fn update_opacity_from_point(
        &self,
        bounds: NSRect,
        visible_in_view: Option<NSRect>,
        pt: NSPoint,
    ) {
        if let Some(lay) = compute_pin_bar_layout_in_viewport(bounds, visible_in_view)
            && let Some(track) = lay.slider_track
        {
            let span = track.size.width.max(1.0);
            let frac = ((pt.x - track.origin.x) / span).clamp(0.0, 1.0);
            let next_alpha = MIN_OPACITY + frac * (1.0 - MIN_OPACITY);
            self.set_opacity(next_alpha);
        }
    }

    fn reset_view(&self) {
        self.set_opacity(1.0);
        self.apply_zoom(1.0);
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
            crate::telemetry::track(crate::telemetry::TelemetryEvent::PinLifecycle {
                action: "copy",
                lifetime_ms: u64::try_from(iv.opened_at.elapsed().as_millis()).unwrap_or(u64::MAX),
            });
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
                crate::telemetry::track(crate::telemetry::TelemetryEvent::PinLifecycle {
                    action: "save",
                    lifetime_ms: u64::try_from(iv.opened_at.elapsed().as_millis())
                        .unwrap_or(u64::MAX),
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
                crate::telemetry::track(crate::telemetry::TelemetryEvent::PinLifecycle {
                    action: "ocr",
                    lifetime_ms: u64::try_from(iv.opened_at.elapsed().as_millis())
                        .unwrap_or(u64::MAX),
                });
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
        crate::telemetry::track(crate::telemetry::TelemetryEvent::PinLifecycle {
            action: "close",
            lifetime_ms: u64::try_from(iv.opened_at.elapsed().as_millis()).unwrap_or(u64::MAX),
        });
        crate::telemetry::flush();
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
            win.setDelegate(None);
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

fn fit_rect_preserving_aspect(initial_rect: LogicalRect, img_w: u32, img_h: u32) -> (f64, f64) {
    let box_w = initial_rect.w.max(32.0);
    let box_h = initial_rect.h.max(32.0);
    if img_w == 0 || img_h == 0 {
        return (box_w, box_h);
    }
    let scale = (box_w / f64::from(img_w)).min(box_h / f64::from(img_h));
    (
        (f64::from(img_w) * scale).max(1.0),
        (f64::from(img_h) * scale).max(1.0),
    )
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

    // 严格按像素原始宽高比收敛窗口尺寸, 杜绝任何调用方传入失衡宽高导致文字压扁或拉长
    let (base_w, base_h) = fit_rect_preserving_aspect(initial_rect, input.width, input.height);
    let box_w = initial_rect.w.max(32.0);
    let box_h = initial_rect.h.max(32.0);
    let ns_x = initial_rect.x + (box_w - base_w) * 0.5;
    let ns_y = primary_height_logical - (initial_rect.y + box_h) + (box_h - base_h) * 0.5;
    let frame = NSRect::new(NSPoint::new(ns_x, ns_y), NSSize::new(base_w, base_h));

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

    let view_frame = NSRect::new(NSPoint::ZERO, NSSize::new(base_w, base_h));
    let hud_state = Rc::new(PinHudState {
        locale,
        zoom: Cell::new(1.0),
        opacity: Cell::new(1.0),
        hovered: Cell::new(false),
        hover_zone: Cell::new(PinHoverZone::None),
        dragging_opacity: Cell::new(false),
        hud_text: RefCell::new(None),
    });
    let hud_view: Retained<PinHudView> = {
        let this = PinHudView::alloc(mtm).set_ivars(PinHudViewIvars {
            mtm,
            hud: Rc::clone(&hud_state),
        });
        unsafe { msg_send![super(this), initWithFrame: view_frame] }
    };
    hud_view.setWantsLayer(true);

    let win_delegate: Retained<PinWindowDelegate> = {
        let this = PinWindowDelegate::alloc(mtm).set_ivars(PinWindowDelegateIvars {
            hud: Rc::clone(&hud_state),
            hud_view: hud_view.clone(),
        });
        // SAFETY: `NSObject` 继承初始化, 已通过 `set_ivars` 完成字段初始化.
        unsafe { msg_send![super(this), init] }
    };
    window.setDelegate(Some(ProtocolObject::from_ref(&*win_delegate)));

    // GPU-backed `CALayer` 承载贴图 `CGImage`, 悬停/缩放/透明度变化零 CPU 重绘
    let image_layer = CALayer::layer();
    image_layer.setFrame(view_frame);
    // 强制等比缩放与三线性缩小滤波, 杜绝非等比拉伸变形与长图缩小锯齿
    unsafe {
        image_layer.setContentsGravity(kCAGravityResizeAspect);
        image_layer.setMinificationFilter(kCAFilterTrilinear);
    }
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
            opened_at: std::time::Instant::now(),
        });
        unsafe { msg_send![super(this), initWithFrame: view_frame] }
    };
    crate::telemetry::track(crate::telemetry::TelemetryEvent::PinLifecycle {
        action: "open",
        lifetime_ms: 0,
    });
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
    window.setDelegate(None);
    drop(win_delegate);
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
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let dir = pin_registry_dir();
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    let _ = builder.create(&dir);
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

fn rect_intersection(a: NSRect, b: NSRect) -> Option<NSRect> {
    let min_x = a.origin.x.max(b.origin.x);
    let min_y = a.origin.y.max(b.origin.y);
    let max_x = (a.origin.x + a.size.width).min(b.origin.x + b.size.width);
    let max_y = (a.origin.y + a.size.height).min(b.origin.y + b.size.height);
    let w = max_x - min_x;
    let h = max_y - min_y;
    (w > 0.0 && h > 0.0).then(|| NSRect::new(NSPoint::new(min_x, min_y), NSSize::new(w, h)))
}

fn compute_visible_rect_in_view(win_frame: NSRect, screen_visible: NSRect) -> Option<NSRect> {
    let inter = rect_intersection(win_frame, screen_visible)?;
    Some(NSRect::new(
        NSPoint::new(
            inter.origin.x - win_frame.origin.x,
            inter.origin.y - win_frame.origin.y,
        ),
        inter.size,
    ))
}

fn pick_best_screen_visible_frame(
    win_frame: NSRect,
    mouse_loc: NSPoint,
    screens: &[(NSRect, NSRect)], // (frame, visible_frame)
) -> Option<NSRect> {
    if screens.is_empty() {
        return None;
    }
    if point_in_rect(mouse_loc, win_frame)
        && let Some((_, vis)) = screens.iter().find(|(f, _)| point_in_rect(mouse_loc, *f))
    {
        return Some(*vis);
    }
    let mut best: Option<(f64, NSRect)> = None;
    for &(frame, vis) in screens {
        if let Some(inter) = rect_intersection(win_frame, frame) {
            let area = inter.size.width * inter.size.height;
            if best.is_none_or(|(best_area, _)| area > best_area) {
                best = Some((area, vis));
            }
        }
    }
    best.map(|(_, vis)| vis).or_else(|| Some(screens[0].1))
}

fn visible_rect_in_view(mtm: MainThreadMarker, win: Option<&NSWindow>) -> Option<NSRect> {
    let win = win?;
    let win_frame = win.frame();
    let mouse_loc = NSEvent::mouseLocation();
    let screens: Vec<(NSRect, NSRect)> = NSScreen::screens(mtm)
        .iter()
        .map(|s| (s.frame(), s.visibleFrame()))
        .collect();
    let screen_vis = pick_best_screen_visible_frame(win_frame, mouse_loc, &screens)
        .or_else(|| NSScreen::mainScreen(mtm).map(|s| s.visibleFrame()))?;
    compute_visible_rect_in_view(win_frame, screen_vis)
}

fn compute_pin_bar_layout_in_viewport(
    bounds: NSRect,
    visible_in_view: Option<NSRect>,
) -> Option<PinBarLayout> {
    if bounds.size.width < 36.0 || bounds.size.height < 36.0 {
        return None;
    }
    let anchor = match visible_in_view {
        Some(v) if v.size.width >= 36.0 && v.size.height >= 36.0 => v,
        _ => bounds,
    };
    let margin = 8.0;
    let pad_x = 3.0;
    let btn = 22.0;
    let gap = 2.0;
    let bar_h = 28.0;
    let avail_w = (anchor.size.width - margin * 2.0).max(btn + pad_x * 2.0);
    let max_bar_y = (bounds.size.height - bar_h - 4.0).max(4.0);
    let min_bar_y = (anchor.origin.y + 4.0).min(max_bar_y).max(4.0);
    let y = (anchor.origin.y + anchor.size.height - bar_h - margin).clamp(min_bar_y, max_bar_y);
    let btn_y = y + (bar_h - btn) * 0.5;

    let include_copy = avail_w >= 54.0;
    let include_save = avail_w >= 166.0;
    let slider_track_w = if avail_w >= 166.0 {
        56.0
    } else if avail_w >= 122.0 {
        44.0
    } else {
        0.0
    };
    let include_slider = slider_track_w > 0.0;

    // 先算紧凑栏宽, 再将起点 x 钳制在可见视口与窗口边界交集内
    let mut inner_w = btn;
    if include_copy {
        inner_w += gap + btn;
    }
    if include_save {
        inner_w += gap + btn;
    }
    if include_slider {
        inner_w += 10.0 + slider_track_w + 12.0;
    }
    let bar_w = inner_w + pad_x * 2.0;
    let max_bar_x = (bounds.size.width - bar_w - margin).max(0.0);
    let min_bar_x = margin.min(max_bar_x);
    let bar_x = (anchor.origin.x + margin).clamp(min_bar_x, max_bar_x);

    let mut cur_x = bar_x + pad_x;
    let close = NSRect::new(NSPoint::new(cur_x, btn_y), NSSize::new(btn, btn));
    cur_x += btn;

    let copy = if include_copy {
        cur_x += gap;
        let r = NSRect::new(NSPoint::new(cur_x, btn_y), NSSize::new(btn, btn));
        cur_x += btn;
        Some(r)
    } else {
        None
    };

    let save = if include_save {
        cur_x += gap;
        let r = NSRect::new(NSPoint::new(cur_x, btn_y), NSSize::new(btn, btn));
        cur_x += btn;
        Some(r)
    } else {
        None
    };

    let (divider_x, slider_hit, slider_track) = if include_slider {
        let div_x = cur_x + 5.0;
        let hit_x = div_x + 5.0;
        let track_pad = 6.0;
        let track_x = hit_x + track_pad;
        let track_h = 3.2;
        let track_y = y + (bar_h - track_h) * 0.5;
        let hit_w = slider_track_w + track_pad * 2.0;
        (
            Some(div_x),
            Some(NSRect::new(
                NSPoint::new(hit_x, y),
                NSSize::new(hit_w, bar_h),
            )),
            Some(NSRect::new(
                NSPoint::new(track_x, track_y),
                NSSize::new(slider_track_w, track_h),
            )),
        )
    } else {
        (None, None, None)
    };

    Some(PinBarLayout {
        bar: NSRect::new(NSPoint::new(bar_x, y), NSSize::new(bar_w, bar_h)),
        close,
        copy,
        save,
        divider_x,
        slider_hit,
        slider_track,
    })
}

fn compute_toast_rect_in_viewport(
    bounds: NSRect,
    visible_in_view: Option<NSRect>,
    desired_w: f64,
) -> NSRect {
    let anchor = match visible_in_view {
        Some(v) if v.size.width >= 48.0 && v.size.height >= 32.0 => v,
        _ => bounds,
    };
    let pill_h = 22.0;
    let max_w = (anchor.size.width - 12.0).max(40.0);
    let pill_w = desired_w.min(max_w);
    let px = (anchor.origin.x + (anchor.size.width - pill_w) * 0.5)
        .clamp(4.0, (bounds.size.width - pill_w - 4.0).max(4.0));
    let max_y = (bounds.size.height - pill_h - 4.0).max(4.0);
    let py = (anchor.origin.y + 10.0)
        .min(anchor.origin.y + (anchor.size.height - pill_h) * 0.5)
        .clamp(4.0, max_y);
    NSRect::new(NSPoint::new(px, py), NSSize::new(pill_w, pill_h))
}

fn hit_pin_hover_zone_in_viewport(
    bounds: NSRect,
    visible_in_view: Option<NSRect>,
    pt: NSPoint,
) -> PinHoverZone {
    let Some(lay) = compute_pin_bar_layout_in_viewport(bounds, visible_in_view) else {
        return PinHoverZone::None;
    };
    if point_in_rect(pt, lay.close) {
        return PinHoverZone::Close;
    }
    if lay.copy.is_some_and(|r| point_in_rect(pt, r)) {
        return PinHoverZone::Copy;
    }
    if lay.save.is_some_and(|r| point_in_rect(pt, r)) {
        return PinHoverZone::Save;
    }
    if lay.slider_hit.is_some_and(|r| point_in_rect(pt, r)) {
        return PinHoverZone::OpacitySlider;
    }
    PinHoverZone::None
}

fn draw_pin_icon_btn_bg(rect: NSRect, hovered: bool, danger: bool) {
    if !hovered {
        return;
    }
    let pill = NSBezierPath::bezierPathWithOvalInRect(rect);
    if danger {
        NSColor::colorWithSRGBRed_green_blue_alpha(0.92, 0.24, 0.22, 0.94).setFill();
    } else {
        NSColor::whiteColor()
            .colorWithAlphaComponent(0.22)
            .setFill();
    }
    pill.fill();
}

fn draw_close_glyph(rect: NSRect) {
    let cx = rect.origin.x + rect.size.width * 0.5;
    let cy = rect.origin.y + rect.size.height * 0.5;
    let arm = 4.3;
    let p = NSBezierPath::bezierPath();
    p.moveToPoint(NSPoint::new(cx - arm, cy - arm));
    p.lineToPoint(NSPoint::new(cx + arm, cy + arm));
    p.moveToPoint(NSPoint::new(cx + arm, cy - arm));
    p.lineToPoint(NSPoint::new(cx - arm, cy + arm));
    p.setLineWidth(1.55);
    p.setLineCapStyle(objc2_app_kit::NSLineCapStyle::Round);
    NSColor::whiteColor()
        .colorWithAlphaComponent(0.95)
        .setStroke();
    p.stroke();
}

fn draw_copy_glyph(rect: NSRect) {
    let cx = rect.origin.x + rect.size.width * 0.5;
    let cy = rect.origin.y + rect.size.height * 0.5;
    // 用半截 L 形外框绘制后页, 避免实心黑底在悬停高亮圆形上露出穿帮黑块
    let bx = cx - 4.4;
    let by = cy - 2.2;
    let bw = 7.0;
    let bh = 7.8;
    let back = NSBezierPath::bezierPath();
    back.moveToPoint(NSPoint::new(bx + 2.0, by));
    back.lineToPoint(NSPoint::new(bx, by));
    back.lineToPoint(NSPoint::new(bx, by + bh));
    back.lineToPoint(NSPoint::new(bx + bw, by + bh));
    back.lineToPoint(NSPoint::new(bx + bw, by + bh - 2.2));
    back.setLineWidth(1.3);
    back.setLineCapStyle(objc2_app_kit::NSLineCapStyle::Round);
    back.setLineJoinStyle(objc2_app_kit::NSLineJoinStyle::Round);
    NSColor::whiteColor()
        .colorWithAlphaComponent(0.65)
        .setStroke();
    back.stroke();

    let front = NSRect::new(NSPoint::new(cx - 2.0, cy - 5.2), NSSize::new(7.2, 8.0));
    let fp = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(front, 1.6, 1.6);
    fp.setLineWidth(1.35);
    NSColor::whiteColor()
        .colorWithAlphaComponent(0.96)
        .setStroke();
    fp.stroke();
}

fn draw_save_glyph(rect: NSRect) {
    let cx = rect.origin.x + rect.size.width * 0.5;
    let cy = rect.origin.y + rect.size.height * 0.5;
    let p = NSBezierPath::bezierPath();
    // 向下箭头
    p.moveToPoint(NSPoint::new(cx, cy + 4.8));
    p.lineToPoint(NSPoint::new(cx, cy - 2.2));
    p.moveToPoint(NSPoint::new(cx - 2.8, cy + 0.4));
    p.lineToPoint(NSPoint::new(cx, cy - 2.4));
    p.lineToPoint(NSPoint::new(cx + 2.8, cy + 0.4));
    // 底部托盘
    p.moveToPoint(NSPoint::new(cx - 4.6, cy - 2.4));
    p.lineToPoint(NSPoint::new(cx - 4.6, cy - 4.6));
    p.lineToPoint(NSPoint::new(cx + 4.6, cy - 4.6));
    p.lineToPoint(NSPoint::new(cx + 4.6, cy - 2.4));
    p.setLineWidth(1.35);
    p.setLineCapStyle(objc2_app_kit::NSLineCapStyle::Round);
    p.setLineJoinStyle(objc2_app_kit::NSLineJoinStyle::Round);
    NSColor::whiteColor()
        .colorWithAlphaComponent(0.95)
        .setStroke();
    p.stroke();
}

fn draw_opacity_slider(track: NSRect, frac: f64, active: bool) {
    let rad = track.size.height * 0.5;
    let bg = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(track, rad, rad);
    NSColor::whiteColor()
        .colorWithAlphaComponent(0.24)
        .setFill();
    bg.fill();

    let fill_w = (track.size.width * frac).max(track.size.height);
    let fill_rect = NSRect::new(track.origin, NSSize::new(fill_w, track.size.height));
    let fg = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(fill_rect, rad, rad);
    if active {
        NSColor::systemBlueColor()
            .colorWithAlphaComponent(0.96)
            .setFill();
    } else {
        NSColor::whiteColor()
            .colorWithAlphaComponent(0.86)
            .setFill();
    }
    fg.fill();

    let knob_d = if active { 12.0 } else { 10.5 };
    let kx = track.origin.x + track.size.width * frac - knob_d * 0.5;
    let ky = track.origin.y + (track.size.height - knob_d) * 0.5;
    let knob_rect = NSRect::new(NSPoint::new(kx, ky), NSSize::new(knob_d, knob_d));
    let knob = NSBezierPath::bezierPathWithOvalInRect(knob_rect);
    NSColor::whiteColor().setFill();
    knob.fill();
    knob.setLineWidth(0.75);
    NSColor::blackColor()
        .colorWithAlphaComponent(0.28)
        .setStroke();
    knob.stroke();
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

    let srgb_name = NSString::from_str("NSCalibratedRGBColorSpace");
    let raw_rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            ptr::null_mut(),
            width as isize,
            height as isize,
            8,
            4,
            true,
            false,
            &srgb_name,
            NSBitmapFormat::empty(),
            row_bytes as isize,
            32,
        )
    }
    .ok_or_else(|| "failed to allocate NSBitmapImageRep".to_string())?;
    let rep = raw_rep
        .bitmapImageRepByRetaggingWithColorSpace(&NSColorSpace::sRGBColorSpace())
        .unwrap_or(raw_rep);

    let actual_w = usize::try_from(rep.pixelsWide()).unwrap_or(0);
    let actual_h = usize::try_from(rep.pixelsHigh()).unwrap_or(0);
    let actual_bpr = usize::try_from(rep.bytesPerRow()).unwrap_or(0);
    if actual_w != width as usize || actual_h != height as usize || actual_bpr < row_bytes {
        return Err("NSBitmapImageRep dimensions or stride mismatch".to_string());
    }
    let dst_ptr = rep.bitmapData();
    if dst_ptr.is_null() {
        return Err("NSBitmapImageRep bitmapData returned null".to_string());
    }
    let dst_len = actual_bpr
        .checked_mul(actual_h)
        .ok_or_else(|| "NSBitmapImageRep buffer length overflow".to_string())?;

    // 直接向 `rep.bitmapData()` 逐行原位写入预乘 Alpha (零额外 4K 中间缓冲分配, 按实际 `bytesPerRow` 对齐)
    // SAFETY: 上文已校验 `dst_ptr` 非空且 `actual_bpr * actual_h == dst_len` 由 `rep` 独占拥有.
    let dst = unsafe { std::slice::from_raw_parts_mut(dst_ptr, dst_len) };
    for y in 0..actual_h {
        let src_row = &rgba[y * row_bytes..(y + 1) * row_bytes];
        let dst_row = &mut dst[y * actual_bpr..y * actual_bpr + row_bytes];
        for (spx, dpx) in src_row
            .as_chunks::<4>()
            .0
            .iter()
            .zip(dst_row.as_chunks_mut::<4>().0.iter_mut())
        {
            let a = u16::from(spx[3]);
            if a == 255 {
                *dpx = *spx;
            } else if a == 0 {
                *dpx = [0, 0, 0, 0];
            } else {
                dpx[0] = ((u16::from(spx[0]) * a + 127) / 255) as u8;
                dpx[1] = ((u16::from(spx[1]) * a + 127) / 255) as u8;
                dpx[2] = ((u16::from(spx[2]) * a + 127) / 255) as u8;
                dpx[3] = spx[3];
            }
        }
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

    #[test]
    fn fit_rect_preserving_aspect_prevents_scroll_pin_distortion() {
        let tall = fit_rect_preserving_aspect(
            LogicalRect {
                x: 0.0,
                y: 0.0,
                w: 532.5,
                h: 760.0,
            },
            1065,
            2247,
        );
        let tall_ratio = tall.0 / tall.1;
        assert!((tall_ratio - 1065.0 / 2247.0).abs() < 1e-6);
        assert!(tall.0 <= 532.5 && (tall.1 - 760.0).abs() < 1e-6);

        let wide = fit_rect_preserving_aspect(
            LogicalRect {
                x: 0.0,
                y: 0.0,
                w: 960.0,
                h: 300.0,
            },
            4000,
            600,
        );
        let wide_ratio = wide.0 / wide.1;
        assert!((wide_ratio - 4000.0 / 600.0).abs() < 1e-6);
        assert!((wide.0 - 960.0).abs() < 1e-6 && wide.1 <= 300.0);

        let exact = fit_rect_preserving_aspect(
            LogicalRect {
                x: 0.0,
                y: 0.0,
                w: 800.0,
                h: 450.0,
            },
            1600,
            900,
        );
        assert!((exact.0 - 800.0).abs() < 1e-6 && (exact.1 - 450.0).abs() < 1e-6);
    }

    #[test]
    fn sticky_pin_bar_and_toast_stay_inside_visible_screen_viewport() {
        let screen_vis = NSRect::new(NSPoint::new(0.0, 48.0), NSSize::new(1440.0, 827.0)); // max_y = 875
        // 超长贴图顶部越过菜单栏/刘海, 底部越过 Dock
        let win_frame = NSRect::new(NSPoint::new(200.0, -300.0), NSSize::new(600.0, 1800.0));
        let bounds = NSRect::new(NSPoint::ZERO, win_frame.size);
        let vis = compute_visible_rect_in_view(win_frame, screen_vis).expect("visible slice");
        let lay = compute_pin_bar_layout_in_viewport(bounds, Some(vis)).expect("bar layout");

        let bar_global_top = win_frame.origin.y + lay.bar.origin.y + lay.bar.size.height;
        assert!(
            (bar_global_top - (screen_vis.origin.y + screen_vis.size.height - 8.0)).abs() < 1e-6
        );
        assert!((lay.bar.origin.x - 8.0).abs() < 1e-6);

        // 点击视口内固定工具栏上的关闭按钮坐标须准确命中 Close
        let close_center = NSPoint::new(
            lay.close.origin.x + lay.close.size.width * 0.5,
            lay.close.origin.y + lay.close.size.height * 0.5,
        );
        assert!(matches!(
            hit_pin_hover_zone_in_viewport(bounds, Some(vis), close_center),
            PinHoverZone::Close
        ));

        let toast = compute_toast_rect_in_viewport(bounds, Some(vis), 96.0);
        let toast_global_bottom = win_frame.origin.y + toast.origin.y;
        assert!((toast_global_bottom - (screen_vis.origin.y + 10.0)).abs() < 1e-6);
    }

    #[test]
    fn sticky_pin_bar_tracks_left_edge_and_handles_tiny_bounds_without_panic() {
        let screen_vis = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1440.0, 900.0));
        let win_frame = NSRect::new(NSPoint::new(-220.0, 100.0), NSSize::new(700.0, 500.0));
        let bounds = NSRect::new(NSPoint::ZERO, win_frame.size);
        let vis = compute_visible_rect_in_view(win_frame, screen_vis).expect("visible slice");
        let lay = compute_pin_bar_layout_in_viewport(bounds, Some(vis)).expect("bar layout");
        let bar_global_left = win_frame.origin.x + lay.bar.origin.x;
        assert!((bar_global_left - 8.0).abs() < 1e-6);

        // 极窄窗口 (40x40) 不得因 clamp min > max panic
        let tiny = NSRect::new(NSPoint::ZERO, NSSize::new(40.0, 40.0));
        let tiny_lay = compute_pin_bar_layout_in_viewport(tiny, Some(tiny)).expect("tiny bar");
        assert!(tiny_lay.bar.origin.x >= 0.0);
        assert!(tiny_lay.bar.origin.x + tiny_lay.bar.size.width <= 40.0);
    }

    #[test]
    fn pick_best_screen_prefers_cursor_screen_then_largest_overlap() {
        let primary = (
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1440.0, 900.0)),
            NSRect::new(NSPoint::new(0.0, 48.0), NSSize::new(1440.0, 827.0)),
        );
        let upper = (
            NSRect::new(NSPoint::new(0.0, 900.0), NSSize::new(1440.0, 900.0)),
            NSRect::new(NSPoint::new(0.0, 900.0), NSSize::new(1440.0, 875.0)),
        );
        let win_frame = NSRect::new(NSPoint::new(100.0, 600.0), NSSize::new(500.0, 1000.0));
        let picked_cursor = pick_best_screen_visible_frame(
            win_frame,
            NSPoint::new(200.0, 700.0),
            &[primary, upper],
        )
        .expect("cursor screen");
        assert!((picked_cursor.origin.y - 48.0).abs() < 1e-6);

        let picked_area = pick_best_screen_visible_frame(
            win_frame,
            NSPoint::new(1300.0, 100.0),
            &[primary, upper],
        )
        .expect("largest area screen");
        assert!((picked_area.origin.y - 900.0).abs() < 1e-6);
    }
}
