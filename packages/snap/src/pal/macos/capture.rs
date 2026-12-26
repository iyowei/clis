use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Mutex;

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, msg_send};
use objc2_app_kit::{NSEvent, NSRunningApplication, NSScreen};
use objc2_core_foundation::{CFDictionary, CFNumber, CFNumberType, CFString, CGRect};
use objc2_core_graphics::{
    CGRectMakeWithDictionaryRepresentation, CGWindowListCopyWindowInfo, CGWindowListOption,
};
use objc2_foundation::NSString;
use rayon::prelude::*;
use winit::window::Window;

use super::tcc::{has_screen_recording_permission, request_screen_recording_permission};
use super::{
    CFDataGetBytePtr, CFDataGetLength, CFGetTypeID, CFRelease, CFStringGetTypeID, CfGuard,
};
use crate::coords::{LogicalPt, LogicalRect, MonitorMeta, WindowInfo};
use crate::pal::{DisplaySummary, is_ignored_system_app};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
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
    fn CGImageGetWidth(image: *const c_void) -> usize;
    fn CGImageGetHeight(image: *const c_void) -> usize;
    fn CGImageGetBytesPerRow(image: *const c_void) -> usize;
    fn CGImageGetBitsPerPixel(image: *const c_void) -> usize;
    fn CGImageGetBitmapInfo(image: *const c_void) -> u32;
    fn CGImageGetDataProvider(image: *const c_void) -> *const c_void;
    fn CGDataProviderCopyData(provider: *const c_void) -> *const c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFNumberGetTypeID() -> usize;
    fn CFDictionaryGetTypeID() -> usize;
}

