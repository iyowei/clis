#![allow(unsafe_code)]

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read};
use std::process::{Command as ProcessCommand, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSBezelStyle, NSButton,
    NSColor, NSEvent, NSFont, NSFontWeightSemibold, NSImage, NSImageScaling, NSImageView, NSScreen,
    NSScrollView, NSTextField, NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial,
    NSVisualEffectState, NSVisualEffectView, NSWindow, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::kCACornerCurveContinuous;

use crate::config::{RuntimeSessionConfig, load_config};
use crate::export::OutputFormat;
use crate::history::{
    HistoryEntry, clear_all, delete_entry, format_from_str, history_root_dir, load_entries,
    relative_time_label, safe_history_item_path,
};
use crate::i18n::{Locale, V6UiStrings};
use crate::overlay::short_id;
use crate::pal;
use crate::pin::{PIN_READY_TOKEN, write_pin_raw_rgba_v2};
use crate::plugin::optimize::LosslessLevel;

const DOCK_W: f64 = 780.0;
const DOCK_H: f64 = 276.0;
const HEADER_H: f64 = 42.0;
const CARD_W: f64 = 186.0;
const CARD_H: f64 = 198.0;
const CARD_GAP: f64 = 12.0;

struct HistoryState {
    mtm: MainThreadMarker,
    locale: Locale,
    window: Option<Retained<HistoryWindow>>,
    scroll_view: Option<Retained<NSScrollView>>,
    title_lbl: Option<Retained<NSTextField>>,
    entries: Vec<HistoryEntry>,
    thumb_cache: HashMap<String, Retained<NSImage>>,
}

struct ControllerIvars {
    state: RefCell<HistoryState>,
}

fn stop_history_runloop(mtm: MainThreadMarker) {
    let app = NSApplication::sharedApplication(mtm);
    app.stop(None);
    // 投递唤醒事件确保 AppKit `app.run()` 立即返回, 避免关窗后需等下一次鼠标移动才退出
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

define_class!(
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    #[name = "SnapHistoryWindow"]
    struct HistoryWindow;

    impl HistoryWindow {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            true
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            if event.keyCode() == 53 {
                self.close();
                stop_history_runloop(MainThreadMarker::from(self));
            }
        }
    }
);

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "SnapHistoryFlippedView"]
    struct HistoryFlippedView;

    impl HistoryFlippedView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

