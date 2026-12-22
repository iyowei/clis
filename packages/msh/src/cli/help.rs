//! Single-axis East-Asian aligned bilingual help pages (strictly <= 80 display cols).

use crate::cli::ui::{HELP_RULE_WIDTH, capsule, pad_end_display, paint};
use crate::i18n::Lang;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const COL_W: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpTopic {
    Root,
    Inspect,
    Repair,
    Wall,
    Clearance,
    Sdf,
    Fit,
    Align,
    Svg,
    Serve,
    Doctor,
    Cache,
    Lang,
}

fn rule(color: bool) -> String {
    format!("  {}", paint(&"─".repeat(HELP_RULE_WIDTH), "2", color))
}

fn heading(text: &str, color: bool) -> String {
    format!("  {}", paint(text, "1;34", color))
}

fn row(left: &str, right: &str, color: bool) -> String {
    format!(
        "    {}  {}",
        paint(&pad_end_display(left, COL_W), "36", color),
        right
    )
}

#[must_use]
pub fn render_help(topic: HelpTopic, lang: Lang, color: bool) -> String {
    let mut lines: Vec<String> = Vec::new();
    lines.push(String::new());
    match topic {
        HelpTopic::Root => {
            lines.push(format!(
                "  {}  {}",
                capsule(color),
                paint(
                    lang.pick(
                        "纯 Rust 3D 网格修复、流形体检、BVH 碰撞与扫描计量 CLI",
                        "Pure-Rust 3D mesh repair, BVH clearance & scan metrology CLI",
                    ),
                    "1",
                    color
                )
            ));
            lines.push(rule(color));
            lines.push(String::new());
            lines.push(heading(lang.pick("用法", "Usage"), color));
            lines.push(format!(
                "    {}",
                paint(
                    lang.pick("msh <子命令> [选项]", "msh <command> [options]"),
                    "1",
                    color
                )
            ));
            lines.push(String::new());
            lines.push(heading(
                lang.pick("网格与计量命令", "Mesh & Metrology"),
                color,
            ));
            lines.push(row(
                "inspect <file.stl>",
                lang.pick(
                    "STL 流形/水密性与悬垂面积审计",
                    "STL manifold/watertight & overhang audit",
                ),
                color,
            ));
            lines.push(row(
                "repair <in.stl>",
                lang.pick(
                    "连通分量过滤、斑块修补与双边光顺",
                    "CC filter, harmonic inpaint & fairing",
                ),
                color,
            ));
            lines.push(row(
                "wall <file.stl>",
                lang.pick(
                    "3D BVH 射线局部壁厚扫描",
                    "3D BVH raycast local wall thickness",
                ),
                color,
            ));
            lines.push(row(
                "clearance <a> <b>",
                lang.pick(
                    "双 BVH 精确网格间隙与干涉校验",
                    "Exact dual-BVH clearance & interference",
                ),
                color,
            ));
            lines.push(row(
                "sdf <ref.stl>",
                lang.pick(
                    "精确有符号距离场与 6-DOF 最佳拟合",
                    "Exact BVH SDF & 6-DOF Best-Fit",
                ),
                color,
            ));
            lines.push(row(
                "fit <kind>",
                lang.pick(
                    "Soft-L1 圆/回转轴/扇区圆拟合",
                    "Soft-L1 circle / axis / sector fitting",
                ),
                color,
            ));
            lines.push(row(
                "align <ransac|icp>",
                lang.pick(
                    "RANSAC 平面拟合与裁剪 ICP 点云配准",
                    "RANSAC plane fit & trimmed ICP align",
                ),
                color,
            ));
            lines.push(row(
                "svg <kind>",
                lang.pick(
                    "确定性剖面/全景/对比 SVG 与规范 JSON",
                    "Deterministic CAD SVG & canonical JSON",
                ),
                color,
            ));
            lines.push(row(
                "serve",
                lang.pick(
                    "持久二进制+JSON 协议服务 (stdin/stdout)",
                    "Persistent binary+JSON RPC stdio server",
                ),
                color,
            ));
            lines.push(String::new());
            lines.push(heading(lang.pick("运维与配置", "Maintenance"), color));
            lines.push(row(
                "doctor",
                lang.pick(
                    "检查运行环境、缓存状态与多核就绪度",
                    "Check runtime health, cache & CPU",
                ),
                color,
            ));
            lines.push(row(
                "cache [action]",
                lang.pick(
                    "查看缓存占用、调整有效期或清理",
                    "Inspect cache, tune TTL/cap, or clean",
                ),
                color,
            ));
            lines.push(row(
                "lang [mode]",
                lang.pick(
                    "查看或设置界面语言 (zh | en | system)",
                    "Show or save language (zh|en|system)",
                ),
                color,
            ));
            lines.push(String::new());
            lines.push(heading(lang.pick("全局选项", "Global Options"), color));
            lines.push(row(
                "--json",
                lang.pick(
                    "输出确定性机器可读 JSON",
                    "Emit deterministic machine-readable JSON",
                ),
                color,
            ));
            lines.push(row(
                "--lang <mode>",
                lang.pick(
                    "单次覆盖语言 (zh | en | system)",
                    "Override language (zh | en | system)",
                ),
                color,
            ));
            lines.push(row(
                "-j, --jobs <N>",
                lang.pick(
                    "并发线程数 (0=自动多核, 1=串行一致)",
                    "Worker threads (0=auto, 1=serial)",
                ),
                color,
            ));
            lines.push(row(
                "-V, --version",
                lang.pick("显示版本号", "Print version"),
                color,
            ));
            lines.push(row(
                "-h, --help",
                lang.pick("显示帮助信息", "Show help message"),
                color,
            ));
            lines.push(String::new());
            lines.push(heading(lang.pick("退出码", "Exit Codes"), color));
            lines.push(row("0", lang.pick("命令成功", "Succeeded"), color));
            lines.push(row(
                "1",
                lang.pick("运行失败或参数错误", "Failed or invalid arguments"),
                color,
            ));
            lines.push(row(
                "130",
                lang.pick("收到 Ctrl+C 中断信号", "Interrupted by SIGINT"),
                color,
            ));
            lines.push(String::new());
            lines.push(heading(lang.pick("文档与源码", "Docs & Source"), color));
            lines.push("    https://github.com/iyowei/clis/tree/main/packages/msh".into());
        }
        HelpTopic::Inspect => {
            lines.push(format!(
                "  {}  {}",
                capsule(color),
                paint(
                    lang.pick(
                        "inspect — STL 流形与悬垂体检",
                        "inspect - STL Manifold & Overhang"
                    ),
                    "1",
                    color
                )
            ));
            lines.push(rule(color));
            lines.push(String::new());
            lines.push(heading(lang.pick("用法", "Usage"), color));
            lines.push("    msh inspect <file.stl> [--overhang] [--quantize 1e-4] [--json]".into());
        }
        HelpTopic::Repair => {
            lines.push(format!(
                "  {}  {}",
                capsule(color),
                paint(
                    lang.pick(
                        "repair — 网格净化与双边光顺",
                        "repair - Mesh Clean & Fairing"
                    ),
                    "1",
                    color
                )
            ));
            lines.push(rule(color));
            lines.push(String::new());
            lines.push(heading(lang.pick("用法", "Usage"), color));
            lines.push("    msh repair <in.stl> [-o <out.stl>] [--min-ratio 0.05]".into());
            lines.push("                        [--inpaint] [--fair] [--json]".into());
        }
        HelpTopic::Wall => {
            lines.push(format!(
                "  {}  {}",
                capsule(color),
                paint(
                    lang.pick("wall — 3D BVH 壁厚扫描", "wall - 3D BVH Wall Thickness"),
                    "1",
                    color
                )
            ));
            lines.push(rule(color));
            lines.push(String::new());
            lines.push(heading(lang.pick("用法", "Usage"), color));
            lines.push("    msh wall <file.stl> [--samples 4000] [--eps 0.02] [--json]".into());
        }
        HelpTopic::Clearance => {
            lines.push(format!(
                "  {}  {}",
                capsule(color),
                paint(
                    lang.pick(
                        "clearance — 双 BVH 网格间隙校验",
                        "clearance - Dual-BVH Mesh Clearance"
                    ),
                    "1",
                    color
                )
            ));
            lines.push(rule(color));
            lines.push(String::new());
            lines.push(heading(lang.pick("用法", "Usage"), color));
            lines.push("    msh clearance <a.stl> <b.stl> [--threshold 0.2] [--json]".into());
        }
        HelpTopic::Sdf => {
            lines.push(format!(
                "  {}  {}",
                capsule(color),
                paint(
                    lang.pick(
                        "sdf — 有符号距离场与 6-DOF 配准",
                        "sdf - Exact BVH SDF & Best-Fit"
                    ),
                    "1",
                    color
                )
            ));
            lines.push(rule(color));
            lines.push(String::new());
            lines.push(heading(lang.pick("用法", "Usage"), color));
            lines.push("    msh sdf <ref.stl> -i <pts.json|-> [--bestfit] [--json]".into());
        }
        HelpTopic::Fit => {
            lines.push(format!(
                "  {}  {}",
                capsule(color),
                paint(
                    lang.pick("fit — 鲁棒几何拟合", "fit - Robust Geometric Fitting"),
                    "1",
                    color
                )
            ));
            lines.push(rule(color));
            lines.push(String::new());
            lines.push(heading(lang.pick("用法", "Usage"), color));
            lines.push("    msh fit <circle|axis|sector-circle> -i <spec.json|-> [--json]".into());
        }
        HelpTopic::Align => {
            lines.push(format!(
                "  {}  {}",
                capsule(color),
                paint(
                    lang.pick(
                        "align — RANSAC 平面与 ICP 配准",
                        "align - RANSAC & ICP Registration"
                    ),
                    "1",
                    color
                )
            ));
            lines.push(rule(color));
            lines.push(String::new());
            lines.push(heading(lang.pick("用法", "Usage"), color));
            lines.push("    msh align <ransac|icp> -i <spec.json|-> [--json]".into());
        }
        HelpTopic::Svg => {
            lines.push(format!(
                "  {}  {}",
                capsule(color),
                paint(
                    lang.pick(
                        "svg — 工程矢量 SVG 与规范 JSON",
                        "svg - CAD Vector SVG & Canonical JSON"
                    ),
                    "1",
                    color
                )
            ));
            lines.push(rule(color));
            lines.push(String::new());
            lines.push(heading(lang.pick("用法", "Usage"), color));
            lines.push("    msh svg <section|panorama|comparison|canonical-json>".into());
            lines.push("            -i <spec.json|-> [-o <out>] [--json]".into());
        }
        HelpTopic::Serve => {
            lines.push(format!(
                "  {}  {}",
                capsule(color),
                paint(
                    lang.pick(
                        "serve — 持久二进制+JSON RPC 服务",
                        "serve - Persistent Binary RPC Server"
                    ),
                    "1",
                    color
                )
            ));
            lines.push(rule(color));
            lines.push(String::new());
            lines.push(heading(lang.pick("用法", "Usage"), color));
            lines.push("    msh serve [-j <N>]".into());
        }
        HelpTopic::Doctor => {
            lines.push(format!(
                "  {}  {}",
                capsule(color),
                paint(
                    lang.pick("doctor — 环境诊断", "doctor - Environment Health"),
                    "1",
                    color
                )
            ));
            lines.push(rule(color));
            lines.push(String::new());
            lines.push(heading(lang.pick("用法", "Usage"), color));
            lines.push("    msh doctor [--json]".into());
        }
        HelpTopic::Cache => {
            lines.push(format!(
                "  {}  {}",
                capsule(color),
                paint(
                    lang.pick(
                        "cache — 缓存有效期与空间管理",
                        "cache - TTL & Storage Governance"
                    ),
                    "1",
                    color
                )
            ));
            lines.push(rule(color));
            lines.push(String::new());
            lines.push(heading(lang.pick("用法", "Usage"), color));
            lines.push("    msh cache [status]".into());
            lines.push("    msh cache ttl [30m|12h|7d|never|default]".into());
            lines.push("    msh cache max-size [256MB|1GB|unlimited|default]".into());
            lines.push("    msh cache clean [--expired-only]".into());
        }
        HelpTopic::Lang => {
            lines.push(format!(
                "  {}  {}",
                capsule(color),
                paint(
                    lang.pick("lang — 语言偏好设置", "lang - Language Preference"),
                    "1",
                    color
                )
            ));
            lines.push(rule(color));
            lines.push(String::new());
            lines.push(heading(lang.pick("用法", "Usage"), color));
            lines.push("    msh lang [zh | en | system] [--json]".into());
            lines.push(String::new());
            lines.push(heading(lang.pick("退出码", "Exit Codes"), color));
            lines.push(row("0", lang.pick("命令成功", "Succeeded"), color));
            lines.push(row(
                "1",
                lang.pick("运行失败或参数错误", "Failed or invalid arguments"),
                color,
            ));
        }
    }
    lines.push(String::new());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::ui::display_width;

    #[test]
    fn all_help_pages_fit_80_columns() {
        for topic in [
            HelpTopic::Root,
            HelpTopic::Inspect,
            HelpTopic::Repair,
            HelpTopic::Wall,
            HelpTopic::Clearance,
            HelpTopic::Sdf,
            HelpTopic::Fit,
            HelpTopic::Align,
            HelpTopic::Svg,
            HelpTopic::Serve,
            HelpTopic::Doctor,
            HelpTopic::Cache,
            HelpTopic::Lang,
        ] {
            for lang in [Lang::Zh, Lang::En] {
                let text = render_help(topic, lang, false);
                for line in text.lines() {
                    if line.trim_start().starts_with("https://") {
                        continue;
                    }
                    assert!(
                        display_width(line) <= 80,
                        "help line exceeds 80 cols ({:?}/{:?}): {line}",
                        topic,
                        lang
                    );
                }
            }
        }
    }
}
