//! `m3f doctor` diagnostics: built-in engine status, cross-platform paths,
//! bounded cache health, and optional Bambu Studio real-slicer readiness.

use std::path::Path;

use serde_json::{Value, json};

use crate::cache_policy::{
    CacheStats, format_bytes_human, format_duration_human, inspect_cache,
    invalid_cache_env_warnings, resolve_cache_policy,
};
use crate::cli::help::VERSION;
use crate::cli::ui::{
    gauge_bar, header_lines, hint_line, kv_line, neutral_line, ok_line, pad_end_display, paint,
    warn_line,
};
use crate::gcode::cache::resolve_slice_cache_dir;
use crate::gcode::runner::{SlicerProbeResult, probe_bambu_slicer};
use crate::hardware::{
    HardwareResolution, HardwareResolveRequest, ResolvedHardware, hardware_config_path,
    resolve_hardware_profile,
};
use crate::i18n::{Lang, config_dir, lang_config_path, stdout_allows_color};
use crate::lan::{LanOverrides, LanPrinterConfigView, inspect_lan_config_view};
use crate::physics::ambient::default_ambient_cache_path;

pub struct DoctorReport {
    pub slicer: SlicerProbeResult,
    pub hardware: Option<ResolvedHardware>,
    pub lan_printer: LanPrinterConfigView,
    pub hardware_config: String,
    pub cache_dir: String,
    pub config_dir: String,
    pub lang_config: String,
    pub cache_stats: CacheStats,
    pub cpu_cores: usize,
}

#[must_use]
pub fn collect_doctor(slicer_bin: Option<&Path>) -> DoctorReport {
    let slicer = probe_bambu_slicer(slicer_bin);
    let hardware = match resolve_hardware_profile(&HardwareResolveRequest::default()) {
        Ok(HardwareResolution::Resolved(h)) => Some(*h),
        _ => None,
    };
    let lan_printer = inspect_lan_config_view(&LanOverrides::default());
    let hardware_config = hardware_config_path()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "<unavailable>".into());
    let cache_dir_path = resolve_slice_cache_dir(Path::new("."));
    let ambient_path = default_ambient_cache_path();
    let policy = resolve_cache_policy(None);
    let cache_stats = inspect_cache(&cache_dir_path, ambient_path.as_deref(), &policy);
    let cfg = config_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "<unavailable>".into());
    let lcfg = lang_config_path()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "<unavailable>".into());
    let cpu_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    DoctorReport {
        slicer,
        hardware,
        lan_printer,
        hardware_config,
        cache_dir: cache_dir_path.display().to_string(),
        config_dir: cfg,
        lang_config: lcfg,
        cache_stats,
        cpu_cores,
    }
}