define_class!(
    #[unsafe(super(objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ControllerIvars]
    #[name = "SnapHistoryController"]
    struct HistoryController;

    impl HistoryController {
        #[unsafe(method(onClose:))]
        fn on_close(&self, _sender: &AnyObject) {
            let mtm = {
                let mut st = self.ivars().state.borrow_mut();
                if let Some(w) = st.window.take() {
                    w.close();
                }
                st.mtm
            };
            stop_history_runloop(mtm);
        }

        #[unsafe(method(onClearAll:))]
        fn on_clear_all(&self, _sender: &AnyObject) {
            clear_all();
            self.ivars().state.borrow_mut().thumb_cache.clear();
            self.reload_cards();
        }

        #[unsafe(method(onCopyCard:))]
        fn on_copy_card(&self, sender: &NSButton) {
            let idx = sender.tag().max(0) as usize;
            let entry = {
                let st = self.ivars().state.borrow();
                st.entries.get(idx).cloned()
            };
            if let Some(ent) = entry {
                // 将最高 64 MB 磁盘读取与 PNG/WebP 解码移至后台工作线程, 避免卡死 History Dock 主 UI 线程
                let _ = std::thread::Builder::new()
                    .name("snap-hist-copy".to_string())
                    .spawn(move || {
                        autoreleasepool(|_| {
                            if let Some((w, h, rgba, raw_bytes, fmt)) = decode_history_entry(&ent) {
                                let _ = pal::copy_image_to_clipboard(w, h, &rgba, &raw_bytes, fmt);
                            }
                        });
                    });
            }
        }

        #[unsafe(method(onPinCard:))]
        fn on_pin_card(&self, sender: &NSButton) {
            let idx = sender.tag().max(0) as usize;
            let (entry, locale, primary_h, screen_scale) = {
                let st = self.ivars().state.borrow();
                let ph = primary_display_height(st.mtm);
                let active_scr = st
                    .window
                    .as_ref()
                    .and_then(|w| w.screen())
                    .or_else(|| active_cursor_screen(st.mtm));
                let sc = active_scr
                    .as_ref()
                    .map_or(2.0, |s| s.backingScaleFactor().max(1.0));
                (st.entries.get(idx).cloned(), st.locale, ph, sc)
            };
            if let Some(ent) = entry {
                // 将历史大图解码与钉选临时文件落盘移至后台工作线程, 点击响应 0ms 不阻塞 UI
                let _ = std::thread::Builder::new()
                    .name("snap-hist-pin".to_string())
                    .spawn(move || {
                        if let Some((w, h, rgba, _bytes, fmt)) = decode_history_entry(&ent) {
                            spawn_pin_from_history(w, h, &rgba, fmt, locale, primary_h, screen_scale);
                        }
                    });
            }
        }

        #[unsafe(method(onRevealCard:))]
        fn on_reveal_card(&self, sender: &NSButton) {
            let idx = sender.tag().max(0) as usize;
            let entry = {
                let st = self.ivars().state.borrow();
                st.entries.get(idx).cloned()
            };
            if let Some(ent) = entry
                && let Some(root) = history_root_dir()
                && let Some(safe_path) = safe_history_item_path(&root, &ent.image_path)
                && let Ok(child) = ProcessCommand::new("/usr/bin/open")
                    .args(["-R", "--"])
                    .arg(&safe_path)
                    .spawn()
            {
                crate::export_queue::reap_detached_child(child);
            }
        }

        #[unsafe(method(onDeleteCard:))]
        fn on_delete_card(&self, sender: &NSButton) {
            let idx = sender.tag().max(0) as usize;
            let id_opt = {
                let st = self.ivars().state.borrow();
                st.entries.get(idx).map(|e| e.id.clone())
            };
            if let Some(id) = id_opt {
                delete_entry(&id);
                self.reload_cards();
            }
        }
    }
);

