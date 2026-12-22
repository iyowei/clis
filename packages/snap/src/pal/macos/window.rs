use std::ffi::c_void;

use objc2::MainThreadMarker;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_app_kit::{
    NSColor, NSCursor, NSScreen, NSView, NSWindow, NSWindowAnimationBehavior,
    NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{
    NSActivityOptions, NSObjectProtocol, NSPoint, NSProcessInfo, NSRect, NSSize, NSString,
};
use objc2_quartz_core::{CALayer, CATransaction, kCAGravityResize};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use super::capture::{CapturedCgDisplay, screen_display_id};
use crate::coords::LogicalRect;

unsafe extern "C" {
    fn snap_activate_app_modern();
    fn snap_install_global_esc_monitor(
        callback: extern "C" fn(*mut c_void),
        ctx: *mut c_void,
    ) -> *mut c_void;
    fn snap_remove_global_esc_monitor(token: *mut c_void);
}

fn ns_window_from_winit(window: &Window) -> Option<Retained<NSWindow>> {
    let handle = window.window_handle().ok()?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return None;
    };
    // SAFETY: `appkit.ns_view` 源自当前活跃的 `winit::window::Window` 主线程句柄.
    let ns_view: &NSView = unsafe { appkit.ns_view.cast().as_ref() };
    ns_view.window()
}

fn resolve_macos_screen_frame(
    mtm: MainThreadMarker,
    display_id: u32,
    monitor_rect: LogicalRect,
    primary_height_logical: f64,
) -> NSRect {
    let fallback_y = primary_height_logical - (monitor_rect.y + monitor_rect.h);
    let fallback = NSRect::new(
        NSPoint::new(monitor_rect.x, fallback_y),
        NSSize::new(monitor_rect.w, monitor_rect.h),
    );
    let screens = NSScreen::screens(mtm);
    if display_id != 0 {
        for idx in 0..screens.count() {
            let scr = screens.objectAtIndex(idx);
            if screen_display_id(&scr) == display_id {
                return scr.frame();
            }
        }
    }
    for idx in 0..screens.count() {
        let f = screens.objectAtIndex(idx).frame();
        if (f.origin.x - monitor_rect.x).abs() <= 2.0
            && (f.origin.y - fallback_y).abs() <= 2.0
            && (f.size.width - monitor_rect.w).abs() <= 2.0
            && (f.size.height - monitor_rect.h).abs() <= 2.0
        {
            return f;
        }
    }
    fallback
}

/// 全屏冻结覆盖窗常态窗口层级 (`kCGScreenSaverWindowLevel`), 遮盖菜单栏与 Dock.
pub(crate) const OVERLAY_NORMAL_WINDOW_LEVEL: isize = 1000;
/// 文本/搜索输入法激活期的覆盖窗层级 (`kCGDockWindowLevel - 1 = 19`):
/// 高于所有普通/浮动/模态应用窗口 (`0..=16`), 严格低于 macOS 简体中文输入方式 (SCIM, `layer=20`) 与第三方弹出式候选窗 (`20..=101`),
/// 确保中文/日文/韩文输入法选字候选框稳定浮现在覆盖窗之上.
pub(crate) const OVERLAY_IME_WINDOW_LEVEL: isize = 19;

/// 通过现代 macOS 14+ 激活接口激活当前进程 (替代已废弃的 `activateIgnoringOtherApps`).
pub fn activate_current_app_macos() {
    if MainThreadMarker::new().is_some() {
        // SAFETY: 位于主线程, 调用非弃用 Swift 激活桥接.
        unsafe { snap_activate_app_modern() };
    }
}