#[must_use]
pub fn doctor_to_json(rep: &DoctorReport) -> Value {
    json!({
        "ok": true,
        "version": VERSION,
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "cpu_cores": rep.cpu_cores,
        "pure_rust": true,
        "unsafe_code": "forbidden",
        "stage1_static_ready": true,
        "stage1_interop_ready": true,
        "stage1_step_ready": true,
        "hardware_configured": rep.hardware.is_some(),
        "hardware": rep.hardware,
        "lan_printer_configured": rep.lan_printer.configured,
        "lan_printer": rep.lan_printer,
        "stage2_slicer_ready": rep.slicer.found,
        "slicer": {
            "name": "Bambu Studio CLI",
            "found": rep.slicer.found,
            "backend": rep.slicer.backend,
            "source": rep.slicer.source,
            "path": rep.slicer.path.as_ref().map(|p| p.display().to_string()),
            "container_runtime": rep.slicer.container_runtime,
            "container_image": rep.slicer.container_image,
            "version": rep.slicer.version,
            "install_hint": rep.slicer.install_hint,
        },
        "cache": rep.cache_stats,
        "paths": {
            "config_dir": rep.config_dir,
            "hardware_config": rep.hardware_config,
            "lang_config": rep.lang_config,
            "cache_dir": rep.cache_dir,
        },
        "env_vars": {
            "M3F_LANG": std::env::var("M3F_LANG").ok(),
            "M3F_SLICER_BIN": std::env::var("M3F_SLICER_BIN").ok(),
            "M3F_SLICER_BACKEND": std::env::var("M3F_SLICER_BACKEND").ok(),
            "M3F_SLICER_IMAGE": std::env::var("M3F_SLICER_IMAGE").ok(),
            "M3F_CONTAINER_RUNTIME": std::env::var("M3F_CONTAINER_RUNTIME").ok(),
            "M3F_PRINTER_IP": std::env::var("M3F_PRINTER_IP").ok(),
            "M3F_PRINTER_SERIAL": std::env::var("M3F_PRINTER_SERIAL").ok(),
            "M3F_PRINTER_ACCESS_CODE": std::env::var("M3F_PRINTER_ACCESS_CODE")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(|_| "<redacted>"),
            "M3F_LAN_CONFIG": std::env::var("M3F_LAN_CONFIG").ok(),
            "M3F_NO_OPEN": std::env::var("M3F_NO_OPEN").ok(),
            "M3F_CACHE_DIR": std::env::var("M3F_CACHE_DIR").ok(),
            "M3F_CACHE_TTL": std::env::var("M3F_CACHE_TTL").ok(),
            "M3F_CACHE_MAX_MB": std::env::var("M3F_CACHE_MAX_MB").ok(),
        },
    })
}

#[must_use]
pub fn format_doctor_text(rep: &DoctorReport, lang: Lang) -> String {
    format_doctor_text_colored(rep, lang, stdout_allows_color())
}

