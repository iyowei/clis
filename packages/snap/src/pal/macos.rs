#![allow(unsafe_code)]

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::runtime::ProtocolObject;
use objc2::{MainThreadMarker, msg_send};
use objc2_app_kit::{
    NSApplication, NSColor, NSCursor, NSEvent, NSPasteboard, NSPasteboardItem,
    NSPasteboardTypeFileURL, NSPasteboardTypePNG, NSPasteboardTypeString, NSPasteboardWriting,
    NSRunningApplication, NSScreen, NSWindowAnimationBehavior, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_core_foundation::{CFDictionary, CFNumber, CFNumberType, CFString, CGRect};
use objc2_core_graphics::{
    CGRectMakeWithDictionaryRepresentation, CGWindowListCopyWindowInfo, CGWindowListOption,
};
use objc2_foundation::{
    NSActivityOptions, NSArray, NSData, NSLocale, NSPoint, NSProcessInfo, NSRect, NSSize, NSString,
    NSURL,
};
use objc2_quartz_core::{CALayer, CATransaction, kCAGravityResize};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use rayon::prelude::*;
use winit::window::Window;

use crate::coords::{LogicalPt, LogicalRect, MonitorMeta, WindowInfo};
use crate::export::OutputFormat;
use crate::pal::{
    DisplaySummary, ENV_TCC_HOST_APP, ENV_TCC_HOST_PATH, TccHostApp,
    extract_app_bundle_from_exe_path, is_ignored_system_app,
};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
    fn CGDisplayIsBuiltin(display: u32) -> u32;
    fn CGDisplayModelNumber(display: u32) -> u32;
    fn CGDisplayCopyDisplayMode(display: u32) -> *const c_void;
    fn CGDisplayModeGetWidth(mode: *const c_void) -> usize;
    fn CGDisplayModeGetPixelWidth(mode: *const c_void) -> usize;
    fn CGDisplayModeGetPixelHeight(mode: *const c_void) -> usize;
    fn CGGetActiveDisplayList(
        max_displays: u32,
        active_displays: *mut u32,
        display_count: *mut u32,
    ) -> i32;
    fn CGMainDisplayID() -> u32;
    fn CGDisplayBounds(display: u32) -> CGRect;
    static kCGColorSpaceSRGB: *const c_void;
    fn CGColorSpaceCreateWithName(name: *const c_void) -> *const c_void;
    fn CGDataProviderCreateWithData(
        info: *const c_void,
        data: *const c_void,
        size: usize,
        release_data: Option<extern "C" fn(*const c_void, *const c_void, usize)>,
    ) -> *const c_void;
    #[allow(clippy::too_many_arguments)]
    fn CGImageCreate(
        width: usize,
        height: usize,
        bits_per_component: usize,
        bits_per_pixel: usize,
        bytes_per_row: usize,
        space: *const c_void,
        bitmap_info: u32,
        provider: *const c_void,
        decode: *const f64,
        should_interpolate: bool,
        intent: u32,
    ) -> *const objc2_core_graphics::CGImage;
    fn CGImageGetWidth(image: *const c_void) -> usize;
    fn CGImageGetHeight(image: *const c_void) -> usize;
    fn CGImageGetBytesPerRow(image: *const c_void) -> usize;
    fn CGImageGetBitsPerPixel(image: *const c_void) -> usize;
    fn CGImageGetBitmapInfo(image: *const c_void) -> u32;
    fn CGImageGetDataProvider(image: *const c_void) -> *const c_void;
    fn CGDataProviderCopyData(provider: *const c_void) -> *const c_void;
}

#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    fn CGImageDestinationCreateWithData(
        data: *mut c_void,
        image_type: *const c_void,
        count: usize,
        options: *const c_void,
    ) -> *const c_void;
    fn CGImageDestinationAddImage(
        dest: *const c_void,
        image: *const c_void,
        properties: *const c_void,
    );
    fn CGImageDestinationFinalize(dest: *const c_void) -> bool;
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    static kAXTrustedCheckOptionPrompt: *const c_void;
    fn AXIsProcessTrusted() -> u8;
    fn AXIsProcessTrustedWithOptions(options: *const c_void) -> u8;
    fn AXUIElementCreateApplication(pid: i32) -> *const c_void;
    fn AXUIElementCopyElementAtPosition(
        application: *const c_void,
        x: f32,
        y: f32,
        element: *mut *const c_void,
    ) -> i32;
    fn AXUIElementCopyAttributeValue(
        element: *const c_void,
        attribute: *const c_void,
        value: *mut *const c_void,
    ) -> i32;
    fn AXValueGetValue(value: *const c_void, value_type: u32, value_ptr: *mut c_void) -> u8;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFBooleanTrue: *const c_void;
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;
    fn CFDictionaryCreate(
        allocator: *const c_void,
        keys: *const *const c_void,
        values: *const *const c_void,
        num_values: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> *const c_void;
    fn CFRelease(cf: *const c_void);
    fn CFGetTypeID(cf: *const c_void) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFNumberGetTypeID() -> usize;
    fn CFDictionaryGetTypeID() -> usize;
    fn CFDataCreateMutable(allocator: *const c_void, capacity: isize) -> *mut c_void;
    fn CFDataGetBytePtr(the_data: *const c_void) -> *const u8;
    fn CFDataGetLength(the_data: *const c_void) -> isize;
}

#[link(name = "Accelerate", kind = "framework")]
unsafe extern "C" {
    fn vImageBoxConvolve_ARGB8888(
        src: *const VImageBuffer,
        dest: *const VImageBuffer,
        temp_buffer: *mut c_void,
        src_offset_to_roi_x: usize,
        src_offset_to_roi_y: usize,
        kernel_height: u32,
        kernel_width: u32,
        background_color: *const u8,
        flags: u32,
    ) -> isize;
    fn vImageScale_ARGB8888(
        src: *const VImageBuffer,
        dest: *const VImageBuffer,
        temp_buffer: *mut c_void,
        flags: u32,
    ) -> isize;
}

#[repr(C)]
struct VImageBuffer {
    data: *mut c_void,
    height: usize,
    width: usize,
    row_bytes: usize,
}

const KV_IMAGE_NO_ERROR: isize = 0;
const KV_IMAGE_EDGE_EXTEND: u32 = 8;
const KV_IMAGE_HIGH_QUALITY_RESAMPLING: u32 = 32;
const KV_IMAGE_GET_TEMP_BUFFER_SIZE: u32 = 128;

unsafe extern "C" {
    fn proc_pidpath(pid: libc::c_int, buffer: *mut c_void, buffersize: u32) -> libc::c_int;
    fn proc_pidinfo(
        pid: libc::c_int,
        flavor: libc::c_int,
        arg: u64,
        buffer: *mut c_void,
        buffersize: libc::c_int,
    ) -> libc::c_int;
}

const PROC_PIDTBSDINFO: libc::c_int = 3;
const PROC_PIDPATHINFO_MAXSIZE: usize = 4096;

#[repr(C)]
struct ProcBsdInfo {
    pbi_flags: u32,
    pbi_status: u32,
    pbi_xstatus: u32,
    pbi_pid: u32,
    pbi_ppid: u32,
    pbi_uid: u32,
    pbi_gid: u32,
    pbi_ruid: u32,
    pbi_rgid: u32,
    pbi_svuid: u32,
    pbi_svgid: u32,
    rfu_1: u32,
    pbi_comm: [u8; 16],
    pbi_name: [u8; 32],
    pbi_nfiles: u32,
    pbi_pgid: u32,
    pbi_pjobc: u32,
    e_tdev: u32,
    e_tpgid: u32,
    pbi_nice: i32,
    pbi_start_tvsec: u64,
    pbi_start_tvusec: u64,
}

struct CfGuard(*const c_void);