/// 阶段 1 (隐藏状态预配置): 彻底锁定无边框不可拖动 + 禁用 CoreAnimation 隐式动画与窗口动画 + 黑色铺底对齐屏幕原生 `NSScreen.frame()`, 彻底消除首帧白闪与 38pt 菜单栏跃变.
pub fn prepare_macos_overlay_window(
    window: &Window,
    display_id: u32,
    monitor_rect: LogicalRect,
    primary_height_logical: f64,
    scale_factor: f64,
) {
    autoreleasepool(|_| {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let Some(ns_window) = ns_window_from_winit(window) else {
            return;
        };
        let frame =
            resolve_macos_screen_frame(mtm, display_id, monitor_rect, primary_height_logical);

        CATransaction::begin();
        CATransaction::setDisableActions(true);

        ns_window.setAnimationBehavior(NSWindowAnimationBehavior::None);
        ns_window.setStyleMask(NSWindowStyleMask::Borderless);
        ns_window.setMovable(false);
        ns_window.setMovableByWindowBackground(false);
        ns_window.setRestorable(false);
        ns_window.setExcludedFromWindowsMenu(true);
        ns_window.setBackgroundColor(Some(&NSColor::blackColor()));
        ns_window.setLevel(OVERLAY_NORMAL_WINDOW_LEVEL);
        ns_window.setHasShadow(false);
        ns_window.setCanHide(false);
        ns_window.setHidesOnDeactivate(false);
        ns_window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        ns_window.setFrame_display(frame, true);
        if let Some(view) = ns_window.contentView() {
            view.setFrameSize(frame.size);
            if let Some(layer) = view.layer() {
                layer.setContentsScale(scale_factor);
            }
        }

        CATransaction::commit();
    });
}

/// 兜底守护: 若外部窗口管理器试图移动全屏遮罩窗, 立即零动画锁回原显示器边界.
pub fn enforce_macos_overlay_frame(
    window: &Window,
    display_id: u32,
    monitor_rect: LogicalRect,
    primary_height_logical: f64,
) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(ns_window) = ns_window_from_winit(window) else {
        return;
    };
    let target = resolve_macos_screen_frame(mtm, display_id, monitor_rect, primary_height_logical);
    let cur = ns_window.frame();
    if (cur.origin.x - target.origin.x).abs() > 0.5
        || (cur.origin.y - target.origin.y).abs() > 0.5
        || (cur.size.width - target.size.width).abs() > 0.5
        || (cur.size.height - target.size.height).abs() > 0.5
    {
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        ns_window.setFrame_display(target, true);
        CATransaction::commit();
    }
}

const FAST_FREEZE_LAYER_NAME: &str = "SnapFastFreezeLayer";

fn remove_fast_freeze_sublayers(root_layer: &CALayer) {
    // SAFETY: 主线程读取 `CALayer.sublayers` 快照副本, 显式清空 `contents` 与子层后再摘除, 防止 `CGImageRef` 被延迟释放或泄漏.
    let Some(sublayers) = (unsafe { root_layer.sublayers() }) else {
        return;
    };
    let count = sublayers.count();
    let mut to_remove = Vec::new();
    for idx in 0..count {
        let sub = sublayers.objectAtIndex(idx);
        if sub
            .name()
            .is_some_and(|n| n.to_string() == FAST_FREEZE_LAYER_NAME)
        {
            to_remove.push(sub);
        }
    }
    for sub in to_remove {
        // SAFETY: 显式解除 `CALayer.contents` 对 `CGImageRef` 的强引用并清理子层.
        unsafe {
            sub.setContents(None);
            if let Some(children) = sub.sublayers() {
                let ccount = children.count();
                let mut child_list = Vec::with_capacity(ccount);
                for cidx in 0..ccount {
                    child_list.push(children.objectAtIndex(cidx));
                }
                for child in child_list {
                    child.setContents(None);
                    child.removeFromSuperlayer();
                }
            }
        }
        sub.removeFromSuperlayer();
    }
}

