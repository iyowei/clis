//! `m3f doctor` diagnostics: pure-Rust status, cross-platform paths, and
//! Bambu Studio CLI Stage-2 readiness check.

use std::path::Path;

use serde_json::{Value, json};

use crate::cli::help::VERSION;
use crate::gcode::cache::resolve_slice_cache_dir;
use crate::gcode::runner::{SlicerProbeResult, probe_bambu_slicer};
use crate::i18n::{Lang, config_dir, lang_config_path};

pub struct DoctorReport {
    pub slicer: SlicerProbeResult,
    pub cache_dir: String,
    pub config_dir: String,
    pub lang_config: String,
}

#[must_use]
pub fn collect_doctor(slicer_bin: Option<&Path>) -> DoctorReport {
    let slicer = probe_bambu_slicer(slicer_bin);
    let cache = resolve_slice_cache_dir(Path::new("."));
    let cfg = config_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "<unavailable>".into());
    let lcfg = lang_config_path()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "<unavailable>".into());
    DoctorReport {
        slicer,
        cache_dir: cache.display().to_string(),
        config_dir: cfg,
        lang_config: lcfg,
    }
}

#[must_use]
pub fn doctor_to_json(rep: &DoctorReport) -> Value {
    json!({
        "ok": true,
        "version": VERSION,
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "pure_rust": true,
        "unsafe_code": "forbidden",
        "stage1_static_ready": true,
        "stage1_interop_ready": true,
        "stage2_slicer_ready": rep.slicer.found,
        "slicer": {
            "name": "Bambu Studio CLI",
            "found": rep.slicer.found,
            "path": rep.slicer.path.as_ref().map(|p| p.display().to_string()),
            "version": rep.slicer.version,
            "install_hint": rep.slicer.install_hint,
        },
        "paths": {
            "config_dir": rep.config_dir,
            "lang_config": rep.lang_config,
            "cache_dir": rep.cache_dir,
        },
        "env_vars": {
            "M3F_LANG": std::env::var("M3F_LANG").ok(),
            "M3F_SLICER_BIN": std::env::var("M3F_SLICER_BIN").ok(),
            "M3F_CACHE_DIR": std::env::var("M3F_CACHE_DIR").ok(),
        },
    })
}

#[must_use]
pub fn format_doctor_text(rep: &DoctorReport, lang: Lang) -> String {
    let mut lines = Vec::new();
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    match lang {
        Lang::En => {
            lines.push(format!("m3f doctor ({VERSION}, {os}/{arch})"));
            lines.push(
                "  [OK] Core engine: 100% pure Rust (#![forbid(unsafe_code)], zero lib3mf/Python)"
                    .into(),
            );
            lines.push("  [OK] Stage-1 static audit, physics solvers & 3MF interop: ready".into());
            if rep.slicer.found {
                let p = rep
                    .slicer
                    .path
                    .as_ref()
                    .map(|x| x.display().to_string())
                    .unwrap_or_default();
                let v = if rep.slicer.version.is_empty() {
                    "unknown"
                } else {
                    rep.slicer.version.as_str()
                };
                lines.push(format!("  [OK] Stage-2 Bambu Studio CLI: {p} ({v})"));
            } else {
                lines.push(
                    "  [MISSING] Stage-2 Bambu Studio CLI: not found (Stage-2 fails closed)".into(),
                );
                lines.push(format!("            Install: {}", rep.slicer.install_hint));
            }
            lines.push(format!("  Config dir : {}", rep.config_dir));
            lines.push(format!("  Cache dir  : {}", rep.cache_dir));
        }
        Lang::Zh => {
            lines.push(format!("m3f doctor ({VERSION}, {os}/{arch})"));
            lines.push(
                "  [就绪] 核心引擎: 100% 纯 Rust (#![forbid(unsafe_code)], 零 lib3mf / 零 Python)"
                    .into(),
            );
            lines.push("  [就绪] Stage-1 静态体检、物理求解器与 3MF 互通校验: 可用".into());
            if rep.slicer.found {
                let p = rep
                    .slicer
                    .path
                    .as_ref()
                    .map(|x| x.display().to_string())
                    .unwrap_or_default();
                let v = if rep.slicer.version.is_empty() {
                    "unknown"
                } else {
                    rep.slicer.version.as_str()
                };
                lines.push(format!("  [就绪] Stage-2 Bambu Studio CLI: {p} ({v})"));
            } else {
                lines.push(
                    "  [缺失] Stage-2 Bambu Studio CLI: 未检测到 (Stage-2 将严格 fail-closed)"
                        .into(),
                );
                lines.push(format!("         安装引导: {}", rep.slicer.install_hint));
            }
            lines.push(format!("  配置目录: {}", rep.config_dir));
            lines.push(format!("  缓存目录: {}", rep.cache_dir));
        }
    }
    lines.join("\n")
}