impl Drop for CfGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` 由 Create/Copy 规则拥有 +1 引用计数.
            unsafe { CFRelease(self.0) };
        }
    }
}

#[repr(C)]
#[derive(Default)]
struct AxPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Default)]
struct AxSize {
    w: f64,
    h: f64,
}

/// 检测 macOS 是否已授予「辅助功能 (Accessibility)」权限 (用于 Tab 切换 UI 元素级吸附与长截图自动滚动).
#[must_use]
pub fn has_accessibility_permission() -> bool {
    // SAFETY: CoreServices/HIServices 无参数只读权限查询.
    unsafe { AXIsProcessTrusted() != 0 }
}

/// 调用 `AXIsProcessTrustedWithOptions({ kAXTrustedCheckOptionPrompt: true })`,
/// 向 macOS TCC 注册当前进程 / 负责宿主应用并弹出系统授权引导.
pub fn request_accessibility_permission_prompt() -> bool {
    // SAFETY: `kAXTrustedCheckOptionPrompt` 与 `kCFBooleanTrue` 为系统静态 CoreFoundation/HIServices 常量.
    let (key, val) = unsafe { (kAXTrustedCheckOptionPrompt, kCFBooleanTrue) };
    if key.is_null() || val.is_null() {
        return has_accessibility_permission();
    }
    let keys = [key];
    let vals = [val];
    // SAFETY: `keys` / `vals` 长度为 1 且含有效 CF 对象指针; `CFDictionaryCreate` 返回 +1 引用由 `CfGuard` 释放.
    let dict = unsafe {
        CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            vals.as_ptr(),
            1,
            (&raw const kCFTypeDictionaryKeyCallBacks).cast::<c_void>(),
            (&raw const kCFTypeDictionaryValueCallBacks).cast::<c_void>(),
        )
    };
    if dict.is_null() {
        return has_accessibility_permission();
    }
    let _guard = CfGuard(dict);
    // SAFETY: `dict` 为有效 `CFDictionaryRef`.
    unsafe { AXIsProcessTrustedWithOptions(dict) != 0 }
}

/// 辅助功能一键授权流程: 未授权时先调用 `AXIsProcessTrustedWithOptions(prompt: true)` 完成 TCC 注册并直达系统设置面板; 已授权时直接打开面板.
pub fn open_accessibility_permission_flow() -> bool {
    if has_accessibility_permission() {
        open_macos_privacy_settings("Privacy_Accessibility");
        return true;
    }
    let trusted = request_accessibility_permission_prompt();
    if !trusted {
        open_macos_privacy_settings("Privacy_Accessibility");
    }
    trusted
}

/// 屏幕录制一键授权流程: 未授权时先调用 `CGRequestScreenCaptureAccess()` 完成 TCC 注册并直达系统设置面板; 已授权时直接打开面板.
pub fn open_screen_recording_permission_flow() -> bool {
    if has_screen_recording_permission() {
        open_macos_privacy_settings("Privacy_ScreenCapture");
        return true;
    }
    let granted = request_screen_recording_permission();
    if !granted {
        open_macos_privacy_settings("Privacy_ScreenCapture");
    }
    granted
}

/// 解析当前 `snap` 可执行文件的规范绝对路径 (解引用符号链接, 失败时回退原路径).
#[must_use]
pub fn canonical_binary_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .map(|p| std::fs::canonicalize(&p).unwrap_or(p))
        .unwrap_or_else(|| PathBuf::from("snap"))
}

fn pid_executable_path(pid: i32) -> Option<PathBuf> {
    if pid <= 1 {
        return None;
    }
    let mut buf = [0_u8; PROC_PIDPATHINFO_MAXSIZE];
    // SAFETY: `buf` 具备 `PROC_PIDPATHINFO_MAXSIZE` 字节可写空间, `proc_pidpath` 写入 NUL 结尾 UTF-8 路径.
    let len = unsafe {
        proc_pidpath(
            pid as libc::c_int,
            buf.as_mut_ptr().cast::<c_void>(),
            buf.len() as u32,
        )
    };
    if len <= 0 {
        return None;
    }
    let slice = &buf[..usize::try_from(len).ok()?];
    let text = std::str::from_utf8(slice).ok()?.trim_end_matches('\0');
    if text.is_empty() {
        None
    } else {
        Some(PathBuf::from(text))
    }
}

fn pid_parent_and_pgid(pid: i32) -> Option<(i32, i32)> {
    if pid <= 1 {
        return None;
    }
    let mut info = std::mem::MaybeUninit::<ProcBsdInfo>::zeroed();
    let size = std::mem::size_of::<ProcBsdInfo>() as libc::c_int;
    // SAFETY: `info` 指向 `ProcBsdInfo` 栈缓冲, 与 `PROC_PIDTBSDINFO` 内核结构体布局一致.
    let ret = unsafe {
        proc_pidinfo(
            pid as libc::c_int,
            PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast::<c_void>(),
            size,
        )
    };
    if ret < size {
        return None;
    }
    // SAFETY: `proc_pidinfo` 返回字节数 >= `size`, 结构体已完整初始化.
    let info = unsafe { info.assume_init() };
    let ppid = i32::try_from(info.pbi_ppid).ok()?;
    let pgid = i32::try_from(info.pbi_pgid).ok()?;
    Some((ppid, pgid))
}

/// 检测 macOS TCC 权限归属的宿主 `.app` 应用 (顺序: 自身 `.app` 包 -> 透传环境变量 -> 祖先进程链与进程组领头进程 `pgid`).
#[must_use]
pub fn detect_tcc_host_app() -> Option<TccHostApp> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(self_app) = extract_app_bundle_from_exe_path(&exe, true) {
            return Some(self_app);
        }
        if let Ok(canon) = std::fs::canonicalize(&exe)
            && let Some(self_app) = extract_app_bundle_from_exe_path(&canon, true)
        {
            return Some(self_app);
        }
    }

    if let (Ok(name), Ok(path_str)) = (
        std::env::var(ENV_TCC_HOST_APP),
        std::env::var(ENV_TCC_HOST_PATH),
    ) {
        let trimmed_name = name.trim();
        let trimmed_path = path_str.trim();
        if !trimmed_name.is_empty() && !trimmed_path.is_empty() {
            return Some(TccHostApp {
                display_name: trimmed_name.to_string(),
                bundle_path: PathBuf::from(trimmed_path),
                is_self_bundle: false,
            });
        }
    }

    // SAFETY: `getpid` / `getpgrp` 为只读 POSIX 系统调用.
    let mut pid = unsafe { libc::getpid() };
    let self_pgid = unsafe { libc::getpgrp() };
    let mut visited = [0_i32; 16];
    let mut visited_len = 0_usize;

    while pid > 1 && visited_len < visited.len() {
        if visited[..visited_len].contains(&pid) {
            break;
        }
        visited[visited_len] = pid;
        visited_len += 1;

        if let Some(exe_path) = pid_executable_path(pid)
            && let Some(app) = extract_app_bundle_from_exe_path(&exe_path, false)
        {
            return Some(app);
        }

        let Some((ppid, pgid)) = pid_parent_and_pgid(pid) else {
            break;
        };
        if pgid > 1
            && pgid != pid
            && let Some(pg_path) = pid_executable_path(pgid)
            && let Some(app) = extract_app_bundle_from_exe_path(&pg_path, false)
        {
            return Some(app);
        }
        if ppid <= 1 || ppid == pid {
            break;
        }
        pid = ppid;
    }

    if self_pgid > 1
        && let Some(pg_path) = pid_executable_path(self_pgid)
        && let Some(app) = extract_app_bundle_from_exe_path(&pg_path, false)
    {
        return Some(app);
    }

    None
}

/// 在 macOS 访达 (Finder) 中定位并高亮指定 `.app` 包或二进制文件.
pub fn reveal_in_finder(path: &Path) {
    let resolved = if path.exists() {
        path.to_path_buf()
    } else if let Ok(canon) = std::fs::canonicalize(path) {
        canon
    } else {
        path.to_path_buf()
    };

    if let Some(ws_cls) = objc2::runtime::AnyClass::get(c"NSWorkspace") {
        let path_str = NSString::from_str(&resolved.to_string_lossy());
        let file_url = NSURL::fileURLWithPath(&path_str);
        let arr = NSArray::from_slice(&[&*file_url]);
        // SAFETY: `NSWorkspace.sharedWorkspace` 返回有效单例, `activateFileViewerSelectingURLs:` 接收 `NSArray<NSURL *>`.
        let ws: Option<Retained<AnyObject>> = unsafe { msg_send![ws_cls, sharedWorkspace] };
        if let Some(ws) = ws {
            unsafe {
                let _: () = msg_send![&*ws, activateFileViewerSelectingURLs: &*arr];
            }
            return;
        }
    }

    if let Ok(child) = std::process::Command::new("/usr/bin/open")
        .args(["-R", "--"])
        .arg(&resolved)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        crate::export_queue::reap_detached_child(child);
    }
}

/// 按当前 macOS 大版本返回标准窗口圆角半径 (macOS 26/27 Liquid Glass 为 `19.0pt`, macOS 15 及更早版本为 `10.0pt`).
#[must_use]
pub fn macos_window_corner_radius_pt() -> f32 {
    static RADIUS: OnceLock<f32> = OnceLock::new();
    *RADIUS.get_or_init(|| {
        let major = NSProcessInfo::processInfo()
            .operatingSystemVersion()
            .majorVersion;
        if major >= 26 { 19.0 } else { 10.0 }
    })
}

fn read_ax_element_rect(elem_raw: *const c_void) -> Option<LogicalRect> {
    const K_AX_VALUE_CGPOINT: u32 = 1;
    const K_AX_VALUE_CGSIZE: u32 = 2;

    if elem_raw.is_null() {
        return None;
    }
    let attr_pos = CFString::from_str("AXPosition");
    let attr_size = CFString::from_str("AXSize");
    let mut pos_val: *const c_void = std::ptr::null();
    let mut size_val: *const c_void = std::ptr::null();
    // SAFETY: 查询 `AXPosition` 与 `AXSize` 属性值.
    let ok_pos = unsafe {
        AXUIElementCopyAttributeValue(
            elem_raw,
            attr_pos.as_ref() as *const CFString as *const c_void,
            &mut pos_val,
        )
    } == 0
        && !pos_val.is_null();
    let _pos_guard = CfGuard(pos_val);
    let ok_size = unsafe {
        AXUIElementCopyAttributeValue(
            elem_raw,
            attr_size.as_ref() as *const CFString as *const c_void,
            &mut size_val,
        )
    } == 0
        && !size_val.is_null();
    let _size_guard = CfGuard(size_val);
    if !ok_pos || !ok_size {
        return None;
    }

    let mut ax_pt = AxPoint::default();
    let mut ax_sz = AxSize::default();
    // SAFETY: 从 `AXValue` 提取 `CGPoint` 与 `CGSize`.
    let got_pt = unsafe {
        AXValueGetValue(
            pos_val,
            K_AX_VALUE_CGPOINT,
            (&raw mut ax_pt).cast::<c_void>(),
        ) != 0
    };
    let got_sz = unsafe {
        AXValueGetValue(
            size_val,
            K_AX_VALUE_CGSIZE,
            (&raw mut ax_sz).cast::<c_void>(),
        ) != 0
    };
    if !got_pt
        || !got_sz
        || !ax_pt.x.is_finite()
        || !ax_pt.y.is_finite()
        || !ax_sz.w.is_finite()
        || !ax_sz.h.is_finite()
        || ax_sz.w < 8.0
        || ax_sz.h < 8.0
    {
        return None;
    }
    Some(LogicalRect {
        x: ax_pt.x,
        y: ax_pt.y,
        w: ax_sz.w,
        h: ax_sz.h,
    })
}

/// 校验并裁剪 `AXUIElementCopyElementAtPosition` 返回的元素矩形:
/// 1) 必须包含鼠标点 `pt` (容差 `1pt`);
/// 2) 若归属 `AXWindow` 矩形已知且与 `clip_to_window` 明显不匹配 (多窗口同 PID 串窗), 立即拒绝;
/// 3) 与 `clip_to_window` 求交后须至少保留 25% 元素面积且尺寸 >= 8pt, 防止越界溢出窗口边界.
pub(crate) fn sanitize_ax_element_rect(
    el_rect: LogicalRect,
    pt: LogicalPt,
    clip_to_window: LogicalRect,
    owner_win_rect: Option<LogicalRect>,
) -> Option<LogicalRect> {
    if !el_rect.x.is_finite()
        || !el_rect.y.is_finite()
        || !el_rect.w.is_finite()
        || !el_rect.h.is_finite()
        || el_rect.w < 8.0
        || el_rect.h < 8.0
    {
        return None;
    }
    if pt.x < el_rect.x - 1.0
        || pt.x > el_rect.x + el_rect.w + 1.0
        || pt.y < el_rect.y - 1.0
        || pt.y > el_rect.y + el_rect.h + 1.0
    {
        return None;
    }

    if let Some(ow) = owner_win_rect {
        let near_match = (ow.x - clip_to_window.x).abs() <= 12.0
            && (ow.y - clip_to_window.y).abs() <= 12.0
            && (ow.w - clip_to_window.w).abs() <= 12.0
            && (ow.h - clip_to_window.h).abs() <= 12.0;
        if !near_match {
            let ix1 = ow.x.max(clip_to_window.x);
            let iy1 = ow.y.max(clip_to_window.y);
            let ix2 = (ow.x + ow.w).min(clip_to_window.x + clip_to_window.w);
            let iy2 = (ow.y + ow.h).min(clip_to_window.y + clip_to_window.h);
            let inter = (ix2 - ix1).max(0.0) * (iy2 - iy1).max(0.0);
            let union = (ow.w * ow.h + clip_to_window.w * clip_to_window.h - inter).max(1.0);
            if inter / union < 0.75 {
                return None;
            }
        }
    }

    let x1 = el_rect.x.max(clip_to_window.x);
    let y1 = el_rect.y.max(clip_to_window.y);
    let x2 = (el_rect.x + el_rect.w).min(clip_to_window.x + clip_to_window.w);
    let y2 = (el_rect.y + el_rect.h).min(clip_to_window.y + clip_to_window.h);
    let iw = x2 - x1;
    let ih = y2 - y1;
    if iw < 8.0 || ih < 8.0 {
        return None;
    }
    let el_area = el_rect.w * el_rect.h;
    if el_area <= 0.0 || (iw * ih) / el_area < 0.25 {
        return None;
    }
    Some(LogicalRect {
        x: x1,
        y: y1,
        w: iw,
        h: ih,
    })
}

/// 通过 macOS `AXUIElementCopyElementAtPosition` 探测给定进程窗口内鼠标坐标下的 UI 元素矩形与角色名,
/// 并严格校验归属窗口与边界交集防止多窗口同 PID 串窗与滚动区溢出.
#[must_use]
pub fn ui_element_at_logical_pt(
    pid: u32,
    pt: LogicalPt,
    clip_to_window: LogicalRect,
) -> Option<(LogicalRect, Option<String>)> {
    if pid == 0 || !has_accessibility_permission() {
        return None;
    }
    let pid_i32 = i32::try_from(pid).ok()?;
    // SAFETY: `AXUIElementCreateApplication` 返回新建引用, 由 `CfGuard` 自动释放.
    let app_raw = unsafe { AXUIElementCreateApplication(pid_i32) };
    if app_raw.is_null() {
        return None;
    }
    let _app_guard = CfGuard(app_raw);

    let mut elem_raw: *const c_void = std::ptr::null();
    // SAFETY: `app_raw` 为有效 AXUIElement, `elem_raw` 接收输出 (+1 引用).
    let err = unsafe {
        AXUIElementCopyElementAtPosition(app_raw, pt.x as f32, pt.y as f32, &mut elem_raw)
    };
    if err != 0 || elem_raw.is_null() {
        return None;
    }
    let _elem_guard = CfGuard(elem_raw);

    let raw_rect = read_ax_element_rect(elem_raw)?;

    let attr_role = CFString::from_str("AXRole");
    let mut role_name: Option<String> = None;
    let mut is_window_role = false;
    let mut role_val: *const c_void = std::ptr::null();
    // SAFETY: 可选读取 `AXRole` 并校验 CFString 类型 ID 后再转为 Rust String.
    let ok_role = unsafe {
        AXUIElementCopyAttributeValue(
            elem_raw,
            attr_role.as_ref() as *const CFString as *const c_void,
            &mut role_val,
        ) == 0
            && !role_val.is_null()
            && CFGetTypeID(role_val) == CFStringGetTypeID()
    };
    let _role_guard = CfGuard(role_val);
    if ok_role {
        // SAFETY: 上行已验证 `role_val` 非空且 CFTypeID 等于 `CFStringGetTypeID`.
        let raw_role = unsafe { (*(role_val as *const CFString)).to_string() };
        is_window_role = raw_role == "AXWindow";
        let clean = raw_role.strip_prefix("AX").unwrap_or(&raw_role).trim();
        if !clean.is_empty() {
            role_name = Some(clean.to_string());
        }
    }

    let owner_win_rect = if is_window_role {
        Some(raw_rect)
    } else {
        let attr_win = CFString::from_str("AXWindow");
        let mut win_val: *const c_void = std::ptr::null();
        // SAFETY: 可选读取元素所属 `AXWindow` 属性, 非空返回由 `CfGuard` 释放.
        let ok_win = unsafe {
            AXUIElementCopyAttributeValue(
                elem_raw,
                attr_win.as_ref() as *const CFString as *const c_void,
                &mut win_val,
            ) == 0
                && !win_val.is_null()
        };
        let _win_guard = CfGuard(win_val);
        if ok_win {
            read_ax_element_rect(win_val)
        } else {
            None
        }
    };

    let clipped = sanitize_ax_element_rect(raw_rect, pt, clip_to_window, owner_win_rect)?;
    Some((clipped, role_name))
}

/// 检查 macOS 屏幕录制权限是否已授予.
#[must_use]
pub fn has_screen_recording_permission() -> bool {
    // SAFETY: CoreGraphics C ABI 无参数纯只读查询.
    unsafe { CGPreflightScreenCaptureAccess() }
}

/// 触发 macOS 屏幕录制权限引导 (必要时系统弹窗提示).
#[must_use]
pub fn request_screen_recording_permission() -> bool {
    // SAFETY: CoreGraphics C ABI 无参数授权请求.
    unsafe { CGRequestScreenCaptureAccess() }
}

/// 打开 macOS 系统设置对应隐私授权面板 (仅限显式白名单面板).
pub fn open_macos_privacy_settings(pane: &str) {
    let validated = match pane {
        "Privacy_ScreenCapture" => "Privacy_ScreenCapture",
        "Privacy_Accessibility" => "Privacy_Accessibility",
        _ => return,
    };
    let uri = format!("x-apple.systempreferences:com.apple.preference.security?{validated}");
    if let Ok(child) = std::process::Command::new("/usr/bin/open")
        .arg(&uri)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        crate::export_queue::reap_detached_child(child);
    }
}

/// 读取 macOS `NSLocale.preferredLanguages` 首选系统语言 (不受 Karabiner/launchd 无 env 影响).
#[must_use]
pub fn system_preferred_language() -> Option<String> {
    let langs = NSLocale::preferredLanguages();
    if langs.is_empty() {
        None
    } else {
        Some(langs.objectAtIndex(0).to_string())
    }
}

const MAX_CLIPBOARD_TEMP_FILES: usize = 12;

/// 通过 macOS 原生 `NSPasteboard::generalPasteboard()` 写入纯文本 (彻底替代 `arboard`).
pub fn copy_text_to_clipboard_macos(text: &str) -> Result<(), String> {
    autoreleasepool(|_| {
        let pb = NSPasteboard::generalPasteboard();
        pb.clearContents();
        let ns = NSString::from_str(text);
        // SAFETY: `NSPasteboardTypeString` 为 AppKit 静态字符串常量.
        let ok = unsafe { pb.setString_forType(&ns, NSPasteboardTypeString) };
        if ok {
            Ok(())
        } else {
            Err("NSPasteboard failed to accept text".to_string())
        }
    })
}

/// 通过 macOS 原生 `NSPasteboard::generalPasteboard()` 读取纯文本 (彻底替代 `arboard`).
#[must_use]
pub fn read_text_from_clipboard_macos() -> Option<String> {
    autoreleasepool(|_| {
        let pb = NSPasteboard::generalPasteboard();
        // SAFETY: `NSPasteboardTypeString` 为 AppKit 静态字符串常量.
        unsafe { pb.stringForType(NSPasteboardTypeString) }.map(|s| s.to_string())
    })
}

/// 通过 macOS 原生 `NSPasteboard::generalPasteboard()` 校验剪贴板可用性.
#[must_use]
pub fn check_clipboard_ready_macos() -> bool {
    autoreleasepool(|_| {
        let _ = NSPasteboard::generalPasteboard();
        true
    })
}

/// 将无损优化后的图像字节写入 macOS 系统剪贴板.
/// PNG 不透明直写 `public.png`; 含透明裁剪像素或使用 AVIF/WebP 格式时写入对应扩展名临时文件 (`public.file-url`) + 格式 UTI + `public.png` 双重回退, 兼顾文件发送端与位图粘贴软件.
pub fn copy_image_to_clipboard_macos(
    encoded_bytes: &[u8],
    fallback_png: Option<&[u8]>,
    format: OutputFormat,
    has_alpha: bool,
) -> Result<(), String> {
    autoreleasepool(|_| {
        let pb = NSPasteboard::generalPasteboard();
        pb.clearContents();
        let encoded_data = NSData::with_bytes(encoded_bytes);

        let need_file_url = has_alpha || format != OutputFormat::Png;
        if need_file_url
            && let Some(temp_path) = write_temp_clipboard_image(encoded_bytes, format.extension())
        {
            let path_str = NSString::from_str(&temp_path.to_string_lossy());
            let file_url = NSURL::fileURLWithPath(&path_str);
            if let Some(url_str) = file_url.absoluteString() {
                let item = NSPasteboardItem::new();
                let uti_ns = NSString::from_str(format.uti_macos());
                // SAFETY: `NSPasteboardTypeFileURL` 与 `NSPasteboardTypePNG` 为 AppKit 静态字符串常量.
                let (ok_url, ok_fmt) = unsafe {
                    (
                        item.setString_forType(&url_str, NSPasteboardTypeFileURL),
                        item.setData_forType(&encoded_data, &uti_ns),
                    )
                };
                let ok_fallback = if format == OutputFormat::Png {
                    true
                } else if let Some(png_raw) = fallback_png {
                    let png_data = NSData::with_bytes(png_raw);
                    // SAFETY: `NSPasteboardTypePNG` 为 AppKit 静态字符串常量.
                    unsafe { item.setData_forType(&png_data, NSPasteboardTypePNG) }
                } else {
                    true
                };
                if ok_url && ok_fmt && ok_fallback {
                    let obj: &ProtocolObject<dyn NSPasteboardWriting> =
                        ProtocolObject::from_ref(&*item);
                    let arr = NSArray::from_slice(&[obj]);
                    if pb.writeObjects(&arr) {
                        return Ok(());
                    }
                }
                let _ = std::fs::remove_file(&temp_path);
            }
            pb.clearContents();
        }

        let primary_data = if format == OutputFormat::Png {
            encoded_data
        } else if let Some(png_raw) = fallback_png {
            NSData::with_bytes(png_raw)
        } else {
            encoded_data
        };
        // SAFETY: `NSPasteboardTypePNG` 是 AppKit 静态常量, `primary_data` 为有效 retained `NSData`.
        let ok = unsafe { pb.setData_forType(Some(&primary_data), NSPasteboardTypePNG) };
        if ok {
            Ok(())
        } else {
            Err("NSPasteboard failed to accept image data".to_string())
        }
    })
}

fn write_temp_clipboard_image(bytes: &[u8], ext: &str) -> Option<PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};

    let uid = unsafe { libc::geteuid() };
    let dir = std::env::temp_dir().join(format!("snap-clip-{uid}"));
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    builder.create(&dir).ok()?;
    let meta = std::fs::symlink_metadata(&dir).ok()?;
    if meta.file_type().is_symlink() || !meta.is_dir() || meta.uid() != uid {
        return None;
    }
    let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    prune_clipboard_temp_dir(&dir, MAX_CLIPBOARD_TEMP_FILES.saturating_sub(1));
    let path = dir.join(format!("snap-{}.{ext}", crate::overlay::short_id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)
        .ok()?;
    file.write_all(bytes).ok()?;
    Some(path)
}

fn prune_clipboard_temp_dir(dir: &Path, keep_newest: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            if !e.file_type().is_ok_and(|t| t.is_file()) {
                return None;
            }
            let path = e.path();
            let ext = path.extension().and_then(|s| s.to_str());
            if !matches!(ext, Some("png" | "avif" | "webp")) {
                return None;
            }
            let modified = e
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            Some((modified, path))
        })
        .collect();
    if files.len() <= keep_newest {
        return;
    }
    files.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (_, old_path) in files.into_iter().skip(keep_newest) {
        let _ = std::fs::remove_file(old_path);
    }
}

/// 获取光标当前全局逻辑坐标 (转换为左上角原点).
#[must_use]
pub fn cursor_logical_position(primary_height_logical: f64) -> Option<LogicalPt> {
    let pt = NSEvent::mouseLocation();
    Some(LogicalPt {
        x: pt.x,
        y: primary_height_logical - pt.y,
    })
}

/// 判断 macOS `NSRunningApplication.bundleIdentifier` 是否属于系统桌面壳/隐藏辅助服务 (与系统界面语言无关, 解决中文 macOS 本地化进程名绕过英文黑名单问题).
#[must_use]
pub(crate) fn is_ignored_macos_bundle_id(bundle_id: &str) -> bool {
    matches!(
        bundle_id,
        "com.apple.dock"
            | "com.apple.controlcenter"
            | "com.apple.notificationcenterui"
            | "com.apple.wallpaper.agent"
            | "com.apple.WindowManager"
            | "com.apple.MenuBarAgent"
            | "com.apple.universalcontrol"
            | "com.apple.loginwindow"
            | "com.apple.UserNotificationCenter"
            | "com.apple.SafariPlatformSupport.Helper"
    ) || bundle_id.starts_with("com.apple.TextInputUI.")
        || bundle_id.starts_with("com.apple.inputmethod.")
}

/// 单遍扫描 macOS 可见应用窗口 (含普通窗 `layer=0`、浮动面板/画中画/置顶窗 `layer=3` 及模态弹窗/面板 `layer=8`),
/// 按 Z-order 从前往后排列, 通过语言无关 `bundleIdentifier` 缓存 + 英文兜底过滤系统壳层与输入法辅助窗.
#[must_use]
pub fn collect_visible_windows_macos() -> Vec<WindowInfo> {
    autoreleasepool(|_| {
        let self_pid = std::process::id();
        let mut windows = Vec::new();
        let mut pid_bundles: HashMap<u32, Option<String>> = HashMap::new();

        let Some(cf_array) = CGWindowListCopyWindowInfo(
            CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
            0,
        ) else {
            return windows;
        };

        let count = cf_array.count();
        for idx in 0..count {
            // SAFETY: `cf_array` 由 `CGWindowListCopyWindowInfo` 返回, 检查非空与真实 CFDictionary 类型后借用.
            let dict_ptr = unsafe { cf_array.value_at_index(idx) } as *const CFDictionary;
            if dict_ptr.is_null()
                || unsafe { CFGetTypeID(dict_ptr.cast()) != CFDictionaryGetTypeID() }
            {
                continue;
            }
            // SAFETY: 经非空与 CFTypeID 校验后借用 `cf_array` 持有的有效字典引用.
            let dict = unsafe { &*dict_ptr };

            let Some(layer) = dict_i32(dict, "kCGWindowLayer") else {
                continue;
            };
            if !matches!(layer, 0 | 3 | 8) {
                continue;
            }

            if let Some(alpha) = dict_f64(dict, "kCGWindowAlpha")
                && alpha <= 0.01
            {
                continue;
            }

            let Some(pid) = dict_i32(dict, "kCGWindowOwnerPID") else {
                continue;
            };
            let pid_u32 = u32::try_from(pid).unwrap_or(0);
            if pid_u32 == self_pid {
                continue;
            }

            let Some(bounds) = dict_rect(dict, "kCGWindowBounds") else {
                continue;
            };
            if bounds.size.width < 24.0 || bounds.size.height < 24.0 {
                continue;
            }

            let Some(id) = dict_i32(dict, "kCGWindowNumber").and_then(|n| u32::try_from(n).ok())
            else {
                continue;
            };

            let bundle_id = pid_bundles.entry(pid_u32).or_insert_with(|| {
                NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
                    .and_then(|app| app.bundleIdentifier())
                    .map(|b| b.to_string())
            });
            if bundle_id.as_deref().is_some_and(is_ignored_macos_bundle_id) {
                continue;
            }

            let app_name = dict_string(dict, "kCGWindowOwnerName").unwrap_or_default();
            if is_ignored_system_app(&app_name) {
                continue;
            }
            let title = dict_string(dict, "kCGWindowName").unwrap_or_default();

            windows.push(WindowInfo {
                id,
                pid: pid_u32,
                app_name,
                title,
                rect: LogicalRect {
                    x: bounds.origin.x,
                    y: bounds.origin.y,
                    w: bounds.size.width,
                    h: bounds.size.height,
                },
            });
        }

        windows
    })
}

fn dict_raw_value(dict: &CFDictionary, key: &str) -> *const c_void {
    let cf_key = CFString::from_str(key);
    let key_ptr: *const CFString = cf_key.as_ref();
    // SAFETY: `key_ptr` 指向栈上存活的 `CFString` 键, `dict` 为有效 `CFDictionary` 引用.
    unsafe { dict.value(key_ptr.cast()) }
}

fn dict_i32(dict: &CFDictionary, key: &str) -> Option<i32> {
    let ptr = dict_raw_value(dict, key);
    if ptr.is_null() || unsafe { CFGetTypeID(ptr) != CFNumberGetTypeID() } {
        return None;
    }
    let ptr = ptr as *const CFNumber;
    let mut val = 0_i32;
    // SAFETY: 已校验 `ptr` 非空且 CFTypeID 等于 `CFNumberGetTypeID`, 输出指针指向栈上 `i32`.
    let ok = unsafe { (*ptr).value(CFNumberType::IntType, (&raw mut val).cast()) };
    ok.then_some(val)
}

fn dict_f64(dict: &CFDictionary, key: &str) -> Option<f64> {
    let ptr = dict_raw_value(dict, key);
    if ptr.is_null() || unsafe { CFGetTypeID(ptr) != CFNumberGetTypeID() } {
        return None;
    }
    let ptr = ptr as *const CFNumber;
    let mut val = 0_f64;
    // SAFETY: 已校验 `ptr` 非空且 CFTypeID 等于 `CFNumberGetTypeID`, 输出指针指向栈上 `f64`.
    let ok = unsafe { (*ptr).value(CFNumberType::Float64Type, (&raw mut val).cast()) };
    ok.then_some(val)
}

fn dict_string(dict: &CFDictionary, key: &str) -> Option<String> {
    let ptr = dict_raw_value(dict, key);
    if ptr.is_null() || unsafe { CFGetTypeID(ptr) != CFStringGetTypeID() } {
        return None;
    }
    let ptr = ptr as *const CFString;
    // SAFETY: 已校验 `ptr` 非空且 CFTypeID 等于 `CFStringGetTypeID`.
    Some(unsafe { (*ptr).to_string() })
}

fn dict_rect(dict: &CFDictionary, key: &str) -> Option<CGRect> {
    let ptr = dict_raw_value(dict, key);
    if ptr.is_null() || unsafe { CFGetTypeID(ptr) != CFDictionaryGetTypeID() } {
        return None;
    }
    let ptr = ptr as *const CFDictionary;
    let mut rect = CGRect::default();
    // SAFETY: 已校验 `ptr` 非空且 CFTypeID 等于 `CFDictionaryGetTypeID`.
    let ok = unsafe { CGRectMakeWithDictionaryRepresentation(Some(&*ptr), &mut rect) };
    ok.then_some(rect)
}

fn ns_window_from_winit(window: &Window) -> Option<objc2::rc::Retained<objc2_app_kit::NSWindow>> {
    let handle = window.window_handle().ok()?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return None;
    };
    // SAFETY: `appkit.ns_view` 源自当前活跃的 `winit::window::Window` 主线程句柄.
    let ns_view: &objc2_app_kit::NSView = unsafe { appkit.ns_view.cast().as_ref() };
    ns_view.window()
}

/// macOS 显示器原生刘海安全区与内置面板物理圆角描述 (必须在主线程采集 `NSScreen` 属性).
#[derive(Debug, Clone)]
pub struct MacDisplayGeometry {
    pub display_id: u32,
    pub safe_area_top_pt: f64,
    pub physical_corner_radius_pt: f64,
}

fn screen_display_id(screen: &NSScreen) -> u32 {
    let desc = screen.deviceDescription();
    let key = NSString::from_str("NSScreenNumber");
    // SAFETY: `deviceDescription` 返回有效 `NSDictionary`, `"NSScreenNumber"` 值为 `NSNumber`.
    let val: Option<Retained<AnyObject>> = unsafe { msg_send![&*desc, objectForKey: &*key] };
    val.map_or(0, |v| {
        // SAFETY: `NSNumber::unsignedIntValue` 返回对应的 `CGDirectDisplayID`.
        unsafe { msg_send![&*v, unsignedIntValue] }
    })
}

/// 在主线程采样全部显示器 `NSScreen` 刘海安全区与内置面板物理圆角特征.
#[must_use]
pub fn collect_macos_display_geometries() -> (f64, Vec<MacDisplayGeometry>) {
    let Some(mtm) = MainThreadMarker::new() else {
        return (0.0, Vec::new());
    };
    let screens = NSScreen::screens(mtm);
    let count = screens.count();
    if count == 0 {
        return (0.0, Vec::new());
    }
    let primary_h = screens.objectAtIndex(0).frame().size.height.max(1.0);
    let mut out = Vec::with_capacity(count);
    for idx in 0..count {
        let scr = screens.objectAtIndex(idx);
        let display_id = screen_display_id(&scr);
        // SAFETY: CoreGraphics `CGDisplayIsBuiltin` 为只读查询接口.
        let is_builtin = display_id != 0 && unsafe { CGDisplayIsBuiltin(display_id) != 0 };
        let safe_area_top_pt = scr.safeAreaInsets().top.max(0.0);
        // MacBook Pro Liquid Retina XDR 内置刘海屏物理圆角与 `safeAreaInsets.top` 同比例随 HiDPI 缩放分辨率变化
        // (14" 默认 safe=32pt -> 22pt; 16" 默认 safe=37pt -> ~25pt; 16" 更多空间 safe=47.5pt -> ~32pt); 外接方屏与老款直角屏为 0
        let physical_corner_radius_pt = if is_builtin && safe_area_top_pt > 0.5 {
            (safe_area_top_pt * 0.68).clamp(22.0, 34.0)
        } else {
            0.0
        };
        out.push(MacDisplayGeometry {
            display_id,
            safe_area_top_pt,
            physical_corner_radius_pt,
        });
    }
    (primary_h, out)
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

/// macOS 原生零拷贝屏幕抓取句柄 (持有 `CGImageRef`, 可直接挂接 `CALayer.contents` 秒级冻结, 亦可单遍直拷 BGRA -> `PixelU32Buffer` ARGB).
pub struct CapturedCgDisplay {
    pub meta: MonitorMeta,
    cg_image: *const c_void,
}

// SAFETY: CoreGraphics `CGImageRef` 为不可变引用计数图像对象, 支持跨线程传递与任意线程释放.
unsafe impl Send for CapturedCgDisplay {}

impl Drop for CapturedCgDisplay {
    fn drop(&mut self) {
        if !self.cg_image.is_null() {
            // SAFETY: `self.cg_image` 为拥有 +1 引用计数的有效 CoreFoundation/CGImage 对象 (`CGImageRelease` 等价于非空 `CFRelease`).
            unsafe { CFRelease(self.cg_image) };
        }
    }
}

fn convert_row_to_argb(src_row: &[u8], dst_row: &mut [u32], is_bgra_le: bool) {
    if is_bgra_le {
        for (dst, px) in dst_row.iter_mut().zip(src_row.as_chunks::<4>().0.iter()) {
            *dst = u32::from_le_bytes(*px) | 0xFF00_0000;
        }
    } else {
        for (dst, px) in dst_row.iter_mut().zip(src_row.as_chunks::<4>().0.iter()) {
            *dst =
                0xFF00_0000 | (u32::from(px[0]) << 16) | (u32::from(px[1]) << 8) | u32::from(px[2]);
        }
    }
}

fn convert_row_to_rgba(src_row: &[u8], dst_row: &mut [u8], is_bgra_le: bool) {
    if is_bgra_le {
        for (dst, px) in dst_row
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(src_row.as_chunks::<4>().0.iter())
        {
            dst[0] = px[2];
            dst[1] = px[1];
            dst[2] = px[0];
            dst[3] = 0xFF;
        }
    } else {
        for (dst, px) in dst_row
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(src_row.as_chunks::<4>().0.iter())
        {
            dst[0] = px[0];
            dst[1] = px[1];
            dst[2] = px[2];
            dst[3] = 0xFF;
        }
    }
}

/// 单行转换 CoreGraphics 32bpp 像素为非预乘 (Straight) RGBA:
/// 当 `is_premultiplied` 为真且 `0 < a < 255` 时精确执行逆预乘 `(c * 255 + a / 2) / a`, 消除透明圆角抗锯齿黑边.
fn convert_row_to_straight_rgba(
    src_row: &[u8],
    dst_row: &mut [u8],
    is_bgra_le: bool,
    is_premultiplied: bool,
    has_alpha: bool,
) {
    for (dst, px) in dst_row
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(src_row.as_chunks::<4>().0.iter())
    {
        let (r, g, b, a) = if is_bgra_le {
            (px[2], px[1], px[0], if has_alpha { px[3] } else { 0xFF })
        } else {
            (px[0], px[1], px[2], if has_alpha { px[3] } else { 0xFF })
        };
        if !is_premultiplied || a == 0xFF {
            dst[0] = r;
            dst[1] = g;
            dst[2] = b;
            dst[3] = a;
        } else if a == 0 {
            dst[0] = 0;
            dst[1] = 0;
            dst[2] = 0;
            dst[3] = 0;
        } else {
            let a16 = u16::from(a);
            let half = a16 / 2;
            dst[0] = ((u16::from(r).saturating_mul(255) + half) / a16).min(255) as u8;
            dst[1] = ((u16::from(g).saturating_mul(255) + half) / a16).min(255) as u8;
            dst[2] = ((u16::from(b).saturating_mul(255) + half) / a16).min(255) as u8;
            dst[3] = a;
        }
    }
}

fn with_cg_image_raw_pixels<T>(
    cg_image: *const c_void,
    f: impl FnOnce(usize, usize, usize, bool, bool, bool, &[u8]) -> T,
) -> Result<T, String> {
    const K_CG_BITMAP_BYTE_ORDER_MASK: u32 = 0x7000;
    const K_CG_BITMAP_BYTE_ORDER_32_LITTLE: u32 = 2 << 12;
    const K_CG_BITMAP_ALPHA_INFO_MASK: u32 = 0x1F;
    const K_CG_IMAGE_ALPHA_PREMULTIPLIED_LAST: u32 = 1;
    const K_CG_IMAGE_ALPHA_PREMULTIPLIED_FIRST: u32 = 2;
    const K_CG_IMAGE_ALPHA_LAST: u32 = 3;
    const K_CG_IMAGE_ALPHA_FIRST: u32 = 4;
    const K_CG_IMAGE_ALPHA_NONE_SKIP_FIRST: u32 = 6;

    if cg_image.is_null() {
        return Err("captured CGImage is null".to_string());
    }
    // SAFETY: `cg_image` 为有效 `CGImageRef`.
    let (w, h, bpr, bpp, bitmap_info, provider) = unsafe {
        (
            CGImageGetWidth(cg_image),
            CGImageGetHeight(cg_image),
            CGImageGetBytesPerRow(cg_image),
            CGImageGetBitsPerPixel(cg_image),
            CGImageGetBitmapInfo(cg_image),
            CGImageGetDataProvider(cg_image),
        )
    };
    if w == 0 || h == 0 || bpp != 32 || provider.is_null() {
        return Err(format!(
            "unsupported CGImage pixel layout ({w}x{h}, {bpp}bpp)"
        ));
    }
    // SAFETY: `provider` 由有效 `CGImage` 借用, `CGDataProviderCopyData` 返回 +1 `CFDataRef`.
    let cf_data = unsafe { CGDataProviderCopyData(provider) };
    if cf_data.is_null() {
        return Err("CGDataProviderCopyData returned null".to_string());
    }
    let _data_guard = CfGuard(cf_data);
    // SAFETY: `cf_data` 为有效 `CFDataRef`.
    let (ptr, len) = unsafe { (CFDataGetBytePtr(cf_data), CFDataGetLength(cf_data)) };
    let len_usize = usize::try_from(len).unwrap_or(0);
    let row_bytes = w.saturating_mul(4);
    if ptr.is_null() || bpr < row_bytes || len_usize < bpr.saturating_mul(h) {
        return Err("CGImage pixel buffer truncated".to_string());
    }
    // SAFETY: 已校验 `ptr` 非空且至少拥有 `bpr * h` 有效只读字节, 生命周期受 `_data_guard` 保护.
    let raw = unsafe { std::slice::from_raw_parts(ptr, len_usize) };

    let byte_order = bitmap_info & K_CG_BITMAP_BYTE_ORDER_MASK;
    let alpha_info = bitmap_info & K_CG_BITMAP_ALPHA_INFO_MASK;
    let is_bgra_le = byte_order == K_CG_BITMAP_BYTE_ORDER_32_LITTLE
        && matches!(
            alpha_info,
            K_CG_IMAGE_ALPHA_PREMULTIPLIED_FIRST
                | K_CG_IMAGE_ALPHA_FIRST
                | K_CG_IMAGE_ALPHA_NONE_SKIP_FIRST
        );
    let is_premultiplied = matches!(
        alpha_info,
        K_CG_IMAGE_ALPHA_PREMULTIPLIED_FIRST | K_CG_IMAGE_ALPHA_PREMULTIPLIED_LAST
    );
    let has_alpha = matches!(
        alpha_info,
        K_CG_IMAGE_ALPHA_PREMULTIPLIED_FIRST
            | K_CG_IMAGE_ALPHA_PREMULTIPLIED_LAST
            | K_CG_IMAGE_ALPHA_FIRST
            | K_CG_IMAGE_ALPHA_LAST
    );
    Ok(f(w, h, bpr, is_bgra_le, is_premultiplied, has_alpha, raw))
}

impl CapturedCgDisplay {
    /// 单遍并行将 `CGImage` 原生 32-bit BGRA 像素直拷为 `PixelU32Buffer` (`0xFF_RR_GG_BB`, macOS 走匿名 `mmap`/`munmap` 零 `xzone` 残留、零单线程冗余 memset).
    pub fn to_argb_u32(&self) -> Result<crate::compositor::PixelU32Buffer, String> {
        with_cg_image_raw_pixels(self.cg_image, |w, h, bpr, is_bgra_le, _, _, raw| {
            let row_bytes = w.saturating_mul(4);
            let mut out = crate::compositor::PixelU32Buffer::zeroed(w.saturating_mul(h));
            out.as_mut_slice()
                .par_chunks_exact_mut(w)
                .enumerate()
                .for_each(|(y, dst_row)| {
                    let src_row = &raw[y * bpr..y * bpr + row_bytes];
                    convert_row_to_argb(src_row, dst_row, is_bgra_le);
                });
            out
        })
    }

    /// 单遍并行将 `CGImage` 像素直转为紧凑 RGBA 字节流 (零中间缓冲, 供冷启动与无头截图复用).
    pub(crate) fn to_rgba_u8(&self) -> Result<Vec<u8>, String> {
        with_cg_image_raw_pixels(self.cg_image, |w, h, bpr, is_bgra_le, _, _, raw| {
            let row_bytes = w.saturating_mul(4);
            let mut rgba = vec![0_u8; row_bytes.saturating_mul(h)];
            rgba.par_chunks_exact_mut(row_bytes)
                .enumerate()
                .for_each(|(y, dst_row)| {
                    let src_row = &raw[y * bpr..y * bpr + row_bytes];
                    convert_row_to_rgba(src_row, dst_row, is_bgra_le);
                });
            rgba
        })
    }
}

/// 通过原生 `ScreenCaptureKit` (`SCContentFilter(desktopIndependentWindow:)`) 单独抓取无桌面壁纸与无外扩阴影的独立透明窗口 Straight RGBA 像素.
#[must_use]
pub fn capture_isolated_window_macos(window_id: u32) -> Option<(u32, u32, Vec<u8>)> {
    if window_id == 0 {
        return None;
    }
    // SAFETY: `snap_sck_capture_window` 返回 retained `CGImageRef` 或 NULL, 由 `CfGuard` 确定性释放.
    let img = unsafe { snap_sck_capture_window(window_id, 2500) };
    if img.is_null() {
        return None;
    }
    let _img_guard = CfGuard(img);

    let (w_usize, h_usize, rgba) = with_cg_image_raw_pixels(
        img,
        |w, h, bpr, is_bgra_le, is_premultiplied, has_alpha, raw| {
            let row_bytes = w.saturating_mul(4);
            let mut out = vec![0_u8; row_bytes.saturating_mul(h)];
            out.par_chunks_exact_mut(row_bytes)
                .enumerate()
                .for_each(|(y, dst_row)| {
                    let src_row = &raw[y * bpr..y * bpr + row_bytes];
                    convert_row_to_straight_rgba(
                        src_row,
                        dst_row,
                        is_bgra_le,
                        is_premultiplied,
                        has_alpha,
                    );
                });
            (w, h, out)
        },
    )
    .ok()?;

    let w = u32::try_from(w_usize).ok()?;
    let h = u32::try_from(h_usize).ok()?;
    if w < 4 || h < 4 {
        return None;
    }
    Some((w, h, rgba))
}

/// 纯 CoreGraphics 枚举当前显示器摘要 (替代 `xcap::Monitor::all`, 采用 `Display #{model}` 保持英文 `--lang en --json` 零 CJK 一致性).
pub fn list_display_summaries_macos() -> Result<Vec<DisplaySummary>, String> {
    let mut display_ids = [0_u32; 16];
    let mut count = 0_u32;
    // SAFETY: `display_ids` 提供 16 个槽位, `count` 接收实际显示器数量.
    let err = unsafe {
        CGGetActiveDisplayList(
            display_ids.len() as u32,
            display_ids.as_mut_ptr(),
            &raw mut count,
        )
    };
    if err != 0 || count == 0 {
        return Err("no active macOS displays detected".to_string());
    }
    // SAFETY: `CGMainDisplayID` 为只读无参查询.
    let main_id = unsafe { CGMainDisplayID() };
    let active_ids = &display_ids[..(count as usize).min(display_ids.len())];
    let mut out = Vec::with_capacity(active_ids.len());
    for &id in active_ids {
        // SAFETY: CoreGraphics 只读显示器属性查询; `CGDisplayCopyDisplayMode` 返回 +1 CF 对象由 `CfGuard` 释放.
        let (bounds, model, scale_factor) = unsafe {
            let b = CGDisplayBounds(id);
            let m = CGDisplayModelNumber(id);
            let mode = CGDisplayCopyDisplayMode(id);
            let scale = if !mode.is_null() {
                let _mode_guard = CfGuard(mode);
                let lw = CGDisplayModeGetWidth(mode);
                let pw = CGDisplayModeGetPixelWidth(mode);
                if lw > 0 {
                    (pw as f64 / lw as f64).max(1.0)
                } else {
                    1.0
                }
            } else {
                1.0
            };
            (b, m, scale)
        };
        out.push(DisplaySummary {
            id,
            name: format!("Display #{model}"),
            width_logical: bounds.size.width.round().max(0.0) as u32,
            height_logical: bounds.size.height.round().max(0.0) as u32,
            scale_factor,
            is_primary: id == main_id,
        });
    }
    Ok(out)
}

