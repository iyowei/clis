use std::ffi::c_void;

use objc2_core_foundation::CFString;

use super::tcc::has_accessibility_permission;
use super::{CFGetTypeID, CFStringGetTypeID, CfGuard};
use crate::coords::{LogicalPt, LogicalRect};

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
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
pub(super) fn sanitize_ax_element_rect(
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