impl HistoryController {
    fn reload_cards(&self) {
        let entries = load_entries();
        let live_ids: HashSet<&str> = entries.iter().map(|e| e.id.as_str()).collect();
        let (mtm, locale, sv, title_lbl) = {
            let mut st = self.ivars().state.borrow_mut();
            st.thumb_cache
                .retain(|id, _| live_ids.contains(id.as_str()));
            st.entries = entries.clone();
            (
                st.mtm,
                st.locale,
                st.scroll_view.clone(),
                st.title_lbl.clone(),
            )
        };
        let v6 = V6UiStrings::for_locale(locale);
        if let Some(lbl) = title_lbl {
            let text = if entries.is_empty() {
                v6.history_title.to_string()
            } else {
                format!("{} ({})", v6.history_title, entries.len())
            };
            lbl.setStringValue(&NSString::from_str(&text));
        }
        let Some(scroll) = sv else {
            return;
        };

        let content_h = DOCK_H - HEADER_H - 12.0;
        let doc_w = if entries.is_empty() {
            DOCK_W - 24.0
        } else {
            ((entries.len() as f64) * (CARD_W + CARD_GAP) + CARD_GAP).max(DOCK_W - 24.0)
        };
        let doc: Retained<HistoryFlippedView> = unsafe {
            msg_send![
                HistoryFlippedView::alloc(mtm),
                initWithFrame: NSRect::new(NSPoint::ZERO, NSSize::new(doc_w, content_h))
            ]
        };

        if entries.is_empty() {
            let empty_lbl =
                NSTextField::labelWithString(&NSString::from_str(v6.history_empty), mtm);
            empty_lbl.setFont(Some(&NSFont::systemFontOfSize(13.0)));
            empty_lbl.setTextColor(Some(&NSColor::secondaryLabelColor()));
            empty_lbl.setFrame(NSRect::new(
                NSPoint::new(24.0, content_h * 0.45),
                NSSize::new(doc_w - 48.0, 22.0),
            ));
            doc.addSubview(&empty_lbl);
            scroll.setDocumentView(Some(&doc));
            return;
        }

        let root_opt = history_root_dir();
        for (i, entry) in entries.iter().enumerate() {
            let cx = CARD_GAP + (i as f64) * (CARD_W + CARD_GAP);
            // 使用 `HistoryFlippedView` 保持卡片内自上而下坐标系与父容器一致 (避免缩略图/按钮上下倒置)
            let card: Retained<HistoryFlippedView> = unsafe {
                msg_send![
                    HistoryFlippedView::alloc(mtm),
                    initWithFrame: NSRect::new(NSPoint::new(cx, 6.0), NSSize::new(CARD_W, CARD_H))
                ]
            };
            card.setWantsLayer(true);
            if let Some(layer) = card.layer() {
                layer.setCornerRadius(10.0);
                unsafe {
                    layer.setCornerCurve(kCACornerCurveContinuous);
                }
                let bg = NSColor::controlBackgroundColor()
                    .colorWithAlphaComponent(0.36)
                    .CGColor();
                let border = NSColor::separatorColor().CGColor();
                layer.setBackgroundColor(Some(&bg));
                layer.setBorderColor(Some(&border));
                layer.setBorderWidth(0.75);
            }

            let img_view = NSImageView::initWithFrame(
                NSImageView::alloc(mtm),
                NSRect::new(NSPoint::new(8.0, 8.0), NSSize::new(CARD_W - 16.0, 108.0)),
            );
            img_view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            let cached_img = self
                .ivars()
                .state
                .borrow()
                .thumb_cache
                .get(&entry.id)
                .cloned();
            let img_opt = cached_img.or_else(|| {
                let root = root_opt.as_deref()?;
                let safe_p = safe_history_item_path(root, &entry.thumb_path)
                    .or_else(|| safe_history_item_path(root, &entry.image_path))?;
                let loaded = NSImage::initWithContentsOfFile(
                    NSImage::alloc(),
                    &NSString::from_str(&safe_p.display().to_string()),
                )?;
                self.ivars()
                    .state
                    .borrow_mut()
                    .thumb_cache
                    .insert(entry.id.clone(), loaded.clone());
                Some(loaded)
            });
            if let Some(img) = img_opt {
                img_view.setImage(Some(&img));
            }
            card.addSubview(&img_view);

            let del_btn = make_card_btn(
                mtm,
                "×",
                CARD_W - 34.0,
                6.0,
                28.0,
                i as isize,
                self,
                sel!(onDeleteCard:),
            );
            del_btn.setBezelStyle(NSBezelStyle::AccessoryBarAction);
            del_btn.setToolTip(Some(&NSString::from_str(v6.history_delete)));
            card.addSubview(&del_btn);

            let meta_text = format!("{} × {} · {}", entry.width, entry.height, entry.format);
            let meta_lbl = NSTextField::labelWithString(&NSString::from_str(&meta_text), mtm);
            meta_lbl.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
                10.5,
                unsafe { NSFontWeightSemibold },
            )));
            meta_lbl.setTextColor(Some(&NSColor::labelColor()));
            meta_lbl.setFrame(NSRect::new(
                NSPoint::new(8.0, 122.0),
                NSSize::new(CARD_W - 16.0, 15.0),
            ));
            card.addSubview(&meta_lbl);

            let rel_txt = relative_time_label(entry.timestamp_secs, locale);
            let rel_lbl = NSTextField::labelWithString(&NSString::from_str(&rel_txt), mtm);
            rel_lbl.setFont(Some(&NSFont::systemFontOfSize(10.0)));
            rel_lbl.setTextColor(Some(&NSColor::secondaryLabelColor()));
            rel_lbl.setFrame(NSRect::new(
                NSPoint::new(8.0, 138.0),
                NSSize::new(CARD_W - 16.0, 14.0),
            ));
            card.addSubview(&rel_lbl);

            let copy_b = make_card_btn(
                mtm,
                v6.history_copy,
                6.0,
                164.0,
                56.0,
                i as isize,
                self,
                sel!(onCopyCard:),
            );
            let pin_b = make_card_btn(
                mtm,
                v6.history_pin,
                65.0,
                164.0,
                52.0,
                i as isize,
                self,
                sel!(onPinCard:),
            );
            let rev_b = make_card_btn(
                mtm,
                if locale.is_zh() { "目录" } else { "Show" },
                120.0,
                164.0,
                60.0,
                i as isize,
                self,
                sel!(onRevealCard:),
            );
            rev_b.setToolTip(Some(&NSString::from_str(v6.history_reveal)));
            card.addSubview(&copy_b);
            card.addSubview(&pin_b);
            card.addSubview(&rev_b);

            doc.addSubview(&card);
        }

        scroll.setDocumentView(Some(&doc));
    }
}