/// 通过原生 `ScreenCaptureKit` (`SCScreenshotManager` + `sourceRect`) 仅抓取指定逻辑矩形区域 RGBA 像素
/// (供 `scroll_macos.rs` 9Hz 定时采集, 内存占用下降 ~10–20×, 且通过排除自身 PID 严格排除引导框与 HUD).
/// 写入调用方复用的 `dst` 缓冲区, 避免滚动截长图每 tick 重新分配整帧像素.
#[must_use]
pub fn capture_macos_rect_rgba_into(
    rect: LogicalRect,
    below_window_num: Option<u32>,
    dst: &mut Vec<u8>,
) -> Option<(u32, u32)> {
    if !rect.x.is_finite()
        || !rect.y.is_finite()
        || !rect.w.is_finite()
        || !rect.h.is_finite()
        || rect.w < 1.0
        || rect.h < 1.0
    {
        return None;
    }
    let exclude_pid = if below_window_num.is_some_and(|n| n > 0) {
        i32::try_from(std::process::id()).unwrap_or(0)
    } else {
        0
    };
    // SAFETY: `snap_sck_capture_rect` 返回 retained `CGImageRef` 或 NULL, 由 `CfGuard` 释放.
    let img = unsafe { snap_sck_capture_rect(rect.x, rect.y, rect.w, rect.h, exclude_pid, 2000) };
    if img.is_null() {
        return None;
    }
    let _img_guard = CfGuard(img);

    let (w_usize, h_usize) = with_cg_image_raw_pixels(img, |w, h, bpr, is_bgra_le, _, _, raw| {
        let row_bytes = w.saturating_mul(4);
        let total_bytes = row_bytes.saturating_mul(h);
        if dst.len() != total_bytes {
            dst.resize(total_bytes, 0);
        }
        dst.par_chunks_exact_mut(row_bytes)
            .enumerate()
            .for_each(|(y, dst_row)| {
                let src_row = &raw[y * bpr..y * bpr + row_bytes];
                convert_row_to_rgba(src_row, dst_row, is_bgra_le);
            });
        (w, h)
    })
    .ok()?;

    let w = u32::try_from(w_usize).ok()?;
    let h = u32::try_from(h_usize).ok()?;
    if w == 0 || h == 0 {
        return None;
    }
    Some((w, h))
}

