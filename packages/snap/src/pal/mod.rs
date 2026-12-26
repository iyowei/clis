#[cfg(target_os = "macos")]
pub mod macos;

#[cfg(not(target_os = "macos"))]
use std::borrow::Cow;

#[cfg(not(target_os = "macos"))]
use arboard::{Clipboard, ImageData};

pub use crate::coords::MonitorMeta;
use crate::coords::{LogicalPt, LogicalRect, WindowInfo};
use crate::export::OutputFormat;
#[cfg(target_os = "macos")]
use crate::export::encode_fast_png;

/// 单个显示器的冻结屏幕像素快照.
#[derive(Debug, Clone)]
pub struct MonitorSnapshot {
    pub meta: MonitorMeta,
    /// 紧致 RGBA 像素缓冲 (行序, `width_px * height_px * 4`).
    pub rgba: Vec<u8>,
}

/// 原子全屏捕获结果 (全显示器像素缓冲 + Z-order 窗口栈).
#[derive(Debug, Clone)]
pub struct CaptureResult {
    pub monitors: Vec<MonitorSnapshot>,
    pub windows: Vec<WindowInfo>,
    pub primary_height_logical: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureErrorKind {
    PermissionDenied,
    CaptureFailed,
}

#[derive(Debug, Clone)]
pub struct CaptureError {
    pub kind: CaptureErrorKind,
    pub message: String,
}

/// macOS TCC 权限归属的宿主 `.app` 应用信息 (裸 Mach-O CLI 由启动器 `.app` 承担权限).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TccHostApp {
    pub display_name: String,
    pub bundle_path: std::path::PathBuf,
    pub is_self_bundle: bool,
}

/// 跨子进程透传 TCC 宿主 `.app` 名称与路径的环境变量名 (避免 `PPID=1` 孤儿进程丢失启动器身份).
#[cfg(target_os = "macos")]
pub const ENV_TCC_HOST_APP: &str = "SNAP_TCC_HOST_APP";
#[cfg(target_os = "macos")]
pub const ENV_TCC_HOST_PATH: &str = "SNAP_TCC_HOST_PATH";

/// 从可执行文件路径解析最外层 macOS `.app` 包 (`.../Foo.app/Contents/...` -> `Foo.app`).
#[cfg(any(target_os = "macos", test))]
#[must_use]
pub(crate) fn extract_app_bundle_from_exe_path(
    exe_path: &std::path::Path,
    is_self: bool,
) -> Option<TccHostApp> {
    let comps: Vec<std::path::Component<'_>> = exe_path.components().collect();
    let mut prefix = std::path::PathBuf::new();
    for (idx, comp) in comps.iter().enumerate() {
        prefix.push(comp.as_os_str());
        let Some(name) = comp.as_os_str().to_str() else {
            continue;
        };
        let is_app = name.len() > 4 && name[name.len() - 4..].eq_ignore_ascii_case(".app");
        if !is_app {
            continue;
        }
        let next_is_contents = comps
            .get(idx + 1)
            .and_then(|c| c.as_os_str().to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("Contents"));
        if next_is_contents {
            return Some(TccHostApp {
                display_name: name.to_string(),
                bundle_path: prefix,
                is_self_bundle: is_self,
            });
        }
    }
    None
}

