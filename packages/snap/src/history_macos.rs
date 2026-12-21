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
                let mtm = MainThreadMarker::from(self);
                NSApplication::sharedApplication(mtm).stop(None);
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
            let mut st = self.ivars().state.borrow_mut();
            if let Some(w) = st.window.take() {
                w.close();
            }
            NSApplication::sharedApplication(st.mtm).stop(None);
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
            let (entry, locale) = {
                let st = self.ivars().state.borrow();
                (st.entries.get(idx).cloned(), st.locale)
            };
            if let Some(ent) = entry {
                // 将历史大图解码与钉选临时文件落盘移至后台工作线程, 点击响应 0ms 不阻塞 UI
                let _ = std::thread::Builder::new()
                    .name("snap-hist-pin".to_string())
                    .spawn(move || {
                        if let Some((w, h, rgba, _bytes, fmt)) = decode_history_entry(&ent) {
                            spawn_pin_from_history(w, h, &rgba, fmt, locale);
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

        for (i, entry) in entries.iter().enumerate() {
            let cx = CARD_GAP + (i as f64) * (CARD_W + CARD_GAP);
            let card = NSView::initWithFrame(
                NSView::alloc(mtm),
                NSRect::new(NSPoint::new(cx, 6.0), NSSize::new(CARD_W, CARD_H)),
            );
            card.setWantsLayer(true);
            if let Some(layer) = card.layer() {
                layer.setCornerRadius(10.0);
                unsafe {
                    layer.setCornerCurve(kCACornerCurveContinuous);
                }
                let bg = NSColor::whiteColor()
                    .colorWithAlphaComponent(0.08)
                    .CGColor();
                let border = NSColor::whiteColor()
                    .colorWithAlphaComponent(0.16)
                    .CGColor();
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
                let thumb_p = if entry.thumb_path.exists() {
                    &entry.thumb_path
                } else {
                    &entry.image_path
                };
                let loaded = NSImage::initWithContentsOfFile(
                    NSImage::alloc(),
                    &NSString::from_str(&thumb_p.display().to_string()),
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
                CARD_W - 28.0,
                8.0,
                22.0,
                i as isize,
                self,
                sel!(onDeleteCard:),
            );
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
                8.0,
                160.0,
                52.0,
                i as isize,
                self,
                sel!(onCopyCard:),
            );
            let pin_b = make_card_btn(
                mtm,
                v6.history_pin,
                64.0,
                160.0,
                50.0,
                i as isize,
                self,
                sel!(onPinCard:),
            );
            let rev_b = make_card_btn(
                mtm,
                if locale.is_zh() { "目录" } else { "Show" },
                118.0,
                160.0,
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

    let screen_frame = NSScreen::mainScreen(mtm).map_or(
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
        let border = NSColor::whiteColor()
            .colorWithAlphaComponent(0.22)
            .CGColor();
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

fn decode_history_entry(entry: &HistoryEntry) -> Option<DecodedHistoryEntry> {
    let fmt = format_from_str(&entry.format);
    let root = history_root_dir()?;
    if let Some(safe_img) = safe_history_item_path(&root, &entry.image_path)
        && std::fs::metadata(&safe_img).is_ok_and(|m| m.len() <= MAX_HISTORY_FILE_BYTES)
        && let Ok(raw_bytes) = std::fs::read(&safe_img)
    {
        if fmt == OutputFormat::Png
            && let Ok(img) = image::load_from_memory(&raw_bytes)
        {
            let rgba = img.into_rgba8();
            let (w, h) = rgba.dimensions();
            return Some((w, h, rgba.into_raw(), raw_bytes, fmt));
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
    if std::fs::metadata(&safe_thumb).is_ok_and(|m| m.len() > MAX_HISTORY_FILE_BYTES) {
        return None;
    }
    let thumb_bytes = std::fs::read(&safe_thumb).ok()?;
    let img = image::load_from_memory(&thumb_bytes).ok()?;
    let rgba = img.into_rgba8();
    let (w, h) = rgba.dimensions();
    Some((w, h, rgba.into_raw(), thumb_bytes, OutputFormat::Png))
}

fn spawn_pin_from_history(w: u32, h: u32, rgba: &[u8], fmt: OutputFormat, locale: Locale) {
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
    if write_pin_raw_rgba_v2(&tmp_path, w, h, pin_lossless, fmt, false, 1.0, rgba).is_err() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        let _ = std::fs::remove_file(&tmp_path);
        return;
    };
    let disp_w = f64::from(w).clamp(120.0, 900.0);
    let disp_h = f64::from(h).clamp(80.0, 700.0);
    let mut cmd = ProcessCommand::new(exe);
    cmd.args([
        "_pin",
        &tmp_path.display().to_string(),
        "220",
        "140",
        &disp_w.to_string(),
        &disp_h.to_string(),
        "900",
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
    }
}