type DisplayGeomKey = (u32, u32, u32);
type CachedMacGeoms = (Vec<DisplayGeomKey>, Vec<MacDisplayGeometry>);
static CACHED_MAC_GEOMS: Mutex<Option<CachedMacGeoms>> = Mutex::new(None);

fn cached_macos_display_geometries(active_ids: &[u32]) -> Vec<MacDisplayGeometry> {
    let key: Vec<(u32, u32, u32)> = active_ids
        .iter()
        .map(|&did| {
            // SAFETY: 只读查询显示器当前逻辑边界宽高, 缩放档位变化时自动失效旧几何缓存.
            let b = unsafe { CGDisplayBounds(did) };
            (
                did,
                b.size.width.round().max(0.0) as u32,
                b.size.height.round().max(0.0) as u32,
            )
        })
        .collect();
    if let Ok(guard) = CACHED_MAC_GEOMS.lock()
        && let Some((ref cached_key, ref geoms)) = *guard
        && *cached_key == key
    {
        return geoms.clone();
    }
    let (_, geoms) = collect_macos_display_geometries();
    if !geoms.is_empty()
        && let Ok(mut guard) = CACHED_MAC_GEOMS.lock()
    {
        *guard = Some((key, geoms.clone()));
    }
    geoms
}

/// 仅通过 CoreGraphics 轻量元数据查询全部活跃显示器拓扑 (不触发任何 `CGWindowListCreateImage` / `replayd` XPC 抓屏,
/// 耗时 `<0.5ms`, 供热待机进程启动时极速预创建隐藏叠加窗并立即绑定 IPC Socket).
#[must_use]
pub fn query_macos_active_display_metas() -> Vec<MonitorMeta> {
    let mut display_ids = [0_u32; 16];
    let mut count = 0_u32;
    // SAFETY: `display_ids` 提供 16 个 `CGDirectDisplayID` 槽位, `count` 接收实际数量.
    let err = unsafe {
        CGGetActiveDisplayList(
            display_ids.len() as u32,
            display_ids.as_mut_ptr(),
            &raw mut count,
        )
    };
    if err != 0 || count == 0 {
        return Vec::new();
    }
    let active_ids = &display_ids[..(count as usize).min(display_ids.len())];
    // SAFETY: `CGMainDisplayID` 为无参数只读查询.
    let main_id = unsafe { CGMainDisplayID() };
    let mac_geoms = cached_macos_display_geometries(active_ids);

    let mut out = Vec::with_capacity(active_ids.len());
    for &id in active_ids {
        // SAFETY: CoreGraphics 只读显示器元数据查询; `CGDisplayCopyDisplayMode` 返回的 mode 由 `CFRelease` 释放.
        let (bounds, is_builtin, width_px, height_px) = unsafe {
            let b = CGDisplayBounds(id);
            let builtin = CGDisplayIsBuiltin(id) != 0;
            let mode = CGDisplayCopyDisplayMode(id);
            let (pw, ph) = if mode.is_null() {
                (
                    b.size.width.round().max(1.0) as u32,
                    b.size.height.round().max(1.0) as u32,
                )
            } else {
                let pw = CGDisplayModeGetPixelWidth(mode);
                let ph = CGDisplayModeGetPixelHeight(mode);
                CFRelease(mode);
                (
                    u32::try_from(pw).unwrap_or(1).max(1),
                    u32::try_from(ph).unwrap_or(1).max(1),
                )
            };
            (b, builtin, pw, ph)
        };
        let width_logical = bounds.size.width.max(1.0);
        let height_logical = bounds.size.height.max(1.0);
        let scale_factor = (f64::from(width_px) / width_logical).max(1.0);
        let geom = mac_geoms.iter().find(|g| g.display_id == id);
        out.push(MonitorMeta {
            display_id: id,
            name: format!("Display #{id}"),
            is_primary: id == main_id,
            is_builtin,
            safe_area_top_pt: geom.map_or(0.0, |g| g.safe_area_top_pt),
            physical_corner_radius_pt: geom.map_or(0.0, |g| g.physical_corner_radius_pt),
            origin_logical: LogicalPt {
                x: bounds.origin.x,
                y: bounds.origin.y,
            },
            width_logical,
            height_logical,
            scale_factor,
            width_px,
            height_px,
        });
    }
    if let Some(pos) = out.iter().position(|m| m.is_primary)
        && pos > 0
    {
        out.swap(0, pos);
    }
    out
}