#[must_use]
pub fn format_doctor_text_colored(rep: &DoctorReport, lang: Lang, color: bool) -> String {
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    let title = lang.pick("环境诊断", "Environment Health");
    let right = match lang {
        Lang::Zh => format!("v{VERSION} · {os}/{arch} · {} 核", rep.cpu_cores),
        Lang::En => format!("v{VERSION} · {os}/{arch} · {} cores", rep.cpu_cores),
    };
    let mut lines = header_lines(title, &right, None, color, lang);

    let ttl_str = format_duration_human(rep.cache_stats.ttl_secs, lang);
    let used_str = format_bytes_human(rep.cache_stats.total_bytes);
    let cap_str = if rep.cache_stats.max_size_mb == 0 {
        lang.pick("不限", "unlimited").to_string()
    } else {
        format_bytes_human(rep.cache_stats.max_size_mb.saturating_mul(1024 * 1024))
    };
    let ratio = if rep.cache_stats.max_size_mb > 0 {
        (rep.cache_stats.total_bytes as f64) / ((rep.cache_stats.max_size_mb * 1024 * 1024) as f64)
    } else {
        0.0
    };
    let bar = gauge_bar(ratio, 10, color);

    match lang {
        Lang::Zh => {
            lines.push(ok_line(
                &format!(
                    "{}  {}",
                    paint(&pad_end_display("内置核心引擎", 18), "1", color),
                    paint(
                        "纯原生运行 · 免 Python / 零外部动态库 / 内存安全",
                        "2",
                        color
                    )
                ),
                color,
            ));
            lines.push(ok_line(
                &format!(
                    "{}  {}",
                    paint(&pad_end_display("模型生成与静态检查", 18), "1", color),
                    paint(
                        "STL/STEP/3MF 解析生成、双端规范、流形检查与物理求解就绪",
                        "2",
                        color
                    )
                ),
                color,
            ));
            if let Some(ref hw) = rep.hardware {
                lines.push(ok_line(
                    &format!(
                        "{}  {} · {} ({:.1}mm) · {}",
                        paint(&pad_end_display("当前硬件配置", 18), "1", color),
                        paint(&hw.printer.model, "36", color),
                        hw.hotend.material.display_name(true),
                        hw.hotend.diameter_mm,
                        hw.plate.display_name(true),
                    ),
                    color,
                ));
            } else {
                lines.push(warn_line(
                    "尚未配置打印机/热端/打印板 (运行 `m3f init` 设一次即永久生效)",
                    color,
                ));
            }
            if rep.slicer.found {
                let detail = if rep.slicer.backend == "container" {
                    let rt = rep.slicer.container_runtime.as_deref().unwrap_or("docker");
                    let img = rep
                        .slicer
                        .container_image
                        .as_deref()
                        .unwrap_or("m3f-bambu-slicer:latest");
                    format!("无头容器 · {rt} · {img} · 零弹窗/零 Dock 图标")
                } else {
                    rep.slicer
                        .path
                        .as_ref()
                        .map(|x| x.display().to_string())
                        .unwrap_or_default()
                };
                let v = if rep.slicer.version.is_empty() {
                    "版本未知"
                } else {
                    rep.slicer.version.as_str()
                };
                lines.push(ok_line(
                    &format!(
                        "{}  {} {}",
                        paint(&pad_end_display("Bambu 真实切片器", 18), "1", color),
                        paint(v, "36", color),
                        paint(&format!("({detail})"), "2", color)
                    ),
                    color,
                ));
            } else {
                lines.push(warn_line(
                    "Bambu Studio 切片器未安装 (仅影响 --with-cli / roundtrip 真实切片检查, 不会静默跳过)",
                    color,
                ));
                lines.push(hint_line(
                    &format!("安装方式: {}", rep.slicer.install_hint),
                    color,
                ));
            }
            if rep.lan_printer.configured {
                lines.push(ok_line(
                    &format!(
                        "{}  {} · SN={} · 访问码={} {}",
                        paint(&pad_end_display("局域网直连打印", 18), "1", color),
                        paint(rep.lan_printer.host.as_deref().unwrap_or("-"), "36", color),
                        rep.lan_printer.serial.as_deref().unwrap_or("-"),
                        rep.lan_printer.access_code_masked,
                        paint(&format!("({})", rep.lan_printer.source), "2", color),
                    ),
                    color,
                ));
            } else {
                lines.push(neutral_line(
                    "局域网直连未配置 (可选: `m3f lan set` 用于 --mode lan; 或直接用 `m3f print --mode connect`)",
                    color,
                ));
            }

            lines.push(String::new());
            let lw = 10;
            lines.push(kv_line(
                "缓存状态",
                &format!(
                    "{bar} {used_str} / {cap_str} ({} 条, 有效期 {ttl_str})",
                    rep.cache_stats.entry_count
                ),
                lw,
                color,
            ));
            lines.push(kv_line("缓存目录", &rep.cache_dir, lw, color));
            lines.push(kv_line("配置目录", &rep.config_dir, lw, color));
            lines.push(String::new());
            for env_warn in invalid_cache_env_warnings(lang) {
                lines.push(warn_line(&env_warn, color));
            }
            if rep.cache_stats.expired_count > 0 {
                lines.push(warn_line(
                    &format!(
                        "发现 {} 条过期缓存 ({}) · 运行 m3f cache clean --expired-only 清理",
                        rep.cache_stats.expired_count,
                        format_bytes_human(rep.cache_stats.expired_bytes)
                    ),
                    color,
                ));
            } else {
                lines.push(neutral_line(
                    "调整缓存有效期: m3f cache ttl 14d · 查看详情: m3f cache",
                    color,
                ));
            }
        }
        Lang::En => {
            lines.push(ok_line(
                &format!(
                    "{}  {}",
                    paint(&pad_end_display("Built-in Engine", 22), "1", color),
                    paint(
                        "Native binary · zero Python / external libraries · memory-safe",
                        "2",
                        color
                    )
                ),
                color,
            ));
            lines.push(ok_line(
                &format!(
                    "{}  {}",
                    paint(&pad_end_display("Build & Static Checks", 22), "1", color),
                    paint(
                        "STL/STEP/3MF builder, Shapr3D/Bambu check & physics ready",
                        "2",
                        color
                    )
                ),
                color,
            ));
            if let Some(ref hw) = rep.hardware {
                lines.push(ok_line(
                    &format!(
                        "{}  {} · {} ({:.1}mm) · {}",
                        paint(&pad_end_display("Hardware Profile", 22), "1", color),
                        paint(&hw.printer.model, "36", color),
                        hw.hotend.material.as_str(),
                        hw.hotend.diameter_mm,
                        hw.plate.display_name(false),
                    ),
                    color,
                ));
            } else {
                lines.push(warn_line(
                    "No printer/hotend/plate configured yet (run `m3f init` once to save)",
                    color,
                ));
            }
            if rep.slicer.found {
                let detail = if rep.slicer.backend == "container" {
                    let rt = rep.slicer.container_runtime.as_deref().unwrap_or("docker");
                    let img = rep
                        .slicer
                        .container_image
                        .as_deref()
                        .unwrap_or("m3f-bambu-slicer:latest");
                    format!("headless container · {rt} · {img} · zero GUI/Dock")
                } else {
                    rep.slicer
                        .path
                        .as_ref()
                        .map(|x| x.display().to_string())
                        .unwrap_or_default()
                };
                let v = if rep.slicer.version.is_empty() {
                    "unknown"
                } else {
                    rep.slicer.version.as_str()
                };
                lines.push(ok_line(
                    &format!(
                        "{}  {} {}",
                        paint(&pad_end_display("Bambu Studio Slicer", 22), "1", color),
                        paint(v, "36", color),
                        paint(&format!("({detail})"), "2", color)
                    ),
                    color,
                ));
            } else {
                lines.push(warn_line(
                    "Bambu Studio slicer not found (needed only for --with-cli / roundtrip; never silently skipped)",
                    color,
                ));
                lines.push(hint_line(
                    &format!("Install: {}", rep.slicer.install_hint),
                    color,
                ));
            }
            if rep.lan_printer.configured {
                lines.push(ok_line(
                    &format!(
                        "{}  {} · SN={} · code={} {}",
                        paint(&pad_end_display("LAN Direct Print", 22), "1", color),
                        paint(rep.lan_printer.host.as_deref().unwrap_or("-"), "36", color),
                        rep.lan_printer.serial.as_deref().unwrap_or("-"),
                        rep.lan_printer.access_code_masked,
                        paint(&format!("({})", rep.lan_printer.source), "2", color),
                    ),
                    color,
                ));
            } else {
                lines.push(neutral_line(
                    "LAN direct print not configured (optional: `m3f lan set` for --mode lan, or use `m3f print --mode connect`)",
                    color,
                ));
            }

            lines.push(String::new());
            let lw = 11;
            lines.push(kv_line(
                "Cache",
                &format!(
                    "{bar} {used_str} / {cap_str} ({} items, TTL {ttl_str})",
                    rep.cache_stats.entry_count
                ),
                lw,
                color,
            ));
            lines.push(kv_line("Cache dir", &rep.cache_dir, lw, color));
            lines.push(kv_line("Config dir", &rep.config_dir, lw, color));
            lines.push(String::new());
            for env_warn in invalid_cache_env_warnings(lang) {
                lines.push(warn_line(&env_warn, color));
            }
            if rep.cache_stats.expired_count > 0 {
                lines.push(warn_line(
                    &format!(
                        "{} expired cache items ({}) · run 'm3f cache clean --expired-only'",
                        rep.cache_stats.expired_count,
                        format_bytes_human(rep.cache_stats.expired_bytes)
                    ),
                    color,
                ));
            } else {
                lines.push(neutral_line(
                    "Tune expiration: 'm3f cache ttl 14d' · Inspect details: 'm3f cache'",
                    color,
                ));
            }
        }
    }

    lines.push(String::new());
    lines.join("\n")
}