fn attach_fast_freeze_layer_in_txn(
    ns_window: &NSWindow,
    capture: &CapturedCgDisplay,
) -> Result<(), String> {
    if capture.cg_image.is_null() {
        return Err("captured CGImage is null".to_string());
    }
    let Some(view) = ns_window.contentView() else {
        return Err("NSWindow contentView unavailable".to_string());
    };

    view.setWantsLayer(true);
    let root_layer = match view.layer() {
        Some(existing) => existing,
        None => {
            let created = CALayer::layer();
            created.setFrame(view.bounds());
            view.setLayer(Some(&created));
            created
        }
    };

    remove_fast_freeze_sublayers(&root_layer);

    let bounds = root_layer.bounds();
    let freeze_layer = CALayer::layer();
    freeze_layer.setName(Some(&NSString::from_str(FAST_FREEZE_LAYER_NAME)));
    freeze_layer.setFrame(bounds);
    freeze_layer.setContentsScale(capture.meta.scale_factor.clamp(1.0, 3.0));
    // SAFETY: `kCAGravityResize` 为 QuartzCore 静态常量.
    freeze_layer.setContentsGravity(unsafe { kCAGravityResize });
    freeze_layer.setZPosition(1000.0);
    // SAFETY: CoreGraphics `CGImageRef` 与 `CALayer.contents` (`id`) 无缝桥接, `CALayer` 内部自行 retain.
    unsafe {
        freeze_layer.setContents(Some(&*(capture.cg_image as *const AnyObject)));
    }

    let dim_layer = CALayer::layer();
    dim_layer.setFrame(bounds);
    let dim_color = NSColor::colorWithSRGBRed_green_blue_alpha(0.0, 0.0, 0.0, 0.42).CGColor();
    dim_layer.setBackgroundColor(Some(&dim_color));
    freeze_layer.addSublayer(&dim_layer);

    root_layer.addSublayer(&freeze_layer);
    ns_window.setOpaque(true);
    Ok(())
}

/// 零拷贝挂接顶层 `CALayer` (`contents = CGImage`) + 暗幕子层, 让 Frame 1 无需 44.5 MB CPU 拷贝即可无缝冻结画面.
pub fn attach_fast_freeze_layer(
    window: &Window,
    capture: &CapturedCgDisplay,
) -> Result<(), String> {
    if capture.cg_image.is_null() {
        return Err("captured CGImage is null".to_string());
    }
    autoreleasepool(|_| {
        let Some(ns_window) = ns_window_from_winit(window) else {
            return Err("NSWindow handle unavailable".to_string());
        };
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        let res = attach_fast_freeze_layer_in_txn(&ns_window, capture);
        CATransaction::commit();
        res
    })
}

/// 在单个无动画 `CATransaction` 内融合完成零拷贝冻结层挂接 + 前台置顶与焦点激活 (比两次独立 `CATransaction::flush` 省去 1 次 WindowServer 同步往返).
pub fn attach_fast_freeze_and_activate_macos_overlay(
    window: &Window,
    capture: &CapturedCgDisplay,
) -> bool {
    if capture.cg_image.is_null() {
        return false;
    }
    autoreleasepool(|_| {
        if MainThreadMarker::new().is_none() {
            return false;
        }
        let Some(ns_window) = ns_window_from_winit(window) else {
            return false;
        };
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        let attached = attach_fast_freeze_layer_in_txn(&ns_window, capture).is_ok();
        ns_window.orderFrontRegardless();
        // SAFETY: 位于主线程 `MainThreadMarker` 作用域内, 调用现代 macOS 14+ 激活接口.
        unsafe { snap_activate_app_modern() };
        ns_window.makeKeyAndOrderFront(None);
        NSCursor::crosshairCursor().set();
        CATransaction::commit();
        CATransaction::flush();
        attached
    })
}