unsafe extern "C" {
    fn snap_activate_app_modern();
    fn snap_install_global_esc_monitor(
        callback: extern "C" fn(*mut c_void),
        ctx: *mut c_void,
    ) -> *mut c_void;
    fn snap_remove_global_esc_monitor(token: *mut c_void);
    fn snap_sck_capture_displays(
        display_ids: *const u32,
        widths_px: *const i32,
        heights_px: *const i32,
        count: i32,
        exclude_pid: i32,
        timeout_ms: i32,
        out_images: *mut *const c_void,
    ) -> i32;
    fn snap_sck_capture_window(window_id: u32, timeout_ms: i32) -> *const c_void;
    fn snap_sck_capture_rect(
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        exclude_pid: i32,
        timeout_ms: i32,
    ) -> *const c_void;
}

/// 通过现代 macOS 14+ 激活接口激活当前进程 (替代已废弃的 `activateIgnoringOtherApps`).
pub fn activate_current_app_macos() {
    if MainThreadMarker::new().is_some() {
        // SAFETY: 位于主线程, 调用非弃用 Swift 激活桥接.
        unsafe { snap_activate_app_modern() };
    }
}

/// 通过原生 `ScreenCaptureKit` (`SCScreenshotManager.captureImage`) 并行抓取全部活跃显示器 (跳过正常路径的冗余权限预检, 仅在失败时回检权限).
pub fn capture_macos_cg_displays() -> Result<Vec<CapturedCgDisplay>, String> {
    capture_macos_cg_displays_impl(false)
}