/// 检测当前进程在 macOS TCC 中的权限归属宿主 `.app` (非 macOS 返回 `None`).
#[must_use]
pub fn detect_tcc_host_app() -> Option<TccHostApp> {
    #[cfg(target_os = "macos")]
    {
        macos::detect_tcc_host_app()
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// 解析当前 `snap` 可执行文件的规范绝对路径 (自动解引用符号链接, 失败时回退原路径).
#[must_use]
pub fn canonical_binary_path() -> std::path::PathBuf {
    #[cfg(target_os = "macos")]
    {
        macos::canonical_binary_path()
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::env::current_exe()
            .ok()
            .map(|p| std::fs::canonicalize(&p).unwrap_or(p))
            .unwrap_or_else(|| std::path::PathBuf::from("snap"))
    }
}

/// 将当前进程检测到的 TCC 宿主 `.app` 透传给派生子进程 (仅 macOS 生效).
pub fn forward_tcc_host_env(cmd: &mut std::process::Command) {
    #[cfg(target_os = "macos")]
    {
        if let Some(host) = macos::detect_tcc_host_app() {
            cmd.env(ENV_TCC_HOST_APP, &host.display_name);
            cmd.env(ENV_TCC_HOST_PATH, &host.bundle_path);
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = cmd;
    }
}

/// 检测屏幕录制权限 (非 macOS 默认视为已授权).
#[must_use]
pub fn has_screen_recording_permission() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::has_screen_recording_permission()
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

/// 主动请求系统屏幕录制权限 (仅 macOS 触发系统引导).
pub fn request_screen_recording_permission() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::request_screen_recording_permission()
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

/// 检测是否已具备界面元素检测权限 (macOS 辅助功能 Accessibility).
#[must_use]
pub fn has_accessibility_permission() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::has_accessibility_permission()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// 查询指定窗口进程在给定全局逻辑坐标处的 UI 元素矩形与角色名 (`Tab` 切换元素检测, 按目标窗口矩形严格裁剪校验).
#[must_use]
pub fn ui_element_at_logical_pt(
    pid: u32,
    pt: LogicalPt,
    clip_to_window: LogicalRect,
) -> Option<(LogicalRect, Option<String>)> {
    #[cfg(target_os = "macos")]
    {
        macos::ui_element_at_logical_pt(pid, pt, clip_to_window)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (pid, pt, clip_to_window);
        None
    }
}

/// 读取当前光标所在全局逻辑坐标 (左上角原点).
#[must_use]
pub fn cursor_logical_position(primary_height_logical: f64) -> Option<LogicalPt> {
    #[cfg(target_os = "macos")]
    {
        macos::cursor_logical_position(primary_height_logical)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = primary_height_logical;
        None
    }
}

/// 读取操作系统原生首选语言标签 (macOS 直读 `NSLocale.preferredLanguages`, 不依赖 shell env).
#[must_use]
pub fn system_preferred_language() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        macos::system_preferred_language()
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// 并行抓取全显示器冻结帧与当前可见窗口栈.
/// 并行抓取全部显示器的冻结帧与可见窗口栈 (无额外后台预热任务).
pub fn capture_all_displays_and_windows() -> Result<CaptureResult, CaptureError> {
    capture_all_displays_and_windows_inner(None)
}

/// 并行抓取全显示器冻结帧与可见窗口栈, 并通过独立后台线程异步预热工作回调 (如系统字体),
/// 预热线程脱离 `std::thread::scope` 同步屏障, 绝不阻塞冻结帧首帧显露.
pub fn capture_all_displays_and_windows_with_preload<F: FnOnce() + Send + 'static>(
    preload: F,
) -> Result<CaptureResult, CaptureError> {
    capture_all_displays_and_windows_inner(Some(Box::new(preload)))
}

/// 直接在当前进程内抓取全显示器 RGBA 与可见窗口栈 (`exclude_self = true` 供 `snap _warm` IPC 代理复用预热过滤缓存).
#[cfg(target_os = "macos")]
pub(crate) fn capture_all_displays_and_windows_local_macos(
    exclude_self: bool,
) -> Result<CaptureResult, CaptureError> {
    let cap_res = if exclude_self {
        macos::capture_macos_cg_displays_excluding_self()
    } else {
        macos::capture_macos_cg_displays()
    };
    let captured = cap_res.map_err(|msg| {
        let kind = if !has_screen_recording_permission() {
            let _ = request_screen_recording_permission();
            CaptureErrorKind::PermissionDenied
        } else {
            CaptureErrorKind::CaptureFailed
        };
        CaptureError { kind, message: msg }
    })?;

    let primary_height_logical = captured
        .iter()
        .find(|c| c.meta.is_primary)
        .or_else(|| captured.first())
        .map_or(1.0, |c| c.meta.height_logical.max(1.0));

    let (converted, windows): (Vec<Result<MonitorSnapshot, CaptureError>>, Vec<WindowInfo>) =
        std::thread::scope(|scope| {
            let win_handle = scope.spawn(collect_visible_windows);
            let mons = captured
                .into_iter()
                .map(|cap| {
                    let rgba = cap.to_rgba_u8().map_err(|e| CaptureError {
                        kind: CaptureErrorKind::CaptureFailed,
                        message: e,
                    })?;
                    Ok(MonitorSnapshot {
                        meta: cap.meta.clone(),
                        rgba,
                    })
                })
                .collect();
            let wins = win_handle.join().unwrap_or_default();
            (mons, wins)
        });

    let mut monitors = Vec::with_capacity(converted.len());
    for item in converted {
        monitors.push(item?);
    }

    Ok(CaptureResult {
        monitors,
        windows,
        primary_height_logical,
    })
}

fn capture_all_displays_and_windows_inner(
    preload: Option<Box<dyn FnOnce() + Send>>,
) -> Result<CaptureResult, CaptureError> {
    #[cfg(target_os = "macos")]
    {
        // 独立后台线程预热字体/次级资产, 与抓屏并发运行且不阻塞首帧返回
        if let Some(preload_fn) = preload {
            let _ = std::thread::Builder::new()
                .name("snap-preload".to_string())
                .spawn(preload_fn);
        }

        // 若同路径 `snap _warm` 正在运行, 优先经 `warm.sock` 代理抓屏:
        // 既规避 macOS 27 `replayd` 同 inode 多进程 `SCScreenshotManager` 死锁/超时, 又直接复用预热过滤缓存.
        match crate::warm::try_capture_displays_via_warm() {
            crate::warm::WarmDisplaysProxyResult::Captured(res) => return Ok(res),
            crate::warm::WarmDisplaysProxyResult::Failed(err) => return Err(err),
            crate::warm::WarmDisplaysProxyResult::FallbackLocal => {}
        }

        capture_all_displays_and_windows_local_macos(false)
    }

    #[cfg(not(target_os = "macos"))]
    {
        if !has_screen_recording_permission() {
            let _ = request_screen_recording_permission();
            return Err(CaptureError {
                kind: CaptureErrorKind::PermissionDenied,
                message: "Screen Recording permission is required".to_string(),
            });
        }

        let raw_monitors = xcap::Monitor::all().map_err(|e| CaptureError {
            kind: CaptureErrorKind::CaptureFailed,
            message: format!("failed to enumerate displays: {e}"),
        })?;
        if raw_monitors.is_empty() {
            return Err(CaptureError {
                kind: CaptureErrorKind::CaptureFailed,
                message: "no displays detected".to_string(),
            });
        }

        // 独立后台线程预热字体/次级资产, 与显示器几何采集及抓屏并发运行且不阻塞首帧返回
        if let Some(preload_fn) = preload {
            let _ = std::thread::Builder::new()
                .name("snap-preload".to_string())
                .spawn(preload_fn);
        }

        let mut primary_height_logical = 0.0_f64;
        let mut primary_fallback = 0.0_f64;
        for mon in &raw_monitors {
            let h = f64::from(mon.height().unwrap_or(0));
            if h > primary_fallback {
                primary_fallback = h;
            }
            if mon.is_primary().unwrap_or(false) && h > 0.0 {
                primary_height_logical = h;
            }
        }
        if primary_height_logical <= 0.0 {
            primary_height_logical = primary_fallback.max(1.0);
        }

        fn capture_one_monitor(mon: xcap::Monitor) -> Result<MonitorSnapshot, CaptureError> {
            let id = mon.id().unwrap_or(0);
            let name = mon.name().unwrap_or_else(|_| format!("Display {id}"));
            let is_primary = mon.is_primary().unwrap_or(false);
            let x = f64::from(mon.x().unwrap_or(0));
            let y = f64::from(mon.y().unwrap_or(0));
            let width_logical = f64::from(mon.width().unwrap_or(0));
            let height_logical = f64::from(mon.height().unwrap_or(0));
            let scale_factor = f64::from(mon.scale_factor().unwrap_or(1.0));

            let img = mon.capture_image().map_err(|e| CaptureError {
                kind: CaptureErrorKind::CaptureFailed,
                message: format!("failed to capture display {name}: {e}"),
            })?;
            let width_px = img.width();
            let height_px = img.height();
            let effective_scale = if width_logical > 0.0 {
                f64::from(width_px) / width_logical
            } else {
                scale_factor
            };
            Ok(MonitorSnapshot {
                meta: MonitorMeta {
                    display_id: id,
                    name,
                    is_primary,
                    is_builtin: false,
                    safe_area_top_pt: 0.0,
                    physical_corner_radius_pt: 0.0,
                    origin_logical: LogicalPt { x, y },
                    width_logical,
                    height_logical,
                    scale_factor: effective_scale,
                    width_px,
                    height_px,
                },
                rgba: img.into_raw(),
            })
        }

        // 并行枚举可见窗口 + 抓取每个显示器画面 (Windows 上 `xcap::Monitor` 含 `!Send` `HMONITOR`, 留在当前线程顺序抓取避免跨线程 GDI/COM 风险, 非 Windows 多屏继续并行)
        let (captured_monitors, windows): (
            Vec<Result<MonitorSnapshot, CaptureError>>,
            Vec<WindowInfo>,
        ) = std::thread::scope(|scope| {
            let win_handle = scope.spawn(collect_visible_windows);
            #[cfg(target_os = "windows")]
            let mons: Vec<Result<MonitorSnapshot, CaptureError>> =
                raw_monitors.into_iter().map(capture_one_monitor).collect();
            #[cfg(not(target_os = "windows"))]
            let mons: Vec<Result<MonitorSnapshot, CaptureError>> = {
                let handles: Vec<_> = raw_monitors
                    .into_iter()
                    .map(|mon| scope.spawn(move || capture_one_monitor(mon)))
                    .collect();
                handles
                    .into_iter()
                    .map(|h| {
                        h.join().unwrap_or_else(|_| {
                            Err(CaptureError {
                                kind: CaptureErrorKind::CaptureFailed,
                                message: "display capture thread panicked".to_string(),
                            })
                        })
                    })
                    .collect()
            };
            let wins = win_handle.join().unwrap_or_default();
            (mons, wins)
        });

        let mut monitors = Vec::with_capacity(captured_monitors.len());
        for item in captured_monitors {
            monitors.push(item?);
        }

        Ok(CaptureResult {
            monitors,
            windows,
            primary_height_logical,
        })
    }
}

/// 仅枚举当前可见窗口边界 (供热待机/快路径在 Frame 1 显露后再异步补齐窗口吸附数据).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[must_use]
pub fn collect_window_rects_only(_monitors: &[MonitorMeta]) -> Vec<WindowInfo> {
    collect_visible_windows()
}

/// 收集当前全部可见普通应用窗口 (Z-order 从前景到背景).
#[must_use]
pub fn collect_visible_windows() -> Vec<WindowInfo> {
    #[cfg(target_os = "macos")]
    {
        macos::collect_visible_windows_macos()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let Ok(raw_windows) = xcap::Window::all() else {
            return Vec::new();
        };
        let self_pid = std::process::id();
        let mut windows = Vec::new();

        for win in raw_windows {
            if win.pid().is_ok_and(|p| p == self_pid) {
                continue;
            }
            if win.is_minimized().unwrap_or(false) {
                continue;
            }
            let Ok(w) = win.width() else { continue };
            let Ok(h) = win.height() else { continue };
            if w < 24 || h < 24 {
                continue;
            }
            let Ok(x) = win.x() else { continue };
            let Ok(y) = win.y() else { continue };
            let app_name = win.app_name().unwrap_or_default();
            if is_ignored_system_app(&app_name) {
                continue;
            }
            let title = win.title().unwrap_or_default();
            let id = win.id().unwrap_or(0);
            windows.push(WindowInfo {
                id,
                pid: 0,
                app_name,
                title,
                rect: LogicalRect {
                    x: f64::from(x),
                    y: f64::from(y),
                    w: f64::from(w),
                    h: f64::from(h),
                },
            });
        }
        windows
    }
}

/// 按窗口 ID 单独抓取无桌面壁纸的透明背景窗口 RGBA 像素 (`WindowBackgroundMode::Transparent`).
#[must_use]
pub fn capture_isolated_window(window_id: u32) -> Option<(u32, u32, Vec<u8>)> {
    #[cfg(target_os = "macos")]
    {
        macos::capture_isolated_window_macos(window_id)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let raw_windows = xcap::Window::all().ok()?;
        let target = raw_windows
            .into_iter()
            .find(|w| w.id().ok() == Some(window_id))?;
        let img = target.capture_image().ok()?;
        let (w, h) = (img.width(), img.height());
        if w < 4 || h < 4 {
            return None;
        }
        Some((w, h, img.into_raw()))
    }
}

pub(crate) fn is_ignored_system_app(app_name: &str) -> bool {
    matches!(
        app_name,
        "Window Server"
            | "WindowManager"
            | "Wallpaper"
            | "Dock"
            | "Control Center"
            | "Notification Center"
            | "MenuBarAgent"
    )
}

/// 将无损优化后的截图写入系统剪贴板 (PNG/AVIF/WebP 统一分发; 含透明或现代格式时在 macOS 同步提供文件 URL 与 PNG 位图回退).
pub fn copy_image_to_clipboard(
    width: u32,
    height: u32,
    rgba: &[u8],
    encoded_bytes: &[u8],
    format: OutputFormat,
) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let has_alpha = rgba.as_chunks::<4>().0.iter().any(|px| px[3] < 255);
        let fallback_png = if format == OutputFormat::Png {
            None
        } else {
            encode_fast_png(width, height, rgba).ok()
        };
        macos::copy_image_to_clipboard_macos(
            encoded_bytes,
            fallback_png.as_deref(),
            format,
            has_alpha,
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (encoded_bytes, format);
        let mut clipboard = Clipboard::new().map_err(|e| format!("clipboard unavailable: {e}"))?;
        clipboard
            .set_image(ImageData {
                width: usize::try_from(width).map_err(|_| "width overflow".to_string())?,
                height: usize::try_from(height).map_err(|_| "height overflow".to_string())?,
                bytes: Cow::Borrowed(rgba),
            })
            .map_err(|e| format!("failed to copy image to clipboard: {e}"))
    }
}

/// 将纯文本写入系统剪贴板 (用于颜色拾取 HEX 复制与 OCR 文本复制).
pub fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        macos::copy_text_to_clipboard_macos(text)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut clipboard = Clipboard::new().map_err(|e| format!("clipboard unavailable: {e}"))?;
        clipboard
            .set_text(text.to_string())
            .map_err(|e| format!("failed to copy text to clipboard: {e}"))
    }
}

