use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSArray, NSLocale, NSProcessInfo, NSString, NSURL};

use super::CfGuard;
use crate::pal::{
    ENV_TCC_HOST_APP, ENV_TCC_HOST_PATH, TccHostApp, extract_app_bundle_from_exe_path,
};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    static kAXTrustedCheckOptionPrompt: *const c_void;
    fn AXIsProcessTrusted() -> u8;
    fn AXIsProcessTrustedWithOptions(options: *const c_void) -> u8;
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
}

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
pub(super) struct ProcBsdInfo {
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

pub(super) fn pid_executable_path(pid: i32) -> Option<PathBuf> {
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

pub(super) fn pid_parent_and_pgid(pid: i32) -> Option<(i32, i32)> {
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
fn open_macos_privacy_settings(pane: &str) {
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