/// 通过原生 `ScreenCaptureKit` 排除当前 `snap` 进程覆盖窗, 严格抓取覆盖窗下方的干净桌面像素 (两阶段极速显露专用, 零自捕、零暗幕污染).
pub fn capture_macos_cg_displays_below_window(
    _overlay_window: &Window,
) -> Result<Vec<CapturedCgDisplay>, String> {
    capture_macos_cg_displays_impl(true)
}

fn capture_macos_cg_displays_impl(
    exclude_self_windows: bool,
) -> Result<Vec<CapturedCgDisplay>, String> {
    let metas = query_macos_active_display_metas();
    if metas.is_empty() {
        return Err("no active macOS displays detected".to_string());
    }

    let ids: Vec<u32> = metas.iter().map(|m| m.display_id).collect();
    let widths: Vec<i32> = metas
        .iter()
        .map(|m| i32::try_from(m.width_px).unwrap_or(1).max(1))
        .collect();
    let heights: Vec<i32> = metas
        .iter()
        .map(|m| i32::try_from(m.height_px).unwrap_or(1).max(1))
        .collect();
    let mut out_imgs = vec![std::ptr::null::<c_void>(); metas.len()];
    let exclude_pid = if exclude_self_windows {
        i32::try_from(std::process::id()).unwrap_or(0)
    } else {
        0
    };

    // SAFETY: 全部输入/输出切片等长且有效, `snap_sck_capture_displays` 写入 retained `CGImageRef` 并由 `CapturedCgDisplay` 接管释放.
    let captured_count = unsafe {
        snap_sck_capture_displays(
            ids.as_ptr(),
            widths.as_ptr(),
            heights.as_ptr(),
            i32::try_from(metas.len()).unwrap_or(0),
            exclude_pid,
            3000,
            out_imgs.as_mut_ptr(),
        )
    };

    // 立即把所有非空 retained `CGImageRef` 纳入 RAII 托管, 任何部分失败早退都不会泄漏剩余屏幕的 IOSurface/VRAM
    let mut guarded_imgs: Vec<Option<CfGuard>> = out_imgs
        .into_iter()
        .map(|p| (!p.is_null()).then_some(CfGuard(p)))
        .collect();

    if captured_count <= 0 {
        drop(guarded_imgs);
        if !has_screen_recording_permission() {
            let _ = request_screen_recording_permission();
            return Err("Screen Recording permission is required".to_string());
        }
        return Err("ScreenCaptureKit capture failed for active displays".to_string());
    }

    let mut out = Vec::with_capacity(metas.len());
    for (mut meta, guard_opt) in metas.into_iter().zip(guarded_imgs.iter_mut()) {
        let Some(guard) = guard_opt.take() else {
            drop(out);
            drop(guarded_imgs);
            if !has_screen_recording_permission() {
                let _ = request_screen_recording_permission();
                return Err("Screen Recording permission is required".to_string());
            }
            return Err(format!(
                "ScreenCaptureKit capture failed for display {}",
                meta.display_id
            ));
        };
        let img = guard.0;
        // SAFETY: `img` 非空, 读取真实像素尺寸并校验非零.
        let (w_px, h_px) = unsafe { (CGImageGetWidth(img), CGImageGetHeight(img)) };
        if w_px == 0 || h_px == 0 {
            drop(guard);
            drop(out);
            drop(guarded_imgs);
            return Err(format!(
                "empty CGImage captured for display {}",
                meta.display_id
            ));
        }
        meta.width_px = u32::try_from(w_px).unwrap_or(u32::MAX);
        meta.height_px = u32::try_from(h_px).unwrap_or(u32::MAX);
        meta.scale_factor = (f64::from(meta.width_px) / meta.width_logical.max(1.0)).max(1.0);
        // 移交所有权给 `CapturedCgDisplay` (其 `Drop` 负责 `CFRelease`)
        std::mem::forget(guard);
        out.push(CapturedCgDisplay {
            meta,
            cg_image: img,
        });
    }

    // 确保主显示器始终位于索引 0
    if let Some(pos) = out.iter().position(|d| d.meta.is_primary)
        && pos > 0
    {
        out.swap(0, pos);
    }
    Ok(out)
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
    ns_window: &objc2_app_kit::NSWindow,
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
    ns_window: &objc2_app_kit::NSWindow,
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
    token:
        objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_foundation::NSObjectProtocol>>,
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

/// 生成 Apple macOS 官方规范圆角超椭圆 (Squircle) 渐变 Snap 应用图标 (`NSImage`, 2x Retina 抗锯齿位图表示).
#[must_use]
pub fn build_snap_app_icon_image(
    _mtm: MainThreadMarker,
    size_pt: f64,
) -> Retained<objc2_app_kit::NSImage> {
    use objc2::AnyThread;
    use objc2_app_kit::{
        NSBezierPath, NSBitmapFormat, NSBitmapImageRep, NSColorSpace, NSGradient,
        NSGraphicsContext, NSImage, NSImageRep, NSLineCapStyle, NSLineJoinStyle,
    };

    let s = size_pt.max(16.0);
    let px = (s * 2.0).round() as isize;
    let img = NSImage::initWithSize(NSImage::alloc(), NSSize::new(s, s));
    let srgb_name = NSString::from_str("NSCalibratedRGBColorSpace");
    let Some(raw_rep) = (unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            px,
            px,
            8,
            4,
            true,
            false,
            &srgb_name,
            NSBitmapFormat::empty(),
            px * 4,
            32,
        )
    }) else {
        return img;
    };
    // 显式重标 sRGB 色彩空间, 避免旧版 NSDeviceRGBColorSpace 在 Display P3 广色域屏上偏色
    let rep = raw_rep
        .bitmapImageRepByRetaggingWithColorSpace(&NSColorSpace::sRGBColorSpace())
        .unwrap_or(raw_rep);
    rep.setSize(NSSize::new(s, s));

    let Some(ctx) = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep) else {
        return img;
    };
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&ctx));

    // 7.5% 外留白比例匹配 macOS 原生系统应用图标视觉体量
    let pad = s * 0.072;
    let box_sz = s - pad * 2.0;
    let squircle_r = box_sz * 0.2237;
    let rect = NSRect::new(NSPoint::new(pad, pad), NSSize::new(box_sz, box_sz));
    let bg_path =
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect, squircle_r, squircle_r);

    let top_col = NSColor::colorWithSRGBRed_green_blue_alpha(0.18, 0.58, 1.0, 1.0);
    let bot_col = NSColor::colorWithSRGBRed_green_blue_alpha(0.24, 0.26, 0.88, 1.0);
    if let Some(grad) =
        NSGradient::initWithStartingColor_endingColor(NSGradient::alloc(), &bot_col, &top_col)
    {
        grad.drawInBezierPath_angle(&bg_path, 90.0);
    } else {
        top_col.setFill();
        bg_path.fill();
    }

    // 细腻顶光玻璃内描边
    let rim_inset = (s * 0.01).max(0.6);
    let rim_rect = NSRect::new(
        NSPoint::new(pad + rim_inset, pad + rim_inset),
        NSSize::new(box_sz - rim_inset * 2.0, box_sz - rim_inset * 2.0),
    );
    let rim_path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
        rim_rect,
        (squircle_r - rim_inset).max(1.0),
        (squircle_r - rim_inset).max(1.0),
    );
    rim_path.setLineWidth((s * 0.014).max(0.75));
    NSColor::whiteColor()
        .colorWithAlphaComponent(0.30)
        .setStroke();
    rim_path.stroke();

    // 居中取景框四角 L 形描边
    let cx = s * 0.5;
    let cy = s * 0.5;
    let b = box_sz * 0.275;
    let arm = box_sz * 0.132;
    let brk = NSBezierPath::bezierPath();
    brk.moveToPoint(NSPoint::new(cx - b, cy + b - arm));
    brk.lineToPoint(NSPoint::new(cx - b, cy + b));
    brk.lineToPoint(NSPoint::new(cx - b + arm, cy + b));
    brk.moveToPoint(NSPoint::new(cx + b - arm, cy + b));
    brk.lineToPoint(NSPoint::new(cx + b, cy + b));
    brk.lineToPoint(NSPoint::new(cx + b, cy + b - arm));
    brk.moveToPoint(NSPoint::new(cx - b, cy - b + arm));
    brk.lineToPoint(NSPoint::new(cx - b, cy - b));
    brk.lineToPoint(NSPoint::new(cx - b + arm, cy - b));
    brk.moveToPoint(NSPoint::new(cx + b - arm, cy - b));
    brk.lineToPoint(NSPoint::new(cx + b, cy - b));
    brk.lineToPoint(NSPoint::new(cx + b, cy - b + arm));
    brk.setLineWidth((s * 0.068).max(1.8));
    brk.setLineCapStyle(NSLineCapStyle::Round);
    brk.setLineJoinStyle(NSLineJoinStyle::Round);
    NSColor::whiteColor()
        .colorWithAlphaComponent(0.96)
        .setStroke();
    brk.stroke();

    // 中央高精度光学准星环与发光核点
    let rr = box_sz * 0.118;
    let ring = NSBezierPath::bezierPathWithOvalInRect(NSRect::new(
        NSPoint::new(cx - rr, cy - rr),
        NSSize::new(rr * 2.0, rr * 2.0),
    ));
    ring.setLineWidth((s * 0.044).max(1.2));
    NSColor::colorWithSRGBRed_green_blue_alpha(0.68, 0.93, 1.0, 0.96).setStroke();
    ring.stroke();

    let cr = box_sz * 0.048;
    let core = NSBezierPath::bezierPathWithOvalInRect(NSRect::new(
        NSPoint::new(cx - cr, cy - cr),
        NSSize::new(cr * 2.0, cr * 2.0),
    ));
    NSColor::whiteColor().setFill();
    core.fill();

    NSGraphicsContext::restoreGraphicsState_class();
    let rep_super: &NSImageRep = &rep;
    img.addRepresentation(rep_super);
    img
}