/// 从系统剪贴板读取纯文本 (用于文字标注 / 形状文案 / Emoji 搜索粘贴).
#[must_use]
pub fn read_text_from_clipboard() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        macos::read_text_from_clipboard_macos()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Clipboard::new().ok()?.get_text().ok()
    }
}

/// 检测剪贴板后台是否可正常初始化 (供 `snap doctor` 自检).
#[must_use]
pub fn check_clipboard_ready() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::check_clipboard_ready_macos()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Clipboard::new().is_ok()
    }
}

/// 显示器摘要 (供 `snap doctor` 只读输出).
#[derive(Debug, Clone)]
pub struct DisplaySummary {
    pub id: u32,
    pub name: String,
    pub width_logical: u32,
    pub height_logical: u32,
    pub scale_factor: f64,
    pub is_primary: bool,
}

/// 枚举当前显示器基本信息 (供 `snap doctor` 只读使用, 不抓取全量像素).
pub fn list_display_summaries() -> Result<Vec<DisplaySummary>, String> {
    #[cfg(target_os = "macos")]
    {
        macos::list_display_summaries_macos()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let raw = xcap::Monitor::all().map_err(|e| e.to_string())?;
        let mut out = Vec::with_capacity(raw.len());
        for mon in raw {
            out.push(DisplaySummary {
                id: mon.id().unwrap_or(0),
                name: mon.name().unwrap_or_else(|_| "Display".to_string()),
                width_logical: mon.width().unwrap_or(0),
                height_logical: mon.height().unwrap_or(0),
                scale_factor: f64::from(mon.scale_factor().unwrap_or(1.0)),
                is_primary: mon.is_primary().unwrap_or(false),
            });
        }
        Ok(out)
    }
}

