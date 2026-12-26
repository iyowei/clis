use std::ffi::c_void;
use std::time::{Duration, Instant};

use objc2_core_foundation::{CFArray, CFString};

use super::tcc::has_accessibility_permission;
use super::{CFGetTypeID, CFStringGetTypeID, CfGuard};
use crate::coords::{LogicalPt, LogicalRect};

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateApplication(pid: i32) -> *const c_void;
    fn AXUIElementSetMessagingTimeout(element: *const c_void, timeout_in_seconds: f32) -> i32;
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
    fn CFArrayGetTypeID() -> usize;
    fn CFRetain(cf: *const c_void) -> *const c_void;
}

const AX_MESSAGING_TIMEOUT_SEC: f32 = 0.08;
const AX_DRILL_MAX_DEPTH: usize = 10;
const AX_DRILL_MAX_NODES: usize = 160;
const AX_DRILL_BUDGET: Duration = Duration::from_millis(20);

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

fn read_ax_role(elem_raw: *const c_void) -> Option<String> {
    if elem_raw.is_null() {
        return None;
    }
    let attr_role = CFString::from_str("AXRole");
    let mut role_val: *const c_void = std::ptr::null();
    // SAFETY: 读取 `AXRole` 并校验 CFString 类型 ID 后转为 Rust String.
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
    if !ok_role {
        return None;
    }
    // SAFETY: 上行已验证 `role_val` 非空且 CFTypeID 等于 `CFStringGetTypeID`.
    Some(unsafe { (*(role_val as *const CFString)).to_string() })
}

fn read_ax_owner_window_rect(
    elem_raw: *const c_void,
    raw_role: Option<&str>,
    raw_rect: LogicalRect,
) -> Option<LogicalRect> {
    if raw_role == Some("AXWindow") {
        return Some(raw_rect);
    }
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
}

fn copy_ax_element_children(elem_raw: *const c_void, attr_name: &str) -> Vec<CfGuard> {
    if elem_raw.is_null() {
        return Vec::new();
    }
    let attr = CFString::from_str(attr_name);
    let mut val: *const c_void = std::ptr::null();
    // SAFETY: 查询 `AXVisibleChildren` / `AXChildren` / `AXWindows` 并核验 CFArray 类型.
    let ok = unsafe {
        AXUIElementCopyAttributeValue(
            elem_raw,
            attr.as_ref() as *const CFString as *const c_void,
            &mut val,
        ) == 0
            && !val.is_null()
    };
    let _guard = CfGuard(val);
    if !ok {
        return Vec::new();
    }
    // SAFETY: `val` 为非空 CFType 引用, 与 `CFArrayGetTypeID()` 比较判断是否为数组.
    let is_array = unsafe { CFGetTypeID(val) == CFArrayGetTypeID() };
    if !is_array {
        return Vec::new();
    }
    // SAFETY: 上行已验证 `val` 类型为 `CFArray` 且由 `_guard` 持有有效引用.
    let arr: &CFArray = unsafe { &*val.cast::<CFArray>() };
    let count = arr.count().clamp(0, 128);
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count {
        // SAFETY: 索引 `i` 在 `[0, count)` 内, 且逐项 `CFRetain` 交由 `CfGuard` 管理所有权.
        let item = unsafe { arr.value_at_index(i) };
        if !item.is_null() {
            let retained = unsafe { CFRetain(item) };
            if !retained.is_null() {
                out.push(CfGuard(retained));
            }
        }
    }
    out
}

fn is_coarse_ax_container_role(raw_role: Option<&str>) -> bool {
    matches!(
        raw_role,
        Some(
            "AXWindow"
                | "AXApplication"
                | "AXGroup"
                | "AXScrollArea"
                | "AXSplitGroup"
                | "AXWebArea"
                | "AXLayoutArea"
                | "AXTabGroup"
                | "AXUnknown"
        )
    )
}