/// Apple `Accelerate/vImage` 3 遍硬件多线程 Box Blur (`vImageBoxConvolve_ARGB8888`, NEON+AMX 加速),
/// 使用独立暂存缓冲确保 `src`/`dest` 零别名与 `kvImageEdgeExtend` 边界延续.
#[must_use]
pub fn box_blur_rgba_in_place(rgba: &mut [u8], width: u32, height: u32, radius: u32) -> bool {
    if width == 0 || height == 0 {
        return false;
    }
    let Some(row_bytes) = (width as usize).checked_mul(4) else {
        return false;
    };
    let Some(expected) = row_bytes.checked_mul(height as usize) else {
        return false;
    };
    if rgba.len() != expected {
        return false;
    }
    if radius == 0 || width < 2 || height < 2 {
        return true;
    }
    let kernel = radius
        .saturating_mul(2)
        .saturating_add(1)
        .min((u32::MAX / 2) | 1)
        | 1;

    let mut scratch = vec![0_u8; expected];
    let buf_a = VImageBuffer {
        data: rgba.as_mut_ptr().cast::<c_void>(),
        height: height as usize,
        width: width as usize,
        row_bytes,
    };
    let buf_b = VImageBuffer {
        data: scratch.as_mut_ptr().cast::<c_void>(),
        height: height as usize,
        width: width as usize,
        row_bytes,
    };

    // SAFETY: `buf_a` / `buf_b` 指向互不重叠的 `expected` 字节有效缓冲, `kvImageGetTempBufferSize` 仅查询所需暂存大小不修改像素.
    let temp_size = unsafe {
        vImageBoxConvolve_ARGB8888(
            &raw const buf_a,
            &raw const buf_b,
            std::ptr::null_mut(),
            0,
            0,
            kernel,
            kernel,
            std::ptr::null(),
            KV_IMAGE_EDGE_EXTEND | KV_IMAGE_GET_TEMP_BUFFER_SIZE,
        )
    };
    if temp_size < 0 {
        return false;
    }
    let mut temp = vec![0_u8; usize::try_from(temp_size).unwrap_or(0)];
    let temp_ptr = if temp.is_empty() {
        std::ptr::null_mut()
    } else {
        temp.as_mut_ptr().cast::<c_void>()
    };

    // 3 遍独立盒式卷积 (a -> b -> a -> b, 再回拷至 a), 零源/目别名且高度逼近高斯模糊
    // SAFETY: `buf_a` / `buf_b` 均具备完整 `height * row_bytes` 读写空间, `temp_ptr` 满足 `vImage` 报告的暂存字节需求.
    let err1 = unsafe {
        vImageBoxConvolve_ARGB8888(
            &raw const buf_a,
            &raw const buf_b,
            temp_ptr,
            0,
            0,
            kernel,
            kernel,
            std::ptr::null(),
            KV_IMAGE_EDGE_EXTEND,
        )
    };
    if err1 != KV_IMAGE_NO_ERROR {
        return false;
    }
    // SAFETY: 同上, 第二遍 `buf_b -> buf_a`.
    let err2 = unsafe {
        vImageBoxConvolve_ARGB8888(
            &raw const buf_b,
            &raw const buf_a,
            temp_ptr,
            0,
            0,
            kernel,
            kernel,
            std::ptr::null(),
            KV_IMAGE_EDGE_EXTEND,
        )
    };
    if err2 != KV_IMAGE_NO_ERROR {
        return false;
    }
    // SAFETY: 同上, 第三遍 `buf_a -> buf_b`.
    let err3 = unsafe {
        vImageBoxConvolve_ARGB8888(
            &raw const buf_a,
            &raw const buf_b,
            temp_ptr,
            0,
            0,
            kernel,
            kernel,
            std::ptr::null(),
            KV_IMAGE_EDGE_EXTEND,
        )
    };
    if err3 != KV_IMAGE_NO_ERROR {
        return false;
    }
    rgba.copy_from_slice(&scratch);
    true
}