/// 在 Metal 渲染出首个交互帧后无缝摘除 `SnapFastFreezeLayer` 子层并立即释放其持有的 `CGImageRef`.
pub fn detach_fast_freeze_layer(window: &Window) {
    autoreleasepool(|_| {
        let Some(ns_window) = ns_window_from_winit(window) else {
            return;
        };
        let Some(view) = ns_window.contentView() else {
            return;
        };
        let Some(root_layer) = view.layer() else {
            return;
        };

        CATransaction::begin();
        CATransaction::setDisableActions(true);
        remove_fast_freeze_sublayers(&root_layer);
        CATransaction::commit();
    });
}

/// 隐藏复用热待机窗口时先摘除 `SnapFastFreezeLayer` 并以零显存 `1×1` 纯色 `CALayer` 替换 `CAMetalLayer`,
/// 再以 `display: true` 将已 `orderOut` 窗口收缩为 `1×1` (0 闪烁), 促使 SkyLight 立即释放 4K `CGSWindow` backing store 与 `owned unmapped` IOSurface.
pub fn reset_macos_overlay_layer(window: &Window) {
    autoreleasepool(|_| {
        let Some(ns_window) = ns_window_from_winit(window) else {
            return;
        };
        let Some(view) = ns_window.contentView() else {
            return;
        };

        CATransaction::begin();
        CATransaction::setDisableActions(true);
        if let Some(root_layer) = view.layer() {
            remove_fast_freeze_sublayers(&root_layer);
            // SAFETY: 显式解除旧根层内容引用, 确保旧 `CAMetalLayer` / `CGImage` 立即释放.
            unsafe {
                root_layer.setContents(None);
            }
        }
        let tiny = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
        let idle_dim = CALayer::layer();
        idle_dim.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), tiny.size));
        let dim_color = NSColor::colorWithSRGBRed_green_blue_alpha(0.0, 0.0, 0.0, 0.42).CGColor();
        idle_dim.setBackgroundColor(Some(&dim_color));
        view.setLayer(Some(&idle_dim));
        view.setWantsLayer(true);

        // 窗口已 `orderOut(None)` 不可见: 以 `display: true` 收缩到 `1×1` (零闪烁) 立即释放 4K `CGSWindow` backing store.
        ns_window.setFrame_display(tiny, true);
        view.setFrameSize(tiny.size);
        idle_dim.setFrame(view.bounds());
        ns_window.setOpaque(false);
        ns_window.setBackgroundColor(Some(&NSColor::clearColor()));
        CATransaction::commit();
        CATransaction::flush();
    });
}

fn apply_macos_overlay_frame_in_txn(
    mtm: MainThreadMarker,
    ns_window: &NSWindow,
    display_id: u32,
    monitor_rect: LogicalRect,
    primary_height_logical: f64,
    scale_factor: f64,
) {
    let target = resolve_macos_screen_frame(mtm, display_id, monitor_rect, primary_height_logical);
    let cur = ns_window.frame();
    if (cur.origin.x - target.origin.x).abs() > 0.5
        || (cur.origin.y - target.origin.y).abs() > 0.5
        || (cur.size.width - target.size.width).abs() > 0.5
        || (cur.size.height - target.size.height).abs() > 0.5
    {
        ns_window.setFrame_display(target, false);
        if let Some(view) = ns_window.contentView() {
            view.setFrameSize(target.size);
            if let Some(layer) = view.layer() {
                layer.setFrame(view.bounds());
                layer.setContentsScale(scale_factor.clamp(1.0, 3.0));
            }
        }
    }
}

/// 将处于空闲 `1×1` 收缩态的热待机遮罩窗在单个无动画 `CATransaction` 内瞬时恢复至完整屏幕尺寸 (供挂接冻结层前置调用).
pub fn restore_macos_overlay_frame(
    window: &Window,
    display_id: u32,
    monitor_rect: LogicalRect,
    primary_height_logical: f64,
    scale_factor: f64,
) {
    autoreleasepool(|_| {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let Some(ns_window) = ns_window_from_winit(window) else {
            return;
        };
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        apply_macos_overlay_frame_in_txn(
            mtm,
            &ns_window,
            display_id,
            monitor_rect,
            primary_height_logical,
            scale_factor,
        );
        CATransaction::commit();
    });
}