unsafe extern "C" {
    fn snap_sck_warmup(display_id: u32, exclude_pid: i32);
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
        out_crop_x: *mut i32,
        out_crop_y: *mut i32,
        out_crop_w: *mut i32,
        out_crop_h: *mut i32,
    ) -> *const c_void;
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
pub(super) fn is_ignored_macos_bundle_id(bundle_id: &str) -> bool {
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

/// macOS 显示器原生刘海安全区与内置面板物理圆角描述 (必须在主线程采集 `NSScreen` 属性).
#[derive(Debug, Clone)]
struct MacDisplayGeometry {
    pub display_id: u32,
    pub safe_area_top_pt: f64,
    pub physical_corner_radius_pt: f64,
}

pub(super) fn screen_display_id(screen: &NSScreen) -> u32 {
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
fn collect_macos_display_geometries() -> (f64, Vec<MacDisplayGeometry>) {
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

/// macOS 原生零拷贝屏幕抓取句柄 (持有 `CGImageRef`, 可直接挂接 `CALayer.contents` 秒级冻结, 亦可单遍直拷 BGRA -> `PixelU32Buffer` ARGB).
pub struct CapturedCgDisplay {
    pub meta: MonitorMeta,
    pub(super) cg_image: *const c_void,
}

// SAFETY: CoreGraphics `CGImageRef` 为不可变引用计数图像对象, 支持跨线程传递、只读并发读取像素与任意线程释放.
unsafe impl Send for CapturedCgDisplay {}
unsafe impl Sync for CapturedCgDisplay {}

impl Drop for CapturedCgDisplay {
    fn drop(&mut self) {
        if !self.cg_image.is_null() {
            // SAFETY: `self.cg_image` 为拥有 +1 引用计数的有效 CoreFoundation/CGImage 对象 (`CGImageRelease` 等价于非空 `CFRelease`).
            unsafe { CFRelease(self.cg_image) };
        }
    }
}

pub(super) fn convert_row_to_argb(src_row: &[u8], dst_row: &mut [u32], is_bgra_le: bool) {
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

pub(super) fn convert_row_to_rgba(src_row: &[u8], dst_row: &mut [u8], is_bgra_le: bool) {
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
pub(super) fn convert_row_to_straight_rgba(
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

    /// 查询底层 `CGImage` 实际像素宽高 (不拷贝像素缓冲).
    pub(crate) fn cg_pixel_dims(&self) -> Option<(u32, u32)> {
        if self.cg_image.is_null() {
            return None;
        }
        // SAFETY: `self.cg_image` 为有效 `CGImageRef`.
        let (w, h, bpp) = unsafe {
            (
                CGImageGetWidth(self.cg_image),
                CGImageGetHeight(self.cg_image),
                CGImageGetBitsPerPixel(self.cg_image),
            )
        };
        if bpp != 32 || w == 0 || h == 0 {
            return None;
        }
        Some((u32::try_from(w).ok()?, u32::try_from(h).ok()?))
    }

    /// 分块流式将 `CGImage` 转为紧凑 RGBA 并直接写入 `writer` (使用 <=256KB 小块缓冲, 零 4K `Malloc Large` 堆滞留).
    pub(crate) fn write_rgba_u8_to(&self, writer: &mut impl std::io::Write) -> Result<(), String> {
        with_cg_image_raw_pixels(self.cg_image, |w, h, bpr, is_bgra_le, _, _, raw| {
            let row_bytes = w.saturating_mul(4);
            let rows_per_chunk = (256 * 1024 / row_bytes.max(1)).clamp(1, 64);
            let mut chunk = vec![0_u8; row_bytes.saturating_mul(rows_per_chunk)];
            let mut y = 0;
            while y < h {
                let n_rows = (h - y).min(rows_per_chunk);
                let out = &mut chunk[..n_rows * row_bytes];
                for r in 0..n_rows {
                    let src_row = &raw[(y + r) * bpr..(y + r) * bpr + row_bytes];
                    let dst_row = &mut out[r * row_bytes..(r + 1) * row_bytes];
                    convert_row_to_rgba(src_row, dst_row, is_bgra_le);
                }
                writer
                    .write_all(out)
                    .map_err(|e| format!("failed to stream rgba chunk: {e}"))?;
                y += n_rows;
            }
            Ok(())
        })?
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

/// 裁掉 `capture_isolated_window` 偶发返回的整行/整列全透明 (`alpha == 0`) 异常留白边
/// (保留所有圆角透明角标与抗锯齿边缘像素, 仅剔除整边完全透明的空带).
pub(super) fn trim_fully_transparent_margins(
    w: u32,
    h: u32,
    rgba: Vec<u8>,
) -> Option<(u32, u32, Vec<u8>)> {
    let wu = w as usize;
    let hu = h as usize;
    if wu < 4 || hu < 4 || rgba.len() != wu.saturating_mul(hu).saturating_mul(4) {
        return None;
    }
    let row_has_opaque = |y: usize| -> bool {
        let base = y * wu * 4;
        rgba[base..base + wu * 4]
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[3] > 0)
    };
    let col_has_opaque = |x: usize, y0: usize, y1: usize| -> bool {
        (y0..=y1).any(|y| rgba[(y * wu + x) * 4 + 3] > 0)
    };

    let y0 = (0..hu).find(|&y| row_has_opaque(y))?;
    let y1 = (y0..hu).rfind(|&y| row_has_opaque(y)).unwrap_or(y0);
    let x0 = (0..wu).find(|&x| col_has_opaque(x, y0, y1))?;
    let x1 = (x0..wu).rfind(|&x| col_has_opaque(x, y0, y1)).unwrap_or(x0);

    let nw = x1 - x0 + 1;
    let nh = y1 - y0 + 1;
    if nw < 4 || nh < 4 {
        return None;
    }
    if x0 == 0 && y0 == 0 && nw == wu && nh == hu {
        return Some((w, h, rgba));
    }

    let mut out = vec![0_u8; nw * nh * 4];
    let src_stride = wu * 4;
    let dst_stride = nw * 4;
    for row in 0..nh {
        let src_start = (y0 + row) * src_stride + x0 * 4;
        let dst_start = row * dst_stride;
        out[dst_start..dst_start + dst_stride]
            .copy_from_slice(&rgba[src_start..src_start + dst_stride]);
    }
    Some((u32::try_from(nw).ok()?, u32::try_from(nh).ok()?, out))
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
    trim_fully_transparent_margins(w, h, rgba)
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
/// (优先委托运行中的 `snap _warm` 代理执行以规避 macOS `replayd` 同 inode 多进程冲突; 写入调用方复用的 `dst` 缓冲区).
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
    match crate::warm::try_capture_rect_via_warm(rect, exclude_pid, dst) {
        crate::warm::WarmRectProxyResult::Captured(dims) => Some(dims),
        crate::warm::WarmRectProxyResult::Failed => None,
        crate::warm::WarmRectProxyResult::FallbackLocal => {
            capture_macos_rect_rgba_local_into(rect, exclude_pid, dst)
        }
    }
}

/// 直接在当前进程内调用 `ScreenCaptureKit` (`snap_sck_capture_rect`) 抓取指定逻辑矩形区域 RGBA 像素.
/// 供 `snap _warm` IPC 代理线程与无热待机进程回退路径共享.
#[must_use]
pub fn capture_macos_rect_rgba_local_into(
    rect: LogicalRect,
    exclude_pid: i32,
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
    let mut raw_crop_x = 0_i32;
    let mut raw_crop_y = 0_i32;
    let mut raw_crop_w = 0_i32;
    let mut raw_crop_h = 0_i32;
    // SAFETY: `snap_sck_capture_rect` 返回 retained `CGImageRef` 或 NULL, 并写入精确像素裁剪子矩形, 由 `CfGuard` 释放.
    let img = unsafe {
        snap_sck_capture_rect(
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            exclude_pid,
            2000,
            &raw mut raw_crop_x,
            &raw mut raw_crop_y,
            &raw mut raw_crop_w,
            &raw mut raw_crop_h,
        )
    };
    if img.is_null() {
        return None;
    }
    let _img_guard = CfGuard(img);

    let (w_usize, h_usize) = with_cg_image_raw_pixels(img, |w, h, bpr, is_bgra_le, _, _, raw| {
        let cx = usize::try_from(raw_crop_x)
            .unwrap_or(0)
            .min(w.saturating_sub(1));
        let cy = usize::try_from(raw_crop_y)
            .unwrap_or(0)
            .min(h.saturating_sub(1));
        let cw = if raw_crop_w > 0 {
            usize::try_from(raw_crop_w)
                .unwrap_or(w)
                .min(w.saturating_sub(cx))
        } else {
            w.saturating_sub(cx)
        };
        let ch = if raw_crop_h > 0 {
            usize::try_from(raw_crop_h)
                .unwrap_or(h)
                .min(h.saturating_sub(cy))
        } else {
            h.saturating_sub(cy)
        };
        let row_bytes = cw.saturating_mul(4);
        let src_x_off = cx.saturating_mul(4);
        let total_bytes = row_bytes.saturating_mul(ch);
        if dst.len() != total_bytes {
            dst.resize(total_bytes, 0);
        }
        dst.par_chunks_exact_mut(row_bytes)
            .enumerate()
            .for_each(|(y, dst_row)| {
                let src_off = (cy + y) * bpr + src_x_off;
                let src_row = &raw[src_off..src_off + row_bytes];
                convert_row_to_rgba(src_row, dst_row, is_bgra_le);
            });
        (cw, ch)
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

/// 预热 ScreenCaptureKit 与 `SCShareableContent` 缓存 (仅在热待机后台已确认录屏权限后调用).
pub fn warmup_macos_sck_capture(display_id: Option<u32>) {
    let did = display_id.unwrap_or(0);
    let self_pid = i32::try_from(std::process::id()).unwrap_or(0);
    // SAFETY: 纯标量参数传入 Swift C-ABI, 内部已对所有 ScreenCaptureKit 对象做局部生命周期释放.
    unsafe {
        snap_sck_warmup(did, self_pid);
    }
}

/// 通过原生 `ScreenCaptureKit` (`SCScreenshotManager.captureImage`) 并行抓取全部活跃显示器 (跳过正常路径的冗余权限预检, 仅在失败时回检权限).
pub fn capture_macos_cg_displays() -> Result<Vec<CapturedCgDisplay>, String> {
    capture_macos_cg_displays_impl(false)
}

/// 通过原生 `ScreenCaptureKit` 排除当前进程自身窗口 (复用热待机缓存的 `SCContentFilter`), 供 IPC 代理抓屏使用.
pub fn capture_macos_cg_displays_excluding_self() -> Result<Vec<CapturedCgDisplay>, String> {
    capture_macos_cg_displays_impl(true)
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