/// Apple `Accelerate/vImage` 高质量 Lanczos 硬件加速缩放 (`vImageScale_ARGB8888` + `kvImageHighQualityResampling`),
/// 含透明像素时自动执行预乘/逆预乘 Alpha 保护以消除边缘暗边, 不透明图像零额外遍历.
#[must_use]
pub fn downscale_rgba_accelerated(
    rgba: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
) -> Option<Vec<u8>> {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return None;
    }
    let src_row_bytes = (src_w as usize).checked_mul(4)?;
    let src_expected = src_row_bytes.checked_mul(src_h as usize)?;
    if rgba.len() != src_expected {
        return None;
    }
    let dst_row_bytes = (dst_w as usize).checked_mul(4)?;
    let dst_expected = dst_row_bytes.checked_mul(dst_h as usize)?;

    let has_alpha = rgba.as_chunks::<4>().0.iter().any(|px| px[3] < 255);
    let premul_owned: Option<Vec<u8>> = if has_alpha {
        let mut buf = rgba.to_vec();
        for px in buf.as_chunks_mut::<4>().0 {
            let a = u16::from(px[3]);
            if a == 0 {
                px[0] = 0;
                px[1] = 0;
                px[2] = 0;
            } else if a < 255 {
                px[0] = ((u16::from(px[0]) * a + 127) / 255) as u8;
                px[1] = ((u16::from(px[1]) * a + 127) / 255) as u8;
                px[2] = ((u16::from(px[2]) * a + 127) / 255) as u8;
            }
        }
        Some(buf)
    } else {
        None
    };

    let src_slice: &[u8] = premul_owned.as_deref().unwrap_or(rgba);
    let mut dst = vec![0_u8; dst_expected];

    let src_buf = VImageBuffer {
        data: src_slice.as_ptr().cast::<c_void>().cast_mut(),
        height: src_h as usize,
        width: src_w as usize,
        row_bytes: src_row_bytes,
    };
    let dst_buf = VImageBuffer {
        data: dst.as_mut_ptr().cast::<c_void>(),
        height: dst_h as usize,
        width: dst_w as usize,
        row_bytes: dst_row_bytes,
    };

    // SAFETY: `vImageScale_ARGB8888` 仅只读访问 `src_buf.data`, 写入独立 `dst_buf.data`.
    let temp_size = unsafe {
        vImageScale_ARGB8888(
            &raw const src_buf,
            &raw const dst_buf,
            std::ptr::null_mut(),
            KV_IMAGE_HIGH_QUALITY_RESAMPLING | KV_IMAGE_GET_TEMP_BUFFER_SIZE,
        )
    };
    if temp_size < 0 {
        return None;
    }
    let mut temp = vec![0_u8; usize::try_from(temp_size).unwrap_or(0)];
    let temp_ptr = if temp.is_empty() {
        std::ptr::null_mut()
    } else {
        temp.as_mut_ptr().cast::<c_void>()
    };

    // SAFETY: `src_buf` / `dst_buf` / `temp_ptr` 均有效且尺寸已校验.
    let err = unsafe {
        vImageScale_ARGB8888(
            &raw const src_buf,
            &raw const dst_buf,
            temp_ptr,
            KV_IMAGE_HIGH_QUALITY_RESAMPLING,
        )
    };
    if err != KV_IMAGE_NO_ERROR {
        return None;
    }

    if has_alpha {
        for px in dst.as_chunks_mut::<4>().0 {
            let a = u16::from(px[3]);
            if a == 0 {
                px[0] = 0;
                px[1] = 0;
                px[2] = 0;
            } else if a < 255 {
                px[0] = ((u16::from(px[0]) * 255 + a / 2) / a).min(255) as u8;
                px[1] = ((u16::from(px[1]) * 255 + a / 2) / a).min(255) as u8;
                px[2] = ((u16::from(px[2]) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    Some(dst)
}

/// Apple `ImageIO` (`CGImageDestination`) 原生硬件 SIMD 快速 PNG 编码 (4K 实测 ~73ms, 零拷贝借用输入 RGBA8 缓冲):
/// 纯不透明图自动采用 `kCGImageAlphaNoneSkipLast` 输出紧凑 24-bit RGB PNG, 含透明图采用 `kCGImageAlphaLast` 完整保留 Straight RGBA8.
pub fn encode_fast_png_macos(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    const K_CG_IMAGE_ALPHA_LAST: u32 = 3;
    const K_CG_IMAGE_ALPHA_NONE_SKIP_LAST: u32 = 5;

    if width == 0 || height == 0 {
        return Err("image dimensions must be non-zero".to_string());
    }
    let row_bytes = (width as usize)
        .checked_mul(4)
        .ok_or_else(|| "PNG rowBytes overflow".to_string())?;
    let expected = row_bytes
        .checked_mul(height as usize)
        .ok_or_else(|| "PNG byte size overflow".to_string())?;
    if rgba.len() != expected {
        return Err(format!(
            "RGBA length mismatch: expected {expected}, got {}",
            rgba.len()
        ));
    }

    let has_alpha = rgba.as_chunks::<4>().0.iter().any(|px| px[3] < 255);
    let bitmap_info = if has_alpha {
        K_CG_IMAGE_ALPHA_LAST
    } else {
        K_CG_IMAGE_ALPHA_NONE_SKIP_LAST
    };

    // SAFETY: `rgba` 借用缓冲在整个 `CGImageDestinationFinalize` 期间保持只读存活,
    // 全部 CoreFoundation/CoreGraphics/ImageIO 句柄按创建逆序由 `CfGuard` 确定性释放.
    let cs = unsafe { CGColorSpaceCreateWithName(kCGColorSpaceSRGB) };
    if cs.is_null() {
        return Err("failed to create CGColorSpace".to_string());
    }
    let _cs_guard = CfGuard(cs);

    let out_data = unsafe { CFDataCreateMutable(std::ptr::null(), 0) };
    if out_data.is_null() {
        return Err("CFDataCreateMutable returned null".to_string());
    }
    let _out_guard = CfGuard(out_data.cast_const());

    let provider = unsafe {
        CGDataProviderCreateWithData(
            std::ptr::null(),
            rgba.as_ptr().cast::<c_void>(),
            rgba.len(),
            None,
        )
    };
    if provider.is_null() {
        return Err("CGDataProviderCreateWithData returned null".to_string());
    }
    let _provider_guard = CfGuard(provider);

    let img = unsafe {
        CGImageCreate(
            width as usize,
            height as usize,
            8,
            32,
            row_bytes,
            cs,
            bitmap_info,
            provider,
            std::ptr::null(),
            false,
            0,
        )
        .cast::<c_void>()
    };
    if img.is_null() {
        return Err("CGImageCreate returned null".to_string());
    }
    let _img_guard = CfGuard(img);

    let png_uti = CFString::from_str("public.png");
    let dest = unsafe {
        CGImageDestinationCreateWithData(
            out_data,
            png_uti.as_ref() as *const CFString as *const c_void,
            1,
            std::ptr::null(),
        )
    };
    if dest.is_null() {
        return Err("CGImageDestinationCreateWithData returned null".to_string());
    }
    let _dest_guard = CfGuard(dest);

    unsafe {
        CGImageDestinationAddImage(dest, img, std::ptr::null());
        if !CGImageDestinationFinalize(dest) {
            return Err("CGImageDestinationFinalize failed".to_string());
        }
        let ptr = CFDataGetBytePtr(out_data.cast_const());
        let len = CFDataGetLength(out_data.cast_const());
        let len_usize = usize::try_from(len).unwrap_or(0);
        if ptr.is_null() || len_usize < 8 {
            return Err("ImageIO PNG output empty".to_string());
        }
        Ok(std::slice::from_raw_parts(ptr, len_usize).to_vec())
    }
}

/// 将 Snap 专属 Apple Squircle 矢量应用图标挂载到运行期 Dock / Command+Tab 切换器, 替代默认绿色 `exec` 图标.
pub fn install_macos_app_icon(mtm: MainThreadMarker) {
    use objc2_app_kit::NSImage;
    let icon: Retained<NSImage> = build_snap_app_icon_image(mtm, 512.0);
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: 主线程挂载应用运行时图标 (`NSApplication.setApplicationIconImage:`).
    unsafe {
        app.setApplicationIconImage(Some(&icon));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prune_clipboard_temp_dir_keeps_only_recent_files() {
        let dir =
            std::env::temp_dir().join(format!("snap-clip-prune-{}", crate::overlay::short_id()));
        std::fs::create_dir_all(&dir).expect("create test dir");
        for i in 0..16_u32 {
            let p = dir.join(format!("snap-test-{i:02}.png"));
            std::fs::write(&p, [0x89, b'P', b'N', b'G']).expect("write stub png");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        prune_clipboard_temp_dir(&dir, MAX_CLIPBOARD_TEMP_FILES);
        let remaining: Vec<_> = std::fs::read_dir(&dir)
            .expect("read test dir")
            .filter_map(Result::ok)
            .collect();
        assert_eq!(remaining.len(), MAX_CLIPBOARD_TEMP_FILES);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn proc_bsd_info_matches_macos_kernel_abi_size() {
        assert_eq!(std::mem::size_of::<ProcBsdInfo>(), 136);
        let pid = unsafe { libc::getpid() };
        assert!(pid_executable_path(pid).is_some());
        assert!(pid_parent_and_pgid(pid).is_some());
    }

    #[test]
    fn bgra_row_converters_pack_argb_and_rgba_accurately() {
        // Little-endian BGRA pixels: (R=0x11, G=0x22, B=0x33, A=0x80) and (R=0xAA, G=0xBB, B=0xCC, A=0x00)
        let bgra = [0x33, 0x22, 0x11, 0x80, 0xCC, 0xBB, 0xAA, 0x00];
        let mut argb = [0_u32; 2];
        convert_row_to_argb(&bgra, &mut argb, true);
        assert_eq!(argb, [0xFF11_2233, 0xFFAA_BBCC]);

        let mut rgba = [0_u8; 8];
        convert_row_to_rgba(&bgra, &mut rgba, true);
        assert_eq!(rgba, [0x11, 0x22, 0x33, 0xFF, 0xAA, 0xBB, 0xCC, 0xFF]);
    }

    #[test]
    fn straight_rgba_unpremultiplies_alpha_and_preserves_opaque_and_transparent() {
        // BGRA premultiplied pixels:
        // 1) a=0 (fully transparent -> [0,0,0,0])
        // 2) a=128 (~50% alpha, premultiplied R=64, G=32, B=16 -> unpremultiplied ~128, 64, 32)
        // 3) a=255 (opaque fast-path -> exact R=0xAB, G=0xCD, B=0xEF, A=255)
        let src = [
            0x99, 0x88, 0x77, 0x00, // transparent
            16, 32, 64, 128, // semi-transparent premultiplied
            0xEF, 0xCD, 0xAB, 0xFF, // opaque
        ];
        let mut dst = [0_u8; 12];
        convert_row_to_straight_rgba(&src, &mut dst, true, true, true);
        assert_eq!(&dst[0..4], &[0, 0, 0, 0]);
        assert_eq!(dst[7], 128);
        assert!((i32::from(dst[4]) - 128).abs() <= 1);
        assert!((i32::from(dst[5]) - 64).abs() <= 1);
        assert!((i32::from(dst[6]) - 32).abs() <= 1);
        assert_eq!(&dst[8..12], &[0xAB, 0xCD, 0xEF, 0xFF]);
    }

    #[test]
    fn ignored_macos_bundle_ids_catch_localized_system_helpers_and_keep_user_apps() {
        assert!(is_ignored_macos_bundle_id("com.apple.dock"));
        assert!(is_ignored_macos_bundle_id("com.apple.notificationcenterui"));
        assert!(is_ignored_macos_bundle_id("com.apple.controlcenter"));
        assert!(is_ignored_macos_bundle_id("com.apple.universalcontrol"));
        assert!(is_ignored_macos_bundle_id(
            "com.apple.TextInputUI.xpc.CursorUIViewService"
        ));
        assert!(is_ignored_macos_bundle_id("com.apple.inputmethod.SCIM"));
        assert!(!is_ignored_macos_bundle_id("com.apple.finder"));
        assert!(!is_ignored_macos_bundle_id("com.google.Chrome"));
        assert!(!is_ignored_macos_bundle_id("com.tencent.xinWeChat"));
    }

    #[test]
    fn sanitize_ax_element_rect_clips_and_rejects_cross_window_overflow() {
        let win = LogicalRect {
            x: 802.0,
            y: 440.0,
            w: 460.0,
            h: 520.0,
        };
        let pt = LogicalPt { x: 871.0, y: 492.0 };
        // Cross-window AX hit (reproduced on Setapp multi-window): owner AXWindow differs -> rejected
        let other_win = LogicalRect {
            x: 0.0,
            y: 54.0,
            w: 2064.0,
            h: 1293.0,
        };
        let cross_el = LogicalRect {
            x: 608.0,
            y: 260.5,
            w: 328.0,
            h: 249.0,
        };
        assert_eq!(
            sanitize_ax_element_rect(cross_el, pt, win, Some(other_win)),
            None
        );
        // Same element even without AXWindow attr has <25% overlap with `win` -> rejected
        assert_eq!(sanitize_ax_element_rect(cross_el, pt, win, None), None);

        // Element not containing cursor point -> rejected
        let miss_el = LogicalRect {
            x: 900.0,
            y: 600.0,
            w: 100.0,
            h: 40.0,
        };
        assert_eq!(sanitize_ax_element_rect(miss_el, pt, win, Some(win)), None);

        // Slightly overflowing scrollable child inside the same window -> cleanly clipped to `win`
        let overflow_el = LogicalRect {
            x: 810.0,
            y: 480.0,
            w: 440.0,
            h: 600.0,
        };
        let clipped = sanitize_ax_element_rect(overflow_el, pt, win, Some(win))
            .expect("valid same-window child clipped to window bounds");
        assert_eq!(
            clipped,
            LogicalRect {
                x: 810.0,
                y: 480.0,
                w: 440.0,
                h: 480.0,
            }
        );
    }

    #[test]
    fn list_display_summaries_macos_returns_valid_ascii_display_metadata() {
        let displays = list_display_summaries_macos().expect("active macOS display list");
        assert!(!displays.is_empty());
        assert!(displays.iter().any(|d| d.is_primary));
        for d in &displays {
            assert!(
                d.name.is_ascii() && d.name.starts_with("Display #"),
                "expected English ASCII display label, got {}",
                d.name
            );
            assert!(d.width_logical > 0 && d.height_logical > 0);
            assert!(d.scale_factor >= 1.0);
        }
    }

    #[test]
    fn macos_window_corner_radius_matches_os_generation() {
        let r = macos_window_corner_radius_pt();
        assert!(r == 10.0 || r == 19.0);
    }

    #[test]
    fn vimage_box_blur_matches_cpu_reference_and_rejects_invalid_buffers() {
        assert!(!box_blur_rgba_in_place(&mut [], 0, 10, 3));
        assert!(!box_blur_rgba_in_place(&mut [0_u8; 12], 2, 2, 3));

        let (w, h, r) = (48_u32, 36_u32, 3_u32);
        let mut src = vec![0_u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                let bright = (12..36).contains(&x) && (8..28).contains(&y);
                src[idx] = if bright { 220 } else { 20 };
                src[idx + 1] = if bright { 160 } else { 40 };
                src[idx + 2] = if bright { 90 } else { 200 };
                src[idx + 3] = 255;
            }
        }

        let mut vimg_out = src.clone();
        assert!(box_blur_rgba_in_place(&mut vimg_out, w, h, r));

        // 3-pass separable CPU box blur reference with edge-extend
        let mut cpu = src;
        let mut tmp = vec![0_u8; cpu.len()];
        let ri = r as i32;
        let wi = w as i32;
        let hi = h as i32;
        let denom = (2 * ri + 1) as u32;
        for _ in 0..3 {
            for y in 0..hi {
                for x in 0..wi {
                    let mut sum = [0_u32; 4];
                    for dx in -ri..=ri {
                        let sx = (x + dx).clamp(0, wi - 1) as usize;
                        let i = ((y as usize) * (w as usize) + sx) * 4;
                        for c in 0..4 {
                            sum[c] += u32::from(cpu[i + c]);
                        }
                    }
                    let dst = ((y as usize) * (w as usize) + (x as usize)) * 4;
                    for c in 0..4 {
                        tmp[dst + c] = ((sum[c] + denom / 2) / denom) as u8;
                    }
                }
            }
            for y in 0..hi {
                for x in 0..wi {
                    let mut sum = [0_u32; 4];
                    for dy in -ri..=ri {
                        let sy = (y + dy).clamp(0, hi - 1) as usize;
                        let i = (sy * (w as usize) + (x as usize)) * 4;
                        for c in 0..4 {
                            sum[c] += u32::from(tmp[i + c]);
                        }
                    }
                    let dst = ((y as usize) * (w as usize) + (x as usize)) * 4;
                    for c in 0..4 {
                        cpu[dst + c] = ((sum[c] + denom / 2) / denom) as u8;
                    }
                }
            }
        }

        let max_diff = vimg_out
            .iter()
            .zip(cpu.iter())
            .map(|(&a, &b)| a.abs_diff(b))
            .max()
            .unwrap_or(0);
        assert!(
            max_diff <= 2,
            "vImage 3-pass box blur drifted from CPU reference by {max_diff}"
        );
    }

    #[test]
    fn vimage_downscale_handles_opaque_transparent_and_odd_dimensions() {
        assert!(downscale_rgba_accelerated(&[], 0, 10, 5, 5).is_none());
        assert!(downscale_rgba_accelerated(&[0_u8; 8], 4, 4, 2, 2).is_none());

        // 1) Transparent cutout: corners remain [0, 0, 0, 0], center stays bright opaque
        let (w, h) = (121_u32, 83_u32);
        let mut rgba = vec![0_u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                if (24..96).contains(&x) && (16..66).contains(&y) {
                    rgba[idx] = 240;
                    rgba[idx + 1] = 244;
                    rgba[idx + 2] = 250;
                    rgba[idx + 3] = 255;
                }
            }
        }
        let scaled = downscale_rgba_accelerated(&rgba, w, h, 61, 42).expect("vImage scale odd");
        assert_eq!(scaled.len(), 61 * 42 * 4);
        assert_eq!(&scaled[0..4], &[0, 0, 0, 0]);
        let mid = ((21 * 61 + 30) * 4) as usize;
        assert_eq!(scaled[mid + 3], 255);
        assert!(scaled[mid] >= 235);

        // 2) Opaque fast path (skips premul/unpremul)
        let opaque = vec![180_u8; 64 * 48 * 4]
            .into_iter()
            .enumerate()
            .map(|(i, v)| if i % 4 == 3 { 255 } else { v })
            .collect::<Vec<_>>();
        let out_opaque = downscale_rgba_accelerated(&opaque, 64, 48, 32, 24).expect("opaque scale");
        assert_eq!(out_opaque.len(), 32 * 24 * 4);
        assert_eq!(&out_opaque[0..4], &[180, 180, 180, 255]);
    }

    #[test]
    fn imageio_fast_png_roundtrips_opaque_and_transparent_rgba_bit_exact() {
        let (w, h) = (32_u32, 24_u32);
        // 1) Opaque image (24-bit RGB PNG fast path)
        let mut opaque = vec![0_u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                opaque[i] = (x * 7) as u8;
                opaque[i + 1] = (y * 9) as u8;
                opaque[i + 2] = ((x + y) * 3) as u8;
                opaque[i + 3] = 255;
            }
        }
        let png_opaque = encode_fast_png_macos(w, h, &opaque).expect("ImageIO opaque PNG");
        assert!(png_opaque.starts_with(b"\x89PNG\r\n\x1a\n"));
        let dec_opaque = image::load_from_memory(&png_opaque)
            .expect("decode opaque PNG")
            .to_rgba8();
        assert_eq!((dec_opaque.width(), dec_opaque.height()), (w, h));
        assert_eq!(dec_opaque.as_raw().as_slice(), opaque.as_slice());

        // 2) Semi-transparent + fully transparent image (32-bit Straight RGBA PNG)
        let mut alpha_img = opaque;
        for (idx, px) in alpha_img.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            match idx % 4 {
                0 => {
                    px[0] = 0;
                    px[1] = 0;
                    px[2] = 0;
                    px[3] = 0;
                }
                1 => {
                    px[0] = 200;
                    px[1] = 100;
                    px[2] = 50;
                    px[3] = 128;
                }
                2 => {
                    px[0] = 40;
                    px[1] = 180;
                    px[2] = 240;
                    px[3] = 64;
                }
                _ => {
                    px[3] = 255;
                }
            }
        }
        let png_alpha = encode_fast_png_macos(w, h, &alpha_img).expect("ImageIO alpha PNG");
        let dec_alpha = image::load_from_memory(&png_alpha)
            .expect("decode alpha PNG")
            .to_rgba8();
        assert_eq!((dec_alpha.width(), dec_alpha.height()), (w, h));
        assert_eq!(dec_alpha.as_raw().as_slice(), alpha_img.as_slice());
    }
}