/// 在单个无动画 `CATransaction` 内将收缩态遮罩窗恢复至完整屏幕尺寸、置前显示并切换十字准星, 暂不激活 `snap` 进程
/// (避免提前失活触发前台应用 `hidesOnDeactivate` 浮窗/菜单消失, 供热待机原子抓屏与窗口采集前调用).
pub fn order_front_macos_overlay_without_activating(
    window: &Window,
    display_id: u32,
    monitor_rect: LogicalRect,
    primary_height_logical: f64,
    scale_factor: f64,
) {
    autoreleasepool(|_| {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let Some(ns_window) = ns_window_from_winit(window) else {
            return;
        };
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        apply_macos_overlay_frame_in_txn(
            mtm,
            &ns_window,
            display_id,
            monitor_rect,
            primary_height_logical,
            scale_factor,
        );
        ns_window.orderFrontRegardless();
        NSCursor::crosshairCursor().set();
        CATransaction::commit();
        CATransaction::flush();
    });
}

/// 在完成冻结抓屏与窗口采集后抢占键盘焦点并置前为主窗 (并在 Metal 首帧替换视图层后复固焦点).
pub fn activate_macos_overlay_window(window: &Window) {
    autoreleasepool(|_| {
        if MainThreadMarker::new().is_none() {
            return;
        }
        let Some(ns_window) = ns_window_from_winit(window) else {
            return;
        };
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        // SAFETY: 位于主线程 `MainThreadMarker` 作用域内, 调用现代 macOS 14+ 激活接口.
        unsafe { snap_activate_app_modern() };
        ns_window.makeKeyAndOrderFront(None);
        NSCursor::crosshairCursor().set();
        CATransaction::commit();
        CATransaction::flush();
    });
}

/// 阶段 2 (首帧像素就绪后原子显露): 在单个无动画 `CATransaction` 内先无条件置前 (`orderFrontRegardless`) 再抢占前台焦点, 避免 macOS 14-27 协作式激活吞掉或延迟首帧窗口.
pub fn reveal_macos_overlay_window(window: &Window, focus: bool) {
    autoreleasepool(|_| {
        if MainThreadMarker::new().is_none() {
            return;
        }
        let Some(ns_window) = ns_window_from_winit(window) else {
            return;
        };
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        ns_window.orderFrontRegardless();
        if focus {
            // SAFETY: 位于主线程 `MainThreadMarker` 作用域内, 调用现代 macOS 14+ 激活接口.
            unsafe { snap_activate_app_modern() };
            ns_window.makeKeyAndOrderFront(None);
            NSCursor::crosshairCursor().set();
        }
        CATransaction::commit();
        CATransaction::flush();
    });
}

extern "C" fn global_esc_trampoline(ctx: *mut c_void) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if ctx.is_null() {
            return;
        }
        // SAFETY: `ctx` 指向由 `MacosGlobalEscMonitor` 持有的有效闭包含盒, 仅在主线程回调且早于 `Drop` 释放.
        let cb = unsafe { &*(ctx as *const Box<dyn Fn() + Send + 'static>) };
        cb();
    }));
}

/// 会话级全局 `Esc` 键观察器 RAII 守卫:
/// 仅在截屏覆盖窗显示期间挂载, 一旦系统协同激活未能立即将键盘焦点切到 `snap` (导致 `Esc` 发往底层应用),
/// 立即通知事件循环退出截图态, 消除「必须先点选区域才能按 Esc 退出」的卡死体验; 本应用已有焦点时不会重复触发.
pub struct MacosGlobalEscMonitor {
    token: *mut c_void,
    ctx_box: *mut Box<dyn Fn() + Send + 'static>,
}