pub fn run_history_window(locale: Locale) -> Result<(), String> {
    let mtm = MainThreadMarker::new()
        .ok_or_else(|| "macOS history window requires main thread".to_string())?;
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let screen_frame = active_cursor_screen(mtm).map_or(
        NSRect::new(NSPoint::ZERO, NSSize::new(1440.0, 900.0)),
        |s| s.visibleFrame(),
    );
    let x = screen_frame.origin.x + (screen_frame.size.width - DOCK_W) * 0.5;
    let y = screen_frame.origin.y + 48.0;
    let frame = NSRect::new(NSPoint::new(x, y), NSSize::new(DOCK_W, DOCK_H));

    let window: Retained<HistoryWindow> = unsafe {
        msg_send![
            HistoryWindow::alloc(mtm),
            initWithContentRect: frame,
            styleMask: NSWindowStyleMask::Borderless,
            backing: NSBackingStoreType::Buffered,
            defer: false
        ]
    };
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    window.setHasShadow(true);
    window.setLevel(998);
    window.setMovableByWindowBackground(true);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary,
    );

    let ve = NSVisualEffectView::initWithFrame(
        NSVisualEffectView::alloc(mtm),
        NSRect::new(NSPoint::ZERO, frame.size),
    );
    ve.setMaterial(NSVisualEffectMaterial::Popover);
    ve.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    ve.setState(NSVisualEffectState::Active);
    ve.setWantsLayer(true);
    if let Some(layer) = ve.layer() {
        layer.setCornerRadius(14.0);
        unsafe {
            layer.setCornerCurve(kCACornerCurveContinuous);
        }
        layer.setMasksToBounds(true);
        let border = NSColor::separatorColor().CGColor();
        layer.setBorderColor(Some(&border));
        layer.setBorderWidth(1.0);
    }

    let v6 = V6UiStrings::for_locale(locale);
    let title_lbl = NSTextField::labelWithString(&NSString::from_str(v6.history_title), mtm);
    title_lbl.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
        13.5,
        unsafe { NSFontWeightSemibold },
    )));
    title_lbl.setTextColor(Some(&NSColor::labelColor()));
    title_lbl.setFrame(NSRect::new(
        NSPoint::new(16.0, DOCK_H - 30.0),
        NSSize::new(360.0, 20.0),
    ));
    ve.addSubview(&title_lbl);

    let sv = NSScrollView::initWithFrame(
        NSScrollView::alloc(mtm),
        NSRect::new(
            NSPoint::new(12.0, 8.0),
            NSSize::new(DOCK_W - 24.0, DOCK_H - HEADER_H - 12.0),
        ),
    );
    sv.setHasHorizontalScroller(true);
    sv.setHasVerticalScroller(false);
    sv.setDrawsBackground(false);
    ve.addSubview(&sv);

    let controller: Retained<HistoryController> = {
        let this = HistoryController::alloc(mtm).set_ivars(ControllerIvars {
            state: RefCell::new(HistoryState {
                mtm,
                locale,
                window: Some(window.clone()),
                scroll_view: Some(sv),
                title_lbl: Some(title_lbl),
                entries: Vec::new(),
                thumb_cache: HashMap::new(),
            }),
        });
        unsafe { msg_send![super(this), init] }
    };

    let clear_btn = make_card_btn(
        mtm,
        v6.history_clear_btn,
        DOCK_W - 134.0,
        DOCK_H - 33.0,
        82.0,
        0,
        &controller,
        sel!(onClearAll:),
    );
    let close_btn = make_card_btn(
        mtm,
        "×",
        DOCK_W - 42.0,
        DOCK_H - 33.0,
        28.0,
        0,
        &controller,
        sel!(onClose:),
    );
    ve.addSubview(&clear_btn);
    ve.addSubview(&close_btn);

    controller.reload_cards();
    window.setContentView(Some(&ve));
    let _ = window.makeFirstResponder(Some(&window));
    window.orderFrontRegardless();
    crate::pal::macos::activate_current_app_macos();
    window.makeKeyAndOrderFront(None);
    app.run();
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn make_card_btn(
    mtm: MainThreadMarker,
    title: &str,
    x: f64,
    y: f64,
    w: f64,
    tag: isize,
    target: &HistoryController,
    action: objc2::runtime::Sel,
) -> Retained<NSButton> {
    let btn = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str(title),
            Some(target),
            Some(action),
            mtm,
        )
    };
    btn.setTag(tag);
    btn.setBezelStyle(NSBezelStyle::Push);
    btn.setFrame(NSRect::new(NSPoint::new(x, y), NSSize::new(w, 24.0)));
    btn
}