/// 比较两个合法候选元素矩形, 决定是否用 `candidate` 替代 `current`:
/// 优先面积明显更小的控件 (若面积相近 `< 5%`, 则优先具体非容器角色).
pub(super) fn should_replace_ax_candidate(
    current: (LogicalRect, bool),
    candidate: (LogicalRect, bool),
) -> bool {
    let cur_area = current.0.w * current.0.h;
    let cand_area = candidate.0.w * candidate.0.h;
    if cand_area < cur_area * 0.96 {
        return true;
    }
    if (cand_area - cur_area).abs() <= cur_area * 0.05 && current.1 && !candidate.1 {
        return true;
    }
    false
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

fn clean_role_name(raw: Option<&str>) -> Option<String> {
    let raw = raw?;
    let clean = raw.strip_prefix("AX").unwrap_or(raw).trim();
    (!clean.is_empty()).then(|| clean.to_string())
}

fn drill_down_ax_element(
    root: *const c_void,
    pt: LogicalPt,
    clip_to_window: LogicalRect,
    started: Instant,
    visited: &mut usize,
    best: &mut Option<(LogicalRect, Option<String>, bool)>,
) {
    struct Frame {
        elem: CfGuard,
        depth: usize,
    }
    // SAFETY: 仅把子节点引用入栈; 根节点单独在调用前遍历子元素, 避免双释放.
    let mut stack: Vec<Frame> = Vec::new();
    let push_children = |parent: *const c_void, next_depth: usize, stack: &mut Vec<Frame>| {
        if next_depth > AX_DRILL_MAX_DEPTH {
            return;
        }
        let mut children = copy_ax_element_children(parent, "AXVisibleChildren");
        if children.is_empty() {
            children = copy_ax_element_children(parent, "AXChildren");
        }
        for child in children.into_iter().rev() {
            stack.push(Frame {
                elem: child,
                depth: next_depth,
            });
        }
    };
    push_children(root, 1, &mut stack);

    while let Some(frame) = stack.pop() {
        if *visited >= AX_DRILL_MAX_NODES || started.elapsed() >= AX_DRILL_BUDGET {
            break;
        }
        *visited += 1;

        let Some(raw_rect) = read_ax_element_rect(frame.elem.0) else {
            continue;
        };
        // 严格剪枝: 不含鼠标点的子容器直接跳过整棵子树 (留 1pt 浮点容差)
        if pt.x < raw_rect.x - 1.0
            || pt.x > raw_rect.x + raw_rect.w + 1.0
            || pt.y < raw_rect.y - 1.0
            || pt.y > raw_rect.y + raw_rect.h + 1.0
        {
            continue;
        }

        let raw_role = read_ax_role(frame.elem.0);
        let is_coarse = is_coarse_ax_container_role(raw_role.as_deref());
        if let Some(clipped) = sanitize_ax_element_rect(raw_rect, pt, clip_to_window, None) {
            let replace = match best.as_ref() {
                None => true,
                Some((cur_rect, _, cur_coarse)) => {
                    should_replace_ax_candidate((*cur_rect, *cur_coarse), (clipped, is_coarse))
                }
            };
            if replace {
                *best = Some((clipped, clean_role_name(raw_role.as_deref()), is_coarse));
            }
        }
        if frame.depth < AX_DRILL_MAX_DEPTH {
            push_children(frame.elem.0, frame.depth + 1, &mut stack);
        }
    }
}

fn find_matching_ax_window(app_raw: *const c_void, clip_to_window: LogicalRect) -> Option<CfGuard> {
    let windows = copy_ax_element_children(app_raw, "AXWindows");
    let mut best: Option<(f64, CfGuard)> = None;
    for win in windows {
        let Some(r) = read_ax_element_rect(win.0) else {
            continue;
        };
        let err = (r.x - clip_to_window.x).abs()
            + (r.y - clip_to_window.y).abs()
            + (r.w - clip_to_window.w).abs()
            + (r.h - clip_to_window.h).abs();
        if err <= 48.0 && best.as_ref().is_none_or(|(be, _)| err < *be) {
            best = Some((err, win));
        }
    }
    best.map(|(_, g)| g)
}

/// 通过 macOS `AXUIElementCopyElementAtPosition` 结合有界 `AXVisibleChildren`/`AXChildren` 下钻
/// 与 `AXWindows` 同窗兜底, 探测给定窗口内鼠标坐标下最紧凑的 UI 元素矩形与角色名.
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
    // SAFETY: 设置短消息超时, 防止目标应用无响应时拖慢 120Hz 覆盖窗悬停.
    let _ = unsafe { AXUIElementSetMessagingTimeout(app_raw, AX_MESSAGING_TIMEOUT_SEC) };

    let started = Instant::now();
    let mut visited = 0_usize;
    let mut best: Option<(LogicalRect, Option<String>, bool)> = None;

    let mut elem_raw: *const c_void = std::ptr::null();
    // SAFETY: `app_raw` 为有效 AXUIElement, `elem_raw` 接收输出 (+1 引用).
    let err = unsafe {
        AXUIElementCopyElementAtPosition(app_raw, pt.x as f32, pt.y as f32, &mut elem_raw)
    };
    if err == 0 && !elem_raw.is_null() {
        let _elem_guard = CfGuard(elem_raw);
        if let Some(raw_rect) = read_ax_element_rect(elem_raw) {
            let raw_role = read_ax_role(elem_raw);
            let owner_win_rect = read_ax_owner_window_rect(elem_raw, raw_role.as_deref(), raw_rect);
            if let Some(clipped) =
                sanitize_ax_element_rect(raw_rect, pt, clip_to_window, owner_win_rect)
            {
                let is_coarse = is_coarse_ax_container_role(raw_role.as_deref());
                best = Some((clipped, clean_role_name(raw_role.as_deref()), is_coarse));
                // 当命中粗粒度容器 (Window/Group/ScrollArea/WebArea 等) 或面积仍偏大时继续向下钻取最紧凑子元素
                let win_area = (clip_to_window.w * clip_to_window.h).max(1.0);
                if is_coarse || (clipped.w * clipped.h) / win_area > 0.12 {
                    drill_down_ax_element(
                        elem_raw,
                        pt,
                        clip_to_window,
                        started,
                        &mut visited,
                        &mut best,
                    );
                }
            }
        }
    }

    // 若 Position 查询失败、串窗被过滤或仅命中整窗外壳, 尝试经 `AXWindows` 匹配目标窗并下钻
    let only_coarse_window = best.as_ref().is_none_or(|(r, _, is_coarse)| {
        let win_area = (clip_to_window.w * clip_to_window.h).max(1.0);
        *is_coarse && (r.w * r.h) / win_area > 0.85
    });
    if only_coarse_window
        && started.elapsed() < AX_DRILL_BUDGET
        && let Some(ax_win) = find_matching_ax_window(app_raw, clip_to_window)
    {
        drill_down_ax_element(
            ax_win.0,
            pt,
            clip_to_window,
            started,
            &mut visited,
            &mut best,
        );
    }

    best.map(|(rect, role, _)| (rect, role))
}