impl MacosGlobalEscMonitor {
    #[must_use]
    pub fn install<F>(on_escape: F) -> Option<Self>
    where
        F: Fn() + Send + 'static,
    {
        MainThreadMarker::new()?;
        let boxed: Box<Box<dyn Fn() + Send + 'static>> = Box::new(Box::new(on_escape));
        let ctx_box = Box::into_raw(boxed);
        // SAFETY: 位于主线程, `ctx_box` 在 `Drop` 中先移除 monitor 后再回收.
        let token =
            unsafe { snap_install_global_esc_monitor(global_esc_trampoline, ctx_box.cast()) };
        if token.is_null() {
            // SAFETY: 安装失败, 立即回收闭包含盒.
            unsafe {
                drop(Box::from_raw(ctx_box));
            }
            return None;
        }
        Some(Self { token, ctx_box })
    }
}

impl Drop for MacosGlobalEscMonitor {
    fn drop(&mut self) {
        if !self.token.is_null() {
            // SAFETY: 先卸载 monitor 确保不再触发 `global_esc_trampoline`.
            unsafe {
                snap_remove_global_esc_monitor(self.token);
            }
            self.token = std::ptr::null_mut();
        }
        if !self.ctx_box.is_null() {
            // SAFETY: monitor 已卸载, 安全归还堆上闭包含盒.
            unsafe {
                drop(Box::from_raw(self.ctx_box));
            }
            self.ctx_box = std::ptr::null_mut();
        }
    }
}

/// 导出编码前立即无动画隐藏叠加层窗口, 避免重度无损压缩期间桌面被冻结遮罩卡住.
pub fn hide_macos_overlay_window(window: &Window) {
    autoreleasepool(|_| {
        let Some(ns_window) = ns_window_from_winit(window) else {
            return;
        };
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        ns_window.orderOut(None);
        CATransaction::commit();
        CATransaction::flush();
    });
}

/// 为常驻热待机进程申请 macOS 禁用 App Nap 令牌 (`NSActivityUserInitiatedAllowingIdleSystemSleep`):
/// 防止窗口全隐藏空闲几分钟后系统把 `snap _warm` 降频休眠导致快捷键唤醒抖动或 Socket 超时回退冷启动,
/// 同时允许系统正常进入空闲睡眠 (不影响合盖/待机续航).
pub struct MacosAppNapGuard {
    token: Retained<ProtocolObject<dyn NSObjectProtocol>>,
}

impl MacosAppNapGuard {
    #[must_use]
    pub fn acquire() -> Self {
        let info = NSProcessInfo::processInfo();
        let reason = NSString::from_str("Snap warm standby instant screenshot activation");
        let token = info.beginActivityWithOptions_reason(
            NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
            &reason,
        );
        Self { token }
    }
}

impl Drop for MacosAppNapGuard {
    fn drop(&mut self) {
        let info = NSProcessInfo::processInfo();
        // SAFETY: `self.token` 来自配对的 `beginActivityWithOptions_reason`, 结束活动归还系统令牌.
        unsafe {
            info.endActivity(&self.token);
        }
    }
}

/// 将叠加层在输入框激活期降至 IME 候选框之下 (`19`), 退出编辑后恢复顶层 (`1000`),
/// 避免 `1000`/`100` 遮挡 macOS 简体中文输入方式 (`layer=20`) 及其他系统/第三方输入法选字面板.
pub fn set_macos_overlay_ime_mode(window: &Window, ime_active: bool, keep_key: bool) {
    autoreleasepool(|_| {
        let Some(ns_window) = ns_window_from_winit(window) else {
            return;
        };
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        ns_window.setLevel(if ime_active {
            OVERLAY_IME_WINDOW_LEVEL
        } else {
            OVERLAY_NORMAL_WINDOW_LEVEL
        });
        if keep_key {
            ns_window.makeKeyAndOrderFront(None);
        }
        CATransaction::commit();
    });
}