type DecodedHistoryEntry = (u32, u32, Vec<u8>, Vec<u8>, OutputFormat);

const MAX_HISTORY_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_HISTORY_IMAGE_DIM: u32 = 32_768;
const MAX_HISTORY_DECODE_BYTES: u64 = 256 * 1024 * 1024;

fn active_cursor_screen(mtm: MainThreadMarker) -> Option<Retained<NSScreen>> {
    let pt = NSEvent::mouseLocation();
    let screens = NSScreen::screens(mtm);
    for screen in screens.iter() {
        let f = screen.frame();
        if pt.x >= f.origin.x
            && pt.x < f.origin.x + f.size.width
            && pt.y >= f.origin.y
            && pt.y < f.origin.y + f.size.height
        {
            return Some(screen);
        }
    }
    NSScreen::mainScreen(mtm).or_else(|| screens.iter().next())
}

fn primary_display_height(mtm: MainThreadMarker) -> f64 {
    NSScreen::screens(mtm)
        .iter()
        .next()
        .or_else(|| NSScreen::mainScreen(mtm))
        .map_or(900.0, |s| s.frame().size.height)
}

fn decode_bounded_png(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_HISTORY_IMAGE_DIM);
    limits.max_image_height = Some(MAX_HISTORY_IMAGE_DIM);
    limits.max_alloc = Some(MAX_HISTORY_DECODE_BYTES);
    reader.limits(limits);
    let img = reader.decode().ok()?;
    let rgba = img.into_rgba8();
    let (w, h) = rgba.dimensions();
    Some((w, h, rgba.into_raw()))
}

fn read_history_bytes_nofollow(path: &std::path::Path, max_bytes: u64) -> Option<Vec<u8>> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > max_bytes {
        return None;
    }
    let mut raw = Vec::new();
    file.take(max_bytes + 1).read_to_end(&mut raw).ok()?;
    if raw.len() as u64 > max_bytes {
        return None;
    }
    Some(raw)
}