/// 硬件加速 3 遍 Box Blur 近似高斯模糊 (macOS 直调 `Accelerate/vImageBoxConvolve_ARGB8888` NEON+AMX 多线程硬件路径, 非 macOS 返回 `false` 交由上层 CPU 路径回退).
#[must_use]
pub fn box_blur_rgba_in_place(rgba: &mut [u8], width: u32, height: u32, radius: u32) -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::box_blur_rgba_in_place(rgba, width, height, radius)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (rgba, width, height, radius);
        false
    }
}

/// 硬件加速高质量 RGBA 缩放 (macOS 直调 `Accelerate/vImageScale_ARGB8888` + `kvImageHighQualityResampling`, 含预乘 Alpha 防透明边缘发黑; 非 macOS 返回 `None` 回退 CPU 路径).
#[must_use]
pub fn downscale_rgba_accelerated(
    rgba: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
) -> Option<Vec<u8>> {
    #[cfg(target_os = "macos")]
    {
        macos::downscale_rgba_accelerated(rgba, src_w, src_h, dst_w, dst_h)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (rgba, src_w, src_h, dst_w, dst_h);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn extract_app_bundle_handles_launchers_nested_helpers_and_bare_cli() {
        let ghostty = extract_app_bundle_from_exe_path(
            Path::new("/Applications/Ghostty.app/Contents/MacOS/ghostty"),
            false,
        )
        .expect("Ghostty.app detected");
        assert_eq!(ghostty.display_name, "Ghostty.app");
        assert_eq!(ghostty.bundle_path, Path::new("/Applications/Ghostty.app"));
        assert!(!ghostty.is_self_bundle);

        let karabiner = extract_app_bundle_from_exe_path(
            Path::new(
                "/Library/Application Support/org.pqrs/Karabiner-Elements/Karabiner-Console-User-Server.app/Contents/MacOS/Karabiner-Console-User-Server",
            ),
            false,
        )
        .expect("Karabiner-Console-User-Server.app detected");
        assert_eq!(karabiner.display_name, "Karabiner-Console-User-Server.app");
        assert_eq!(
            karabiner.bundle_path,
            Path::new(
                "/Library/Application Support/org.pqrs/Karabiner-Elements/Karabiner-Console-User-Server.app"
            )
        );

        let vscode_helper = extract_app_bundle_from_exe_path(
            Path::new(
                "/Applications/Visual Studio Code.app/Contents/Frameworks/Code Helper.app/Contents/MacOS/Code Helper",
            ),
            false,
        )
        .expect("outermost .app detected");
        assert_eq!(vscode_helper.display_name, "Visual Studio Code.app");
        assert_eq!(
            vscode_helper.bundle_path,
            Path::new("/Applications/Visual Studio Code.app")
        );

        let self_app = extract_app_bundle_from_exe_path(
            Path::new("/Applications/Snap.app/Contents/MacOS/snap"),
            true,
        )
        .expect("self Snap.app detected");
        assert_eq!(self_app.display_name, "Snap.app");
        assert!(self_app.is_self_bundle);

        assert!(
            extract_app_bundle_from_exe_path(Path::new("/Users/demo/.local/bin/snap"), false)
                .is_none()
        );
        assert!(
            extract_app_bundle_from_exe_path(Path::new("/Users/demo/notes.app/readme.md"), false)
                .is_none()
        );
    }
}