fn decode_history_entry(entry: &HistoryEntry) -> Option<DecodedHistoryEntry> {
    let fmt = format_from_str(&entry.format);
    let root = history_root_dir()?;
    if let Some(safe_img) = safe_history_item_path(&root, &entry.image_path)
        && let Some(raw_bytes) = read_history_bytes_nofollow(&safe_img, MAX_HISTORY_FILE_BYTES)
    {
        if fmt == OutputFormat::Png
            && let Some((w, h, rgba)) = decode_bounded_png(&raw_bytes)
        {
            return Some((w, h, rgba, raw_bytes, fmt));
        }
        if fmt == OutputFormat::Webp
            && let Some(decoded) = webp::Decoder::new(&raw_bytes).decode()
        {
            let w = decoded.width();
            let h = decoded.height();
            let raw = &*decoded;
            let rgba = if decoded.is_alpha() {
                raw.to_vec()
            } else {
                let cap = (w as usize)
                    .checked_mul(h as usize)
                    .and_then(|px| px.checked_mul(4))?;
                let mut buf = Vec::with_capacity(cap);
                for rgb in raw.as_chunks::<3>().0 {
                    buf.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
                }
                buf
            };
            return Some((w, h, rgba, raw_bytes, fmt));
        }
    }
    let safe_thumb = safe_history_item_path(&root, &entry.thumb_path)?;
    let thumb_bytes = read_history_bytes_nofollow(&safe_thumb, MAX_HISTORY_FILE_BYTES)?;
    let (w, h, rgba) = decode_bounded_png(&thumb_bytes)?;
    Some((w, h, rgba, thumb_bytes, OutputFormat::Png))
}

fn spawn_pin_from_history(
    w: u32,
    h: u32,
    rgba: &[u8],
    fmt: OutputFormat,
    locale: Locale,
    primary_h: f64,
    screen_scale: f64,
) {
    let cfg = load_config();
    let pin_lossless = RuntimeSessionConfig::resolve(&cfg, None, None, false)
        .ok()
        .filter(|s| s.optimize)
        .map_or(LosslessLevel::Off, |s| s.lossless_png);
    let tmp_path = std::env::temp_dir().join(format!(
        "snap-pin-hist-{}-{}.rgba",
        std::process::id(),
        short_id()
    ));
    if write_pin_raw_rgba_v2(
        &tmp_path,
        w,
        h,
        pin_lossless,
        fmt,
        false,
        screen_scale as f32,
        rgba,
    )
    .is_err()
    {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        let _ = std::fs::remove_file(&tmp_path);
        return;
    };
    // 按真实 Retina 缩放换算逻辑尺寸并等比缩放至合理窗口范围, 绝不拉伸变形
    let logical_w = (f64::from(w) / screen_scale.max(1.0)).max(64.0);
    let logical_h = (f64::from(h) / screen_scale.max(1.0)).max(64.0);
    let fit_ratio = (760.0 / logical_w).min(600.0 / logical_h).min(1.0);
    let disp_w = (logical_w * fit_ratio).round().max(120.0);
    let disp_h = (logical_h * fit_ratio).round().max(80.0);
    let mut cmd = ProcessCommand::new(exe);
    cmd.args([
        "_pin",
        &tmp_path.display().to_string(),
        "220",
        "140",
        &disp_w.to_string(),
        &disp_h.to_string(),
        &primary_h.to_string(),
        "--lang",
        locale.as_str(),
    ]);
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
            let _ = rx.recv_timeout(Duration::from_millis(300));
        }
        crate::export_queue::reap_detached_child(child);
    } else {
        let _ = std::fs::remove_file(&tmp_path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_bounded_png_accepts_valid_png_and_rejects_oversized_header() {
        let valid = crate::export::encode_fast_png(2, 2, &[255_u8; 16]).expect("encode valid png");
        let (w, h, rgba) = decode_bounded_png(&valid).expect("decode valid png");
        assert_eq!((w, h), (2, 2));
        assert_eq!(rgba.len(), 16);

        // 构造声称 40_000 x 40_000 的 PNG IHDR, 验证在分配像素缓冲前即被 limits 拒绝
        let mut fake = valid.clone();
        fake[16..20].copy_from_slice(&40_000_u32.to_be_bytes());
        fake[20..24].copy_from_slice(&40_000_u32.to_be_bytes());
        assert!(decode_bounded_png(&fake).is_none());
    }
}
