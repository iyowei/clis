//! `fan-cli`-style single-axis East-Asian aligned bilingual help renderer (`zh` / `en`).
//!
//! Strictly satisfies every `clis` cross-CLI contract rule:
//! - Capsule badge header (`▍ M3F `) + <= 2 non-empty lines before the 76-col divider
//! - Single-axis `desc_col` computed via East-Asian display width (`CJK = 2`, `ASCII = 1`)
//! - Every non-URL line strictly `<= 80` display columns
//! - Zero soft-wrapped continuation lines (`^ {8,}\S`)
//! - Zero ANSI escapes when `color == false` (`NO_COLOR=1` / `TERM=dumb` / `--json`)
//! - Zero CJK characters under `--lang en`
//! - Human-readable wording (zero raw Rust attributes or internal phase jargon)

use crate::cli::ui::{
    BANNER, BAR_BLOCK, HELP_RULE, align_help_row, compute_help_desc_col, paint, section_heading,
};
use crate::i18n::Lang;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const DOCS_URL: &str = "https://github.com/iyowei/clis/tree/main/packages/m3f";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpTopic {
    Root,
    Hardware,
    Lan,
    Audit,
    Build,
    Send,
    Print,
    Watch,
    Interop,
    Roundtrip,
    Receipt,
    Solve,
    Record,
    Materials,
    Cache,
    Doctor,
    Lang,
}

struct Row {
    left: &'static str,
    arg: Option<&'static str>,
    desc: &'static str,
    tone: Tone,
}

#[derive(Clone, Copy)]
enum Tone {
    Command,
    Flag,
    Example,
    Note,
    Green,
    Yellow,
    Red,
}

struct HelpPage {
    badge: &'static str,
    subtitle: &'static str,
    summary: &'static str,
    usage: &'static [&'static str],
    commands: &'static [Row],
    options: &'static [Row],
    examples: &'static [Row],
    notes: &'static [Row],
    exits: &'static [Row],
}

fn format_row(row: &Row, desc_col: usize, color: bool) -> String {
    let plain = match row.arg {
        Some(a) => format!("{} {a}", row.left),
        None => row.left.to_string(),
    };
    let styled_left = match row.tone {
        Tone::Command => match row.left.split_once(' ') {
            Some((head, tail)) => {
                format!("{} {}", paint(head, "1", color), paint(tail, "2", color))
            }
            None => paint(row.left, "1", color),
        },
        Tone::Flag => match row.arg {
            Some(a) => format!("{} {}", paint(row.left, "36", color), paint(a, "2", color)),
            None => paint(row.left, "36", color),
        },
        Tone::Example => match row.arg {
            Some(a) => format!("{} {}", paint(row.left, "1", color), paint(a, "36", color)),
            None => paint(row.left, "1", color),
        },
        Tone::Note => paint(row.left, "1", color),
        Tone::Green => paint(row.left, "1;32", color),
        Tone::Yellow => paint(row.left, "1;33", color),
        Tone::Red => paint(row.left, "1;31", color),
    };
    let styled_desc = paint(row.desc, "2", color);
    align_help_row(&styled_left, &plain, &styled_desc, desc_col)
}

fn render_page(page: &HelpPage, lang: Lang, color: bool) -> String {
    let mut all_labels: Vec<String> = Vec::new();
    for group in [
        page.commands,
        page.options,
        page.examples,
        page.notes,
        page.exits,
    ] {
        for r in group {
            match r.arg {
                Some(a) => all_labels.push(format!("{} {a}", r.left)),
                None => all_labels.push(r.left.to_string()),
            }
        }
    }
    let refs: Vec<&str> = all_labels.iter().map(String::as_str).collect();
    let desc_col = compute_help_desc_col(&refs);

    let badge_text = format!("{BAR_BLOCK} {} ", page.badge);
    let mut lines = Vec::new();
    lines.push(String::new());
    lines.push(format!(
        "  {}  {}",
        paint(&badge_text, "1;7", color),
        paint(page.subtitle, "1", color)
    ));
    lines.push(format!("  {}", paint(page.summary, "2", color)));
    lines.push(format!("  {}", paint(HELP_RULE, "2", color)));
    lines.push(String::new());

    lines.push(section_heading(lang.pick("用法", "Usage"), color));
    for u in page.usage {
        if let Some((bin, rest)) = u.split_once(' ') {
            lines.push(format!(
                "    {} {}",
                paint(bin, "1", color),
                paint(rest, "2", color)
            ));
        } else {
            lines.push(format!("    {}", paint(u, "1", color)));
        }
    }
    lines.push(String::new());

    if !page.commands.is_empty() {
        lines.push(section_heading(lang.pick("子命令", "Commands"), color));
        for r in page.commands {
            lines.push(format_row(r, desc_col, color));
        }
        lines.push(String::new());
    }

    if !page.options.is_empty() {
        lines.push(section_heading(lang.pick("选项", "Options"), color));
        for r in page.options {
            lines.push(format_row(r, desc_col, color));
        }
        lines.push(String::new());
    }

    if !page.examples.is_empty() {
        lines.push(section_heading(lang.pick("示例", "Examples"), color));
        for r in page.examples {
            lines.push(format_row(r, desc_col, color));
        }
        lines.push(String::new());
    }

    if !page.notes.is_empty() {
        lines.push(section_heading(
            lang.pick("环境与配置", "Config & Behavior"),
            color,
        ));
        for r in page.notes {
            lines.push(format_row(r, desc_col, color));
        }
        lines.push(String::new());
    }

    lines.push(section_heading(lang.pick("退出码", "Exit Codes"), color));
    for r in page.exits {
        lines.push(format_row(r, desc_col, color));
    }
    lines.push(String::new());

    lines.push(section_heading(
        lang.pick("文档与源码", "Docs & Source"),
        color,
    ));
    lines.push(format!("    {}", paint(DOCS_URL, "36", color)));
    lines.push(String::new());

    lines.join("\n")
}

/// Render help page with automatic plain text (when `color == false`) or `fan-cli` styling.
#[must_use]
pub fn render_help_styled(topic: HelpTopic, lang: Lang, color: bool) -> String {
    let page = match (topic, lang) {
        (HelpTopic::Root, Lang::Zh) => HelpPage {
            badge: BANNER,
            subtitle: "3MF 建模生成、规范校验与打印工艺体检",
            summary: "分析模型并生成双端兼容 3MF, 同时揪出文件规范、流形与打印工艺隐患。",
            usage: &["m3f <子命令> [参数] [选项]", "m3f <子命令> --help"],
            commands: &[
                Row {
                    left: "setup / init",
                    arg: None,
                    desc: "弹出配置窗体设置或更新硬件与前置参数",
                    tone: Tone::Command,
                },
                Row {
                    left: "hardware [动作]",
                    arg: None,
                    desc: "查看内置硬件精确参数库或切换已存机型配置",
                    tone: Tone::Command,
                },
                Row {
                    left: "audit <3mf...>",
                    arg: None,
                    desc: "全面检查 3MF 工艺、物理与规范 (支持多文件并行)",
                    tone: Tone::Command,
                },
                Row {
                    left: "build <model...>",
                    arg: None,
                    desc: "分析 STL/STEP/3MF 并按硬件与最优工艺生成 3MF",
                    tone: Tone::Command,
                },
                Row {
                    left: "print <3mf>",
                    arg: None,
                    desc: "体检→无头切片→局域网直连或 Connect 直接开打",
                    tone: Tone::Command,
                },
                Row {
                    left: "send <3mf>",
                    arg: None,
                    desc: "校验并经纯 Rust FTPS 990 上传至打印机存储",
                    tone: Tone::Command,
                },
                Row {
                    left: "watch",
                    arg: None,
                    desc: "经 MQTTS 8883 实时监视进度、温控与 AMS 槽位",
                    tone: Tone::Command,
                },
                Row {
                    left: "lan [动作]",
                    arg: None,
                    desc: "配置/测试/清理局域网打印机凭据 (0600 隔离)",
                    tone: Tone::Command,
                },
                Row {
                    left: "interop <3mf...>",
                    arg: None,
                    desc: "检查 3MF 文件规范与流形 (Shapr3D / Bambu 互通)",
                    tone: Tone::Command,
                },
                Row {
                    left: "roundtrip <3mf>",
                    arg: None,
                    desc: "验证 Bambu Studio 切片配置打开再导出零漂移",
                    tone: Tone::Command,
                },
                Row {
                    left: "receipt verify",
                    arg: None,
                    desc: "核对切片回执与目标 3MF 文件指纹一致性",
                    tone: Tone::Command,
                },
                Row {
                    left: "solve <solver>",
                    arg: None,
                    desc: "计算 FDM 热力学、流量、悬垂、翘曲与层间结合",
                    tone: Tone::Command,
                },
                Row {
                    left: "record [选项]",
                    arg: None,
                    desc: "登记耗材烘干、流量/PA 校准与车间环境记录",
                    tone: Tone::Command,
                },
                Row {
                    left: "materials",
                    arg: None,
                    desc: "查看内置耗材物理参数、热床与实库耗材清单",
                    tone: Tone::Command,
                },
                Row {
                    left: "cache [动作]",
                    arg: None,
                    desc: "查看缓存占用、修改有效期 (ttl) 或一键清理",
                    tone: Tone::Command,
                },
                Row {
                    left: "doctor",
                    arg: None,
                    desc: "诊断运行环境、缓存策略与 Bambu 切片器状态",
                    tone: Tone::Command,
                },
                Row {
                    left: "lang [模式]",
                    arg: None,
                    desc: "查看或设置界面语言 (zh | en | system)",
                    tone: Tone::Command,
                },
            ],
            options: &[
                Row {
                    left: "--json",
                    arg: None,
                    desc: "输出确定性机器可读 JSON (供脚本与代理调用)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--lang",
                    arg: Some("<mode>"),
                    desc: "单次覆盖界面语言 (zh | en | system)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "-j, --jobs",
                    arg: Some("<N>"),
                    desc: "并发线程数 (0=自动榨满多核, 1=串行一致)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "-V, --version",
                    arg: None,
                    desc: "显示版本号",
                    tone: Tone::Flag,
                },
                Row {
                    left: "-h, --help",
                    arg: None,
                    desc: "显示帮助 (m3f <子命令> --help 查看详情)",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f audit",
                    arg: Some("a.3mf"),
                    desc: "打印前体检 (自动提示缺项与工艺问题)",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f build",
                    arg: Some("a.stl -o b.3mf"),
                    desc: "分析模型并用最优工艺生成双端 3MF",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f interop",
                    arg: Some("*.3mf"),
                    desc: "批量核查 Shapr3D 与 Bambu 文件互通",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f cache ttl",
                    arg: Some("14d"),
                    desc: "将切片缓存有效期改为 14 天",
                    tone: Tone::Example,
                },
            ],
            notes: &[
                Row {
                    left: "黑白互证",
                    arg: None,
                    desc: "build 生成 3MF 后自动严检, 绝不输出坏文件",
                    tone: Tone::Note,
                },
                Row {
                    left: "缓存治理",
                    arg: None,
                    desc: "默认 7 天过期 + 512 MB 上限 (m3f cache ttl)",
                    tone: Tone::Note,
                },
                Row {
                    left: "多核并行",
                    arg: None,
                    desc: "多文件/多网格/多盘并行, 串并行逐字节一致",
                    tone: Tone::Note,
                },
            ],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "检查通过或命令成功",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "检出问题或参数错误",
                    tone: Tone::Red,
                },
                Row {
                    left: "2",
                    arg: None,
                    desc: "未校准试打放行 (允许继续但建议校准)",
                    tone: Tone::Yellow,
                },
                Row {
                    left: "3",
                    arg: None,
                    desc: "缺少前置打印前提 (如烘干/校准/机箱状态)",
                    tone: Tone::Yellow,
                },
                Row {
                    left: "4",
                    arg: None,
                    desc: "未找到 Bambu Studio 切片器或切片失败",
                    tone: Tone::Red,
                },
                Row {
                    left: "130",
                    arg: None,
                    desc: "收到 Ctrl+C 中断信号",
                    tone: Tone::Note,
                },
            ],
        },
        (HelpTopic::Root, Lang::En) => HelpPage {
            badge: BANNER,
            subtitle: "3MF Generator, Spec Validator & Print Process Auditor",
            summary: "Analyze models into dual-compatible 3MFs and catch spec or print defects.",
            usage: &["m3f <command> [args] [options]", "m3f <command> --help"],
            commands: &[
                Row {
                    left: "setup / init",
                    arg: None,
                    desc: "Open popup form to configure or update hardware",
                    tone: Tone::Command,
                },
                Row {
                    left: "hardware [act]",
                    arg: None,
                    desc: "Inspect verified hardware catalog & profiles",
                    tone: Tone::Command,
                },
                Row {
                    left: "audit <3mf...>",
                    arg: None,
                    desc: "Audit process, physics & spec (multi-file)",
                    tone: Tone::Command,
                },
                Row {
                    left: "build <model...>",
                    arg: None,
                    desc: "Analyze STL/STEP/3MF & emit dual-compat 3MF",
                    tone: Tone::Command,
                },
                Row {
                    left: "print <3mf>",
                    arg: None,
                    desc: "Audit, headless slice & print (lan|connect)",
                    tone: Tone::Command,
                },
                Row {
                    left: "send <3mf>",
                    arg: None,
                    desc: "Audit & upload .gcode.3mf via FTPS 990",
                    tone: Tone::Command,
                },
                Row {
                    left: "watch",
                    arg: None,
                    desc: "Monitor live temps, layer & AMS via MQTTS",
                    tone: Tone::Command,
                },
                Row {
                    left: "lan [action]",
                    arg: None,
                    desc: "Configure or test LAN printer credentials",
                    tone: Tone::Command,
                },
                Row {
                    left: "interop <3mf...>",
                    arg: None,
                    desc: "Validate 3MF spec & manifold (Shapr3D/Bambu)",
                    tone: Tone::Command,
                },
                Row {
                    left: "roundtrip <3mf>",
                    arg: None,
                    desc: "Verify zero config drift via Bambu Studio",
                    tone: Tone::Command,
                },
                Row {
                    left: "receipt verify",
                    arg: None,
                    desc: "Verify a slice receipt against a 3MF",
                    tone: Tone::Command,
                },
                Row {
                    left: "solve <solver>",
                    arg: None,
                    desc: "Compute FDM thermal, flow, warp & adhesion",
                    tone: Tone::Command,
                },
                Row {
                    left: "record [opts]",
                    arg: None,
                    desc: "Log filament drying, calibration & shop",
                    tone: Tone::Command,
                },
                Row {
                    left: "materials",
                    arg: None,
                    desc: "List built-in material specs, plates & stock",
                    tone: Tone::Command,
                },
                Row {
                    left: "cache [action]",
                    arg: None,
                    desc: "Inspect cache usage, tune TTL, or clean",
                    tone: Tone::Command,
                },
                Row {
                    left: "doctor",
                    arg: None,
                    desc: "Check runtime health, cache policy & slicer",
                    tone: Tone::Command,
                },
                Row {
                    left: "lang [mode]",
                    arg: None,
                    desc: "Show or save display language (zh|en|system)",
                    tone: Tone::Command,
                },
            ],
            options: &[
                Row {
                    left: "--json",
                    arg: None,
                    desc: "Emit deterministic machine-readable JSON",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--lang",
                    arg: Some("<mode>"),
                    desc: "Override display language (zh | en | system)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "-j, --jobs",
                    arg: Some("<N>"),
                    desc: "Worker threads (0=auto multi-core, 1=serial)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "-V, --version",
                    arg: None,
                    desc: "Print version",
                    tone: Tone::Flag,
                },
                Row {
                    left: "-h, --help",
                    arg: None,
                    desc: "Show help (m3f <command> --help for details)",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f audit",
                    arg: Some("a.3mf"),
                    desc: "Run preflight & process audit on a 3MF",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f build",
                    arg: Some("a.stl -o b.3mf"),
                    desc: "Analyze STL & generate optimal 3MF",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f interop",
                    arg: Some("*.3mf"),
                    desc: "Batch-check Shapr3D & Bambu spec compliance",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f cache ttl",
                    arg: Some("14d"),
                    desc: "Change cache expiration to 14 days",
                    tone: Tone::Example,
                },
            ],
            notes: &[
                Row {
                    left: "Generate+Check",
                    arg: None,
                    desc: "build self-verifies interop before writing",
                    tone: Tone::Note,
                },
                Row {
                    left: "Bounded Cache",
                    arg: None,
                    desc: "7d TTL + 512 MB cap; tune via cache ttl",
                    tone: Tone::Note,
                },
                Row {
                    left: "Multi-Core",
                    arg: None,
                    desc: "Parallel files, meshes & plates (-j 0 == -j 1)",
                    tone: Tone::Note,
                },
            ],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "Passed or succeeded",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "Defects found or invalid arguments",
                    tone: Tone::Red,
                },
                Row {
                    left: "2",
                    arg: None,
                    desc: "Provisional trial pass (uncalibrated filament)",
                    tone: Tone::Yellow,
                },
                Row {
                    left: "3",
                    arg: None,
                    desc: "Missing physical prerequisites (dry/cal/enclosure)",
                    tone: Tone::Yellow,
                },
                Row {
                    left: "4",
                    arg: None,
                    desc: "Bambu Studio slicer missing or slicing failed",
                    tone: Tone::Red,
                },
                Row {
                    left: "130",
                    arg: None,
                    desc: "Interrupted by Ctrl+C (SIGINT)",
                    tone: Tone::Note,
                },
            ],
        },
        (HelpTopic::Audit, Lang::Zh) => HelpPage {
            badge: "M3F AUDIT",
            subtitle: "3MF 工艺、物理与规范全面体检",
            summary: "检查 3MF 文件规范、热力学/流变/翘曲风险, 可选调用 Bambu 切片器实切验证。",
            usage: &["m3f audit <file.3mf...> [选项]"],
            commands: &[],
            options: &[
                Row {
                    left: "--track",
                    arg: Some("<mode>"),
                    desc: "检查模式: universal (默认打前体检) 或 production",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--package",
                    arg: Some("<name>"),
                    desc: "按项目名加载对应严格生产策略",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--profile",
                    arg: Some("<name>"),
                    desc: "档位: draft|production|precision_cf|mechanical",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--with-cli",
                    arg: None,
                    desc: "调用本机 Bambu Studio 执行真实切片 G-code 检查",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--roundtrip",
                    arg: None,
                    desc: "附加检查 Bambu Studio 配置往返零漂移",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--plates",
                    arg: Some("<1,2>"),
                    desc: "仅实切指定盘号 (逗号分隔)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--enclosure",
                    arg: Some("<st>"),
                    desc: "机箱状态 (door_open_or_lid_vented 等)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--intent",
                    arg: Some("<mode>"),
                    desc: "打印用途 (prototype_fit_test / functional)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--ironing-scenario",
                    arg: Some("<s >"),
                    desc: "熨烫场景: slide | seal | cosmetic_flat",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--allow-uncalibrated-trial",
                    arg: None,
                    desc: "允许未校准耗材按试打放行 (退出码 2)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--context",
                    arg: Some("<path>"),
                    desc: "指定打印前置账本 JSON 路径",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--policy-json",
                    arg: Some("<p>"),
                    desc: "加载自定义审计策略 JSON",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--ambient-json",
                    arg: Some("<p>"),
                    desc: "加载自定义温湿度环境 JSON",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--offline",
                    arg: None,
                    desc: "禁用在线天气探测 (使用 23C / 45% 标态)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--no-cache",
                    arg: None,
                    desc: "跳过本次切片缓存强制重切",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--cache-ttl",
                    arg: Some("<dur>"),
                    desc: "单次覆盖缓存有效期 (如 12h, 3d, never)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--slicer-bin",
                    arg: Some("<p>"),
                    desc: "显式指定 Bambu Studio 可执行文件路径",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--write-receipt",
                    arg: Some("<p>"),
                    desc: "写出切片审计回执 JSON (需配合 --with-cli)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "-j, --jobs",
                    arg: Some("<N>"),
                    desc: "并发线程数 (0=自动, 1=串行)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "输出确定性 JSON",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f audit",
                    arg: Some("a.3mf --offline"),
                    desc: "离线执行单文件打前体检",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f audit",
                    arg: Some("*.3mf -j 0"),
                    desc: "多核并行批量审计多个 3MF 文件",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f audit",
                    arg: Some("a.3mf --with-cli"),
                    desc: "包含 Bambu 真实切片 G-code 深度验证",
                    tone: Tone::Example,
                },
            ],
            notes: &[],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "体检通过",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "检出问题或参数错误",
                    tone: Tone::Red,
                },
                Row {
                    left: "2",
                    arg: None,
                    desc: "未校准试打放行",
                    tone: Tone::Yellow,
                },
                Row {
                    left: "3",
                    arg: None,
                    desc: "缺少前置打印前提",
                    tone: Tone::Yellow,
                },
                Row {
                    left: "4",
                    arg: None,
                    desc: "缺少 Bambu Studio 切片器或切片失败",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Audit, Lang::En) => HelpPage {
            badge: "M3F AUDIT",
            subtitle: "Full 3MF Process, Physics & Spec Audit",
            summary: "Inspect 3MF spec, physics & layout; optionally run real Bambu slicing.",
            usage: &["m3f audit <file.3mf...> [options]"],
            commands: &[],
            options: &[
                Row {
                    left: "--track",
                    arg: Some("<mode>"),
                    desc: "universal (default preflight) or production",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--package",
                    arg: Some("<name>"),
                    desc: "Apply named production package policy",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--profile",
                    arg: Some("<name>"),
                    desc: "draft|production|precision_cf|mechanical_fit",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--with-cli",
                    arg: None,
                    desc: "Run real Bambu Studio G-code verification",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--roundtrip",
                    arg: None,
                    desc: "Verify zero config drift via Bambu Studio",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--plates",
                    arg: Some("<1,2>"),
                    desc: "Comma-separated 1-based plate IDs to slice",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--enclosure",
                    arg: Some("<st>"),
                    desc: "Enclosure state (door_open_or_lid_vented etc.)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--intent",
                    arg: Some("<mode>"),
                    desc: "Service intent (prototype_fit_test / indoor)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--ironing-scenario",
                    arg: Some("<s >"),
                    desc: "Ironing scenario: slide | seal | cosmetic_flat",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--allow-uncalibrated-trial",
                    arg: None,
                    desc: "Allow provisional trial pass (exit code 2)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--context",
                    arg: Some("<path>"),
                    desc: "Print-readiness ledger JSON path",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--policy-json",
                    arg: Some("<p>"),
                    desc: "Custom audit policy JSON override",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--ambient-json",
                    arg: Some("<p>"),
                    desc: "Custom ambient temperature/humidity JSON",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--offline",
                    arg: None,
                    desc: "Disable live weather lookup (23C / 45% RH)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--no-cache",
                    arg: None,
                    desc: "Bypass slice cache for this run",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--cache-ttl",
                    arg: Some("<dur>"),
                    desc: "Override cache TTL for this run (e.g. 12h, 3d)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--slicer-bin",
                    arg: Some("<p>"),
                    desc: "Explicit Bambu Studio executable path",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--write-receipt",
                    arg: Some("<p>"),
                    desc: "Write slice_audit.json receipt (--with-cli)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "-j, --jobs",
                    arg: Some("<N>"),
                    desc: "Worker threads (0=auto, 1=serial)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "Emit deterministic JSON output",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f audit",
                    arg: Some("a.3mf --offline"),
                    desc: "Run offline preflight audit on a 3MF",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f audit",
                    arg: Some("*.3mf -j 0"),
                    desc: "Audit multiple 3MF files in parallel",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f audit",
                    arg: Some("a.3mf --with-cli"),
                    desc: "Include real Bambu Studio G-code checks",
                    tone: Tone::Example,
                },
            ],
            notes: &[],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "Audit passed",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "Defects found or invalid arguments",
                    tone: Tone::Red,
                },
                Row {
                    left: "2",
                    arg: None,
                    desc: "Provisional trial pass",
                    tone: Tone::Yellow,
                },
                Row {
                    left: "3",
                    arg: None,
                    desc: "Missing physical prerequisites",
                    tone: Tone::Yellow,
                },
                Row {
                    left: "4",
                    arg: None,
                    desc: "Bambu Studio slicer missing or failed",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Build, Lang::Zh) => HelpPage {
            badge: "M3F BUILD",
            subtitle: "分析模型几何并生成最优工艺 3MF",
            summary: "扫描 STL/STEP/3MF 风险并按硬件能力推导最优工艺生成双端 3MF。",
            usage: &[
                "m3f build <model.stl|step|3mf...> -o <out.bambu.3mf> [选项]",
                "m3f build --manifest <spec.json> -o <out.bambu.3mf>",
            ],
            commands: &[],
            options: &[
                Row {
                    left: "-o, --output",
                    arg: Some("<path>"),
                    desc: "输出的 .bambu.3mf 路径 (--dry-run 时可省略)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--printer",
                    arg: Some("<id>"),
                    desc: "打印机型号 ID (如 bambu_p2s / bambu_a1_mini)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--hotend",
                    arg: Some("<id>"),
                    desc: "热端/喷嘴 ID (如 bambu_tungsten_carbide_04)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--plate",
                    arg: Some("<id>"),
                    desc: "打印板 ID (如 engineering_plate / textured_pei)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--profile",
                    arg: Some("<name>"),
                    desc: "选用已保存的命名硬件配置 (m3f hardware show)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--step-tolerance",
                    arg: Some("<mm>"),
                    desc: "STEP 曲面离散弦高容差 mm (默认 0.025)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--manifest",
                    arg: Some("<json>"),
                    desc: "多件/自定义位姿与 LCR 构建清单 JSON",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--material",
                    arg: Some("<id>"),
                    desc: "耗材类型 (默认 PETG-CF; 支持 PLA/PETG/ABS/PA)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--stock",
                    arg: Some("<key>"),
                    desc: "按实库耗材键选择 (如 titan_gray_petg_cf)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--bed-type",
                    arg: Some("<name>"),
                    desc: "热床面板 (默认 Engineering Plate)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--nozzle",
                    arg: Some("<mm>"),
                    desc: "喷嘴直径 mm (默认 0.4)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--layer-height",
                    arg: Some("<mm>"),
                    desc: "层高 mm (默认 0.20)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--wall-loops",
                    arg: Some("<N>"),
                    desc: "壁层圈数 (默认按材料自动推导)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--infill",
                    arg: Some("<pct>"),
                    desc: "填充率 % (默认 20)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--infill-pattern",
                    arg: Some("<p>"),
                    desc: "填充图案 (默认 gyroid)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--project-tag",
                    arg: Some("<t>"),
                    desc: "独立项目短预设前缀 (防止污染全局预设)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--title",
                    arg: Some("<text>"),
                    desc: "写入 3MF 元数据的工程标题",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--template",
                    arg: Some("<3mf>"),
                    desc: "可选 Bambu 基准模板 3MF (不传用内置基线)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--plate-size",
                    arg: Some("<WxD>"),
                    desc: "热床尺寸 mm (默认 256x256)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--support",
                    arg: Some("<mode>"),
                    desc: "支撑策略: auto (默认) | on | off",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--no-auto-brim",
                    arg: None,
                    desc: "关闭按翘曲/倾覆风险自动加局部裙边",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--dry-run",
                    arg: None,
                    desc: "仅分析几何并展示工艺方案, 不写盘",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "输出确定性 JSON",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f build",
                    arg: Some("a.stl -o a.3mf"),
                    desc: "用默认 PETG-CF 最优工艺生成双端 3MF",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f build",
                    arg: Some("a.stl --dry-run"),
                    desc: "先分析几何风险与推荐工艺方案",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f build",
                    arg: Some("old.3mf -o b.3mf"),
                    desc: "重打包外部 3MF 以修复 Shapr3D 兼容",
                    tone: Tone::Example,
                },
            ],
            notes: &[
                Row {
                    left: "双端兼容",
                    arg: None,
                    desc: "严格 3MF 1.3 + Production, Shapr3D/Bambu 直开",
                    tone: Tone::Note,
                },
                Row {
                    left: "生成即自检",
                    arg: None,
                    desc: "落盘前自动运行 interop, 失败拒绝写出坏文件",
                    tone: Tone::Note,
                },
            ],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "分析或生成完成且通过自检",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "输入非法、几何越界或自检未通过",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Build, Lang::En) => HelpPage {
            badge: "M3F BUILD",
            subtitle: "Analyze Geometry & Generate Optimal 3MF",
            summary: "Scan STL/STEP/3MF risks & emit optimal hardware-aware 3MF.",
            usage: &[
                "m3f build <model.stl|step|3mf...> -o <out.bambu.3mf> [options]",
                "m3f build --manifest <spec.json> -o <out.bambu.3mf>",
            ],
            commands: &[],
            options: &[
                Row {
                    left: "-o, --output",
                    arg: Some("<path>"),
                    desc: "Output 3MF path (optional with --dry-run)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--printer",
                    arg: Some("<id>"),
                    desc: "Printer ID (e.g. bambu_p2s, bambu_a1_mini)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--hotend",
                    arg: Some("<id>"),
                    desc: "Hotend ID (e.g. bambu_tungsten_carbide_04)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--plate",
                    arg: Some("<id>"),
                    desc: "Build plate ID (e.g. engineering_plate)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--profile",
                    arg: Some("<name>"),
                    desc: "Saved hardware profile (m3f hardware show)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--step-tolerance",
                    arg: Some("<mm>"),
                    desc: "STEP tessellation chord tolerance mm (0.025)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--manifest",
                    arg: Some("<json>"),
                    desc: "Multi-part / custom pose & LCR manifest JSON",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--material",
                    arg: Some("<id>"),
                    desc: "Material ID (default PETG-CF; PLA/PETG/ABS/PA)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--stock",
                    arg: Some("<key>"),
                    desc: "Stock spool key (e.g. titan_gray_petg_cf)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--bed-type",
                    arg: Some("<name>"),
                    desc: "Build plate (default Engineering Plate)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--nozzle",
                    arg: Some("<mm>"),
                    desc: "Nozzle diameter mm (default 0.4)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--layer-height",
                    arg: Some("<mm>"),
                    desc: "Layer height mm (default 0.20)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--wall-loops",
                    arg: Some("<N>"),
                    desc: "Wall loop count (auto-derived by default)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--infill",
                    arg: Some("<pct>"),
                    desc: "Infill percentage (default 20)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--infill-pattern",
                    arg: Some("<p>"),
                    desc: "Infill pattern (default gyroid)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--project-tag",
                    arg: Some("<t>"),
                    desc: "Short isolated project preset prefix",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--title",
                    arg: Some("<text>"),
                    desc: "Project title stored in 3MF metadata",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--template",
                    arg: Some("<3mf>"),
                    desc: "Optional Bambu baseline template 3MF",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--plate-size",
                    arg: Some("<WxD>"),
                    desc: "Build plate size in mm (default 256x256)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--support",
                    arg: Some("<mode>"),
                    desc: "Support mode: auto (default) | on | off",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--no-auto-brim",
                    arg: None,
                    desc: "Disable automatic per-part warp/tip brim",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--dry-run",
                    arg: None,
                    desc: "Analyze geometry & print plan without writing",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "Emit deterministic JSON output",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f build",
                    arg: Some("a.stl -o a.3mf"),
                    desc: "Generate optimal dual-compat 3MF from STL",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f build",
                    arg: Some("a.stl --dry-run"),
                    desc: "Preview geometry risks & process plan",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f build",
                    arg: Some("old.3mf -o b.3mf"),
                    desc: "Repack 3MF for Shapr3D + Bambu compat",
                    tone: Tone::Example,
                },
            ],
            notes: &[
                Row {
                    left: "Dual-Native",
                    arg: None,
                    desc: "Strict 3MF Core 1.3 + Production (Shapr3D/Bambu)",
                    tone: Tone::Note,
                },
                Row {
                    left: "Self-Verified",
                    arg: None,
                    desc: "Runs interop before writing; rejects bad output",
                    tone: Tone::Note,
                },
            ],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "Built and self-verified",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "Invalid input, out-of-bounds, or check failed",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Interop, Lang::Zh) => HelpPage {
            badge: "M3F INTEROP",
            subtitle: "3MF 文件规范与跨软件互通校验",
            summary: "严格校验 ZIP/XML、包内引用、3MF 1.3 与流形网格, 预防 Shapr3D 打不开。",
            usage: &["m3f interop <file.3mf...> [选项]"],
            commands: &[],
            options: &[
                Row {
                    left: "--max-uncompressed-mb",
                    arg: Some("<N>"),
                    desc: "解压总体积上限 MB (默认 120, 适配 Shapr3D)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "-j, --jobs",
                    arg: Some("<N>"),
                    desc: "并发线程数 (0=自动, 1=串行)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "输出确定性 JSON",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f interop",
                    arg: Some("part.3mf"),
                    desc: "校验单个 3MF 的双端规范与水密流形",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f interop",
                    arg: Some("*.3mf"),
                    desc: "多核并行批量校验多个 3MF 文件",
                    tone: Tone::Example,
                },
            ],
            notes: &[],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "互通与流形校验通过",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "存在规范违规、非流形网格或参数错误",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Interop, Lang::En) => HelpPage {
            badge: "M3F INTEROP",
            subtitle: "3MF Spec & Cross-App Interop Validator",
            summary: "Check ZIP/XML links, 3MF 1.3 Production & manifold so Shapr3D & Bambu open it.",
            usage: &["m3f interop <file.3mf...> [options]"],
            commands: &[],
            options: &[
                Row {
                    left: "--max-uncompressed-mb",
                    arg: Some("<N>"),
                    desc: "Max uncompressed size MB (default 120)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "-j, --jobs",
                    arg: Some("<N>"),
                    desc: "Worker threads (0=auto, 1=serial)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "Emit deterministic JSON output",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f interop",
                    arg: Some("part.3mf"),
                    desc: "Validate spec & manifold on one 3MF",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f interop",
                    arg: Some("*.3mf"),
                    desc: "Batch-validate multiple 3MFs in parallel",
                    tone: Tone::Example,
                },
            ],
            notes: &[],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "All interop & manifold checks passed",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "Spec violation, bad mesh, or invalid args",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Cache, Lang::Zh) => HelpPage {
            badge: "M3F CACHE",
            subtitle: "缓存占用、有效期与空间上限管理",
            summary: "防止切片缓存无限膨胀, 一条命令查看状态、修改有效期或清理磁盘。",
            usage: &[
                "m3f cache [status] [选项]",
                "m3f cache ttl [时长|default|never]",
                "m3f cache max-size [大小|default|unlimited]",
                "m3f cache clean [--expired-only]",
            ],
            commands: &[
                Row {
                    left: "status",
                    arg: None,
                    desc: "查看缓存目录、条数、占用与有效期 (默认动作)",
                    tone: Tone::Command,
                },
                Row {
                    left: "ttl [值]",
                    arg: None,
                    desc: "查看或设置过期时长 (如 30m, 12h, 7d, 2w, never)",
                    tone: Tone::Command,
                },
                Row {
                    left: "max-size [值]",
                    arg: None,
                    desc: "查看或设置空间上限 (如 256MB, 1GB, unlimited)",
                    tone: Tone::Command,
                },
                Row {
                    left: "clean",
                    arg: None,
                    desc: "清理全部缓存 (加 --expired-only 仅清过期项)",
                    tone: Tone::Command,
                },
            ],
            options: &[
                Row {
                    left: "--expired-only",
                    arg: None,
                    desc: "配合 clean 仅删除已过期或超限的缓存",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "输出确定性 JSON",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f cache",
                    arg: None,
                    desc: "查看当前缓存占用与过期策略",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f cache ttl",
                    arg: Some("14d"),
                    desc: "把有效期设为 14 天 (也支持 12h / 7天)",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f cache ttl",
                    arg: Some("default"),
                    desc: "恢复默认 7 天有效期",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f cache clean",
                    arg: None,
                    desc: "一键清空本地切片与天气缓存",
                    tone: Tone::Example,
                },
            ],
            notes: &[
                Row {
                    left: "自动清理",
                    arg: None,
                    desc: "读取命中过期条目自动删除, 写入时按容量上限淘汰最旧项",
                    tone: Tone::Note,
                },
                Row {
                    left: "环境变量",
                    arg: None,
                    desc: "M3F_CACHE_TTL / M3F_CACHE_MAX_MB 可临时覆盖配置",
                    tone: Tone::Note,
                },
            ],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "操作成功",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "参数格式非法或读写失败",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Cache, Lang::En) => HelpPage {
            badge: "M3F CACHE",
            subtitle: "Cache Usage, Expiration TTL & Size Governance",
            summary: "Keep disk caches bounded; tune expiration or clean space in one command.",
            usage: &[
                "m3f cache [status] [options]",
                "m3f cache ttl [duration|default|never]",
                "m3f cache max-size [size|default|unlimited]",
                "m3f cache clean [--expired-only]",
            ],
            commands: &[
                Row {
                    left: "status",
                    arg: None,
                    desc: "Show cache path, entries, usage & TTL (default)",
                    tone: Tone::Command,
                },
                Row {
                    left: "ttl [dur]",
                    arg: None,
                    desc: "Show or set TTL (e.g. 30m, 12h, 7d, 2w, never)",
                    tone: Tone::Command,
                },
                Row {
                    left: "max-size [sz]",
                    arg: None,
                    desc: "Show or set size cap (256MB, 1GB, unlimited)",
                    tone: Tone::Command,
                },
                Row {
                    left: "clean",
                    arg: None,
                    desc: "Remove cached files (--expired-only keeps fresh)",
                    tone: Tone::Command,
                },
            ],
            options: &[
                Row {
                    left: "--expired-only",
                    arg: None,
                    desc: "With clean, only remove expired/oversize items",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "Emit deterministic JSON output",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f cache",
                    arg: None,
                    desc: "Inspect cache usage and expiration policy",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f cache ttl",
                    arg: Some("14d"),
                    desc: "Set cache TTL to 14 days",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f cache ttl",
                    arg: Some("default"),
                    desc: "Reset TTL back to default 7 days",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f cache clean",
                    arg: None,
                    desc: "Clear all slice & ambient caches",
                    tone: Tone::Example,
                },
            ],
            notes: &[
                Row {
                    left: "Auto Evict",
                    arg: None,
                    desc: "Expired files purge on read; oldest evict above cap",
                    tone: Tone::Note,
                },
                Row {
                    left: "Env Vars",
                    arg: None,
                    desc: "M3F_CACHE_TTL / M3F_CACHE_MAX_MB override saved cfg",
                    tone: Tone::Note,
                },
            ],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "Succeeded",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "Invalid duration/size or I/O error",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Doctor, Lang::Zh) => HelpPage {
            badge: "M3F DOCTOR",
            subtitle: "运行环境、缓存与切片器就绪诊断",
            summary: "一眼确认内置分析引擎、缓存空间与 Bambu Studio 切片器是否就绪。",
            usage: &["m3f doctor [选项]"],
            commands: &[],
            options: &[
                Row {
                    left: "--slicer-bin",
                    arg: Some("<p>"),
                    desc: "探测指定路径的 Bambu Studio 可执行文件",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "输出确定性 JSON",
                    tone: Tone::Flag,
                },
            ],
            examples: &[Row {
                left: "m3f doctor",
                arg: None,
                desc: "查看当前运行状态、缓存策略与切片器",
                tone: Tone::Example,
            }],
            notes: &[],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "诊断完成",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "参数错误",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Doctor, Lang::En) => HelpPage {
            badge: "M3F DOCTOR",
            subtitle: "Runtime, Cache & Slicer Diagnostics",
            summary: "Inspect built-in engine status, cache usage, and Bambu Studio readiness.",
            usage: &["m3f doctor [options]"],
            commands: &[],
            options: &[
                Row {
                    left: "--slicer-bin",
                    arg: Some("<p>"),
                    desc: "Probe a custom Bambu Studio executable path",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "Emit deterministic JSON output",
                    tone: Tone::Flag,
                },
            ],
            examples: &[Row {
                left: "m3f doctor",
                arg: None,
                desc: "Inspect runtime health, cache & slicer",
                tone: Tone::Example,
            }],
            notes: &[],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "Diagnostics completed",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "Invalid arguments",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Roundtrip, Lang::Zh) => HelpPage {
            badge: "M3F ROUNDTRIP",
            subtitle: "Bambu Studio 切片配置往返保真校验",
            summary: "用本机 Bambu Studio 打开再导出, 检出被静默替换或丢弃的工艺参数。",
            usage: &["m3f roundtrip <file.3mf> [选项]"],
            commands: &[],
            options: &[
                Row {
                    left: "--plate",
                    arg: Some("<N>"),
                    desc: "校验盘号 (1 基, 默认 1)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--slicer-bin",
                    arg: Some("<p>"),
                    desc: "显式指定 Bambu Studio 可执行路径",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--allow-dropped-keys",
                    arg: None,
                    desc: "仅检查被篡改键, 不因丢键判失败",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "输出确定性 JSON",
                    tone: Tone::Flag,
                },
            ],
            examples: &[Row {
                left: "m3f roundtrip",
                arg: Some("part.3mf"),
                desc: "校验第 1 盘配置往返零漂移",
                tone: Tone::Example,
            }],
            notes: &[],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "往返校验通过",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "检出配置漂移或参数错误",
                    tone: Tone::Red,
                },
                Row {
                    left: "4",
                    arg: None,
                    desc: "未检测到 Bambu Studio 切片器",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Roundtrip, Lang::En) => HelpPage {
            badge: "M3F ROUNDTRIP",
            subtitle: "Bambu Studio Config Roundtrip Fidelity",
            summary: "Open & re-export via Bambu Studio to catch silently dropped/mutated keys.",
            usage: &["m3f roundtrip <file.3mf> [options]"],
            commands: &[],
            options: &[
                Row {
                    left: "--plate",
                    arg: Some("<N>"),
                    desc: "1-based plate ID to check (default 1)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--slicer-bin",
                    arg: Some("<p>"),
                    desc: "Explicit Bambu Studio executable path",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--allow-dropped-keys",
                    arg: None,
                    desc: "Do not fail on dropped keys",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "Emit deterministic JSON output",
                    tone: Tone::Flag,
                },
            ],
            examples: &[Row {
                left: "m3f roundtrip",
                arg: Some("part.3mf"),
                desc: "Verify zero config drift on plate 1",
                tone: Tone::Example,
            }],
            notes: &[],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "Roundtrip verified",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "Config drift or invalid arguments",
                    tone: Tone::Red,
                },
                Row {
                    left: "4",
                    arg: None,
                    desc: "Bambu Studio slicer not found",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Receipt, Lang::Zh) => HelpPage {
            badge: "M3F RECEIPT",
            subtitle: "切片审计回执一致性校验",
            summary: "核对 slice_audit.json 回执中的文件指纹、策略档位与切片器版本。",
            usage: &["m3f receipt verify <file.3mf> <receipt.json> [选项]"],
            commands: &[],
            options: &[
                Row {
                    left: "--profile",
                    arg: Some("<name>"),
                    desc: "要求回执声明匹配的策略档位",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--check-slicer-version",
                    arg: None,
                    desc: "校验回执切片器版本与本机一致",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--slicer-bin",
                    arg: Some("<p>"),
                    desc: "显式指定 Bambu Studio 可执行路径",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "输出确定性 JSON",
                    tone: Tone::Flag,
                },
            ],
            examples: &[Row {
                left: "m3f receipt verify",
                arg: Some("a.3mf r.json"),
                desc: "核对 3MF 与回执 SHA-256 指纹",
                tone: Tone::Example,
            }],
            notes: &[],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "回执校验通过",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "回执失配或参数错误",
                    tone: Tone::Red,
                },
                Row {
                    left: "4",
                    arg: None,
                    desc: "缺少切片器 (--check-slicer-version)",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Receipt, Lang::En) => HelpPage {
            badge: "M3F RECEIPT",
            subtitle: "Slice Audit Receipt Verification",
            summary: "Verify SHA-256 fingerprint, policy profile & slicer version in a receipt.",
            usage: &["m3f receipt verify <file.3mf> <receipt.json> [options]"],
            commands: &[],
            options: &[
                Row {
                    left: "--profile",
                    arg: Some("<name>"),
                    desc: "Require matching audit profile in receipt",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--check-slicer-version",
                    arg: None,
                    desc: "Require matching local slicer version",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--slicer-bin",
                    arg: Some("<p>"),
                    desc: "Explicit Bambu Studio executable path",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "Emit deterministic JSON output",
                    tone: Tone::Flag,
                },
            ],
            examples: &[Row {
                left: "m3f receipt verify",
                arg: Some("a.3mf r.json"),
                desc: "Verify 3MF against its slice receipt",
                tone: Tone::Example,
            }],
            notes: &[],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "Receipt verified",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "Receipt mismatch or invalid args",
                    tone: Tone::Red,
                },
                Row {
                    left: "4",
                    arg: None,
                    desc: "Slicer missing (--check-slicer-version)",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Solve, Lang::Zh) => HelpPage {
            badge: "M3F SOLVE",
            subtitle: "FDM 打印物理与工艺参数闭式求解器",
            summary: "计算首层流量、桥接、变层高、悬垂冷却、翘曲、防倾倒与层间结合。",
            usage: &["m3f solve <solver> [选项]"],
            commands: &[
                Row {
                    left: "initial-layer-flow",
                    arg: None,
                    desc: "首层流量耦合求解 (别名 ilf)",
                    tone: Tone::Command,
                },
                Row {
                    left: "bottom-fusion",
                    arg: None,
                    desc: "底面走线无缝闭合与首层速度预算",
                    tone: Tone::Command,
                },
                Row {
                    left: "bridge",
                    arg: None,
                    desc: "悬空桥接流变与封顶参数求解",
                    tone: Tone::Command,
                },
                Row {
                    left: "vlh-safe-speed",
                    arg: None,
                    desc: "变层高安全速度与防粘料预算 (别名 vlh)",
                    tone: Tone::Command,
                },
                Row {
                    left: "vlh-smooth",
                    arg: None,
                    desc: "变层高余弦平滑曲线与耦合速度规划",
                    tone: Tone::Command,
                },
                Row {
                    left: "overhang-cooling",
                    arg: None,
                    desc: "悬垂角与风速冷却耦合 (别名 overhang)",
                    tone: Tone::Command,
                },
                Row {
                    left: "interlayer-adhesion",
                    arg: None,
                    desc: "层间焊合热窗与冷却安全比 (别名 adhesion)",
                    tone: Tone::Command,
                },
                Row {
                    left: "safe-speed",
                    arg: None,
                    desc: "有界安全打印速度与加速度 (别名 speed)",
                    tone: Tone::Command,
                },
                Row {
                    left: "scarf-seam",
                    arg: None,
                    desc: "隐形斜接缝物理参数推导 (别名 scarf)",
                    tone: Tone::Command,
                },
                Row {
                    left: "warping / tipping",
                    arg: None,
                    desc: "翘曲剥离与高瘦件倾覆安全系数",
                    tone: Tone::Command,
                },
                Row {
                    left: "delamination / buildup",
                    arg: None,
                    desc: "层裂逆解与防积料预算",
                    tone: Tone::Command,
                },
                Row {
                    left: "airflow / chamber",
                    arg: None,
                    desc: "风道模式、四风扇协同(含左辅助)与仓温",
                    tone: Tone::Command,
                },
                Row {
                    left: "hdt / ambient",
                    arg: None,
                    desc: "热变形温差余量与环境温湿度快照",
                    tone: Tone::Command,
                },
            ],
            options: &[
                Row {
                    left: "--material",
                    arg: Some("<id>"),
                    desc: "耗材标识 (默认 PETG-CF)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--bed-type",
                    arg: Some("<name>"),
                    desc: "热床面板 (默认 Engineering Plate)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--nozzle",
                    arg: Some("<mm>"),
                    desc: "喷嘴直径 mm (默认 0.4)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--layer-height",
                    arg: Some("<mm>"),
                    desc: "层高 mm (默认 0.2)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--heights",
                    arg: Some("<list>"),
                    desc: "变层高多档层高 (如 0.20,0.12)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--line-width",
                    arg: Some("<mm>"),
                    desc: "线宽 mm (默认 0.45)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--nozzle-temp",
                    arg: Some("<C>"),
                    desc: "喷嘴温度 C (--bed-temp 设热床温)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--span / --height",
                    arg: Some("<mm>"),
                    desc: "底面跨距 / 零件高度 mm",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--offline",
                    arg: None,
                    desc: "禁用在线天气探测",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "输出确定性 JSON",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f solve ilf",
                    arg: Some("--material PETG-CF"),
                    desc: "计算 PETG-CF 首层推荐流量",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f solve warping",
                    arg: Some("--material ABS --span 180"),
                    desc: "评估 180mm ABS 零件翘曲安全系数",
                    tone: Tone::Example,
                },
            ],
            notes: &[],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "求解成功",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "参数非法或越出物理范围",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Solve, Lang::En) => HelpPage {
            badge: "M3F SOLVE",
            subtitle: "Closed-Form FDM Physics Solvers",
            summary: "Compute first-layer flow, bridge, VLH, overhang, warp, tipping & adhesion.",
            usage: &["m3f solve <solver> [options]"],
            commands: &[
                Row {
                    left: "initial-layer-flow",
                    arg: None,
                    desc: "First-layer flow coupling (alias ilf)",
                    tone: Tone::Command,
                },
                Row {
                    left: "bottom-fusion",
                    arg: None,
                    desc: "Seamless zero-gap bottom fusion budget",
                    tone: Tone::Command,
                },
                Row {
                    left: "bridge",
                    arg: None,
                    desc: "Bridge rheology & sealing parameters",
                    tone: Tone::Command,
                },
                Row {
                    left: "vlh-safe-speed",
                    arg: None,
                    desc: "Variable layer height safe budget (alias vlh)",
                    tone: Tone::Command,
                },
                Row {
                    left: "vlh-smooth",
                    arg: None,
                    desc: "Cosine VLH curve smoothing & speed ramp",
                    tone: Tone::Command,
                },
                Row {
                    left: "overhang-cooling",
                    arg: None,
                    desc: "Overhang speed-cooling coupling (overhang)",
                    tone: Tone::Command,
                },
                Row {
                    left: "interlayer-adhesion",
                    arg: None,
                    desc: "Interlayer thermal weld window (adhesion)",
                    tone: Tone::Command,
                },
                Row {
                    left: "safe-speed",
                    arg: None,
                    desc: "Bounded print speed & accel budget (speed)",
                    tone: Tone::Command,
                },
                Row {
                    left: "scarf-seam",
                    arg: None,
                    desc: "Invisible scarf seam derivation (scarf)",
                    tone: Tone::Command,
                },
                Row {
                    left: "warping / tipping",
                    arg: None,
                    desc: "Thermal warp & tall-part tipping margins",
                    tone: Tone::Command,
                },
                Row {
                    left: "delamination / buildup",
                    arg: None,
                    desc: "Delamination inverse & anti-buildup budget",
                    tone: Tone::Command,
                },
                Row {
                    left: "airflow / chamber",
                    arg: None,
                    desc: "Airduct mode, 4-fan (left-aux) & chamber",
                    tone: Tone::Command,
                },
                Row {
                    left: "hdt / ambient",
                    arg: None,
                    desc: "HDT service margin & ambient climate",
                    tone: Tone::Command,
                },
            ],
            options: &[
                Row {
                    left: "--material",
                    arg: Some("<id>"),
                    desc: "Material ID (default PETG-CF)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--bed-type",
                    arg: Some("<name>"),
                    desc: "Build plate (default Engineering Plate)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--nozzle",
                    arg: Some("<mm>"),
                    desc: "Nozzle diameter mm (default 0.4)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--layer-height",
                    arg: Some("<mm>"),
                    desc: "Layer height mm (default 0.2)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--heights",
                    arg: Some("<list>"),
                    desc: "VLH heights mm (e.g. 0.20,0.12)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--line-width",
                    arg: Some("<mm>"),
                    desc: "Line width mm (default 0.45)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--nozzle-temp",
                    arg: Some("<C>"),
                    desc: "Nozzle temp C (--bed-temp for bed)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--span / --height",
                    arg: Some("<mm>"),
                    desc: "Footprint span / part height mm",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--offline",
                    arg: None,
                    desc: "Disable live weather lookup",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "Emit deterministic JSON output",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f solve ilf",
                    arg: Some("--material PETG-CF"),
                    desc: "Compute first-layer flow for PETG-CF",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f solve warping",
                    arg: Some("--material ABS"),
                    desc: "Evaluate thermal warp safety for ABS",
                    tone: Tone::Example,
                },
            ],
            notes: &[],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "Solver succeeded",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "Invalid arguments or domain error",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Record, Lang::Zh) => HelpPage {
            badge: "M3F RECORD",
            subtitle: "登记耗材烘干、校准与车间状态账本",
            summary: "原子更新打印前置账本, 避免每次体检重复询问已知物理前提。",
            usage: &["m3f record --context <ledger.json> [选项]"],
            commands: &[],
            options: &[
                Row {
                    left: "--context",
                    arg: Some("<path>"),
                    desc: "账本 JSON 路径 (或用 --file <3mf> 自动定位)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--dry",
                    arg: Some("<key>"),
                    desc: "登记指定耗材烘干记录 (--dry-temp/--dry-hours)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--sealed / --open-air",
                    arg: None,
                    desc: "烘干后是否密封保存",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--calibration",
                    arg: Some("<key>"),
                    desc: "登记流量/PA 校准 (--flow/--pa-k/--temp/--mvs)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--verified-physical",
                    arg: None,
                    desc: "标记已完成实打物理验证 (别名 --verified)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--custom-material",
                    arg: Some("<k>"),
                    desc: "登记自定义耗材参数 (--base-family/--fiber)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--enclosure",
                    arg: Some("<st>"),
                    desc: "保存当前机箱开关/排风状态",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--plate / --intent",
                    arg: Some("<v>"),
                    desc: "保存默认热床面板 / 打印服役用途",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--nozzle-hrc",
                    arg: Some("<N>"),
                    desc: "登记已安装喷嘴硬度 HRC",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--tpu-external-spool",
                    arg: None,
                    desc: "确认 TPU 走外挂直供不经 AMS",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "输出确定性 JSON",
                    tone: Tone::Flag,
                },
            ],
            examples: &[Row {
                left: "m3f record",
                arg: Some("--context r.json --dry bambu_petg_cf"),
                desc: "登记 PETG-CF 今日烘干记录",
                tone: Tone::Example,
            }],
            notes: &[],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "账本更新成功",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "参数非法或写入失败",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Record, Lang::En) => HelpPage {
            badge: "M3F RECORD",
            subtitle: "Update Drying, Calibration & Shop Ledger",
            summary: "Atomically save drying, flow/PA calibration, and printer readiness facts.",
            usage: &["m3f record --context <ledger.json> [options]"],
            commands: &[],
            options: &[
                Row {
                    left: "--context",
                    arg: Some("<path>"),
                    desc: "Ledger JSON path (or --file <3mf>)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--dry",
                    arg: Some("<key>"),
                    desc: "Record drying (--dry-temp / --dry-hours)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--sealed / --open-air",
                    arg: None,
                    desc: "Post-drying storage condition",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--calibration",
                    arg: Some("<key>"),
                    desc: "Record flow/PA (--flow/--pa-k/--temp/--mvs)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--verified-physical",
                    arg: None,
                    desc: "Mark physically verified (alias --verified)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--custom-material",
                    arg: Some("<k>"),
                    desc: "Register custom TDS (--base-family/--fiber)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--enclosure",
                    arg: Some("<st>"),
                    desc: "Save current printer enclosure state",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--plate / --intent",
                    arg: Some("<v>"),
                    desc: "Save default build plate / service intent",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--nozzle-hrc",
                    arg: Some("<N>"),
                    desc: "Record installed nozzle hardness HRC",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--tpu-external-spool",
                    arg: None,
                    desc: "Confirm TPU direct external spool feed",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "Emit deterministic JSON output",
                    tone: Tone::Flag,
                },
            ],
            examples: &[Row {
                left: "m3f record",
                arg: Some("--context r.json --dry petg"),
                desc: "Record today's filament drying",
                tone: Tone::Example,
            }],
            notes: &[],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "Ledger updated",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "Invalid arguments or I/O error",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Materials, Lang::Zh) => HelpPage {
            badge: "M3F MATERIALS",
            subtitle: "内置耗材物理参数、热床与实库清单",
            summary: "查看全部内置耗材的推荐温度、流量上限、热变形温度及热床配置。",
            usage: &["m3f materials [选项]"],
            commands: &[],
            options: &[Row {
                left: "--json",
                arg: None,
                desc: "输出确定性 JSON",
                tone: Tone::Flag,
            }],
            examples: &[Row {
                left: "m3f materials",
                arg: None,
                desc: "以可读表格列出全部耗材与实库清单",
                tone: Tone::Example,
            }],
            notes: &[],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "查询成功",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "参数错误",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Materials, Lang::En) => HelpPage {
            badge: "M3F MATERIALS",
            subtitle: "Built-In Materials, Plates & Stock Catalog",
            summary: "List thermal windows, volumetric speed caps, HDT & build plate profiles.",
            usage: &["m3f materials [options]"],
            commands: &[],
            options: &[Row {
                left: "--json",
                arg: None,
                desc: "Emit deterministic JSON output",
                tone: Tone::Flag,
            }],
            examples: &[Row {
                left: "m3f materials",
                arg: None,
                desc: "Print formatted material & stock tables",
                tone: Tone::Example,
            }],
            notes: &[],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "Catalog listed",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "Invalid arguments",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Lan, Lang::Zh) => HelpPage {
            badge: "M3F LAN",
            subtitle: "局域网打印机凭据配置与连通性测试",
            summary: "以 0600 权限独立保存 IP/SN/访问码 (须开启局域网模式+开发者模式)。",
            usage: &[
                "m3f lan [show]",
                "m3f lan set --host <IP> --serial <SN> --access-code <CODE>",
                "m3f lan test [--timeout N] | clear",
            ],
            commands: &[
                Row {
                    left: "show",
                    arg: None,
                    desc: "显示脱敏后的局域网连接配置 (默认动作)",
                    tone: Tone::Command,
                },
                Row {
                    left: "set",
                    arg: None,
                    desc: "原子写入 ~/.config/m3f/lan_printer.json (0600)",
                    tone: Tone::Command,
                },
                Row {
                    left: "test",
                    arg: None,
                    desc: "连接 MQTTS 8883 拉取状态与证书 SHA-256 指纹",
                    tone: Tone::Command,
                },
                Row {
                    left: "clear",
                    arg: None,
                    desc: "删除本地保存的局域网打印机凭据文件",
                    tone: Tone::Command,
                },
            ],
            options: &[
                Row {
                    left: "--host",
                    arg: Some("<IP>"),
                    desc: "打印机局域网 IP (或 M3F_PRINTER_IP)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--serial",
                    arg: Some("<SN>"),
                    desc: "打印机序列号 (或 M3F_PRINTER_SERIAL)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--access-code",
                    arg: Some("<CODE>"),
                    desc: "8 位局域网访问码 (或 M3F_PRINTER_ACCESS_CODE)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--cert-sha256",
                    arg: Some("<HEX>"),
                    desc: "可选钉扎打印机自签证书 SHA-256 指纹",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "输出脱敏 JSON 信封 (绝不回显明文访问码)",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f lan set",
                    arg: Some("--host 192.168.1.88"),
                    desc: "保存局域网打印机配置 (--sn/--code)",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f lan test",
                    arg: Some("--json"),
                    desc: "测试 MQTTS 8883 连通性并读取 AMS 槽位",
                    tone: Tone::Example,
                },
            ],
            notes: &[Row {
                left: "前置条件",
                arg: None,
                desc: "请在屏幕开启 LAN Only + Developer Mode",
                tone: Tone::Note,
            }],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "配置保存或连通性测试通过",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "参数非法、缺少凭据或连接失败",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Lan, Lang::En) => HelpPage {
            badge: "M3F LAN",
            subtitle: "Configure & Test Bambu LAN Printer Credentials",
            summary: "Stores IP, serial & access code in 0600 JSON (requires LAN+Dev Mode).",
            usage: &[
                "m3f lan [show]",
                "m3f lan set --host <IP> --serial <SN> --access-code <CODE>",
                "m3f lan test [--timeout N] | clear",
            ],
            commands: &[
                Row {
                    left: "show",
                    arg: None,
                    desc: "Show redacted LAN printer config (default)",
                    tone: Tone::Command,
                },
                Row {
                    left: "set",
                    arg: None,
                    desc: "Save credentials atomically with 0600 perms",
                    tone: Tone::Command,
                },
                Row {
                    left: "test",
                    arg: None,
                    desc: "Connect MQTTS 8883 & read status + cert hash",
                    tone: Tone::Command,
                },
                Row {
                    left: "clear",
                    arg: None,
                    desc: "Delete saved LAN printer credentials",
                    tone: Tone::Command,
                },
            ],
            options: &[
                Row {
                    left: "--host",
                    arg: Some("<IP>"),
                    desc: "Printer LAN IP (or M3F_PRINTER_IP)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--serial",
                    arg: Some("<SN>"),
                    desc: "Printer serial (or M3F_PRINTER_SERIAL)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--access-code",
                    arg: Some("<CODE>"),
                    desc: "8-digit access code (M3F_PRINTER_ACCESS_CODE)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--cert-sha256",
                    arg: Some("<HEX>"),
                    desc: "Optional leaf TLS cert SHA-256 pin",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "Emit redacted JSON (never prints secret)",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f lan set",
                    arg: Some("--host 192.168.1.88"),
                    desc: "Save LAN credentials (--sn/--code)",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f lan test",
                    arg: Some("--json"),
                    desc: "Verify MQTTS 8883 & inspect live AMS trays",
                    tone: Tone::Example,
                },
            ],
            notes: &[Row {
                left: "Prereq",
                arg: None,
                desc: "Enable LAN Only + Developer Mode on screen",
                tone: Tone::Note,
            }],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "Config saved or LAN test succeeded",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "Invalid args, missing config, or network error",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Send, Lang::Zh) => HelpPage {
            badge: "M3F SEND",
            subtitle: "安全校验并经纯 Rust FTPS 990 上传至打印机存储",
            summary: "默认先过审计互锁与无头切片, 仅上传不开打, 全程零 Bambu Studio GUI。",
            usage: &["m3f send <model.3mf> [选项]"],
            commands: &[],
            options: &[
                Row {
                    left: "--plate",
                    arg: Some("<N>"),
                    desc: "目标盘号 (默认 1)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--host",
                    arg: Some("<IP>"),
                    desc: "覆盖打印机局域网 IP",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--remote-name",
                    arg: Some("<F>"),
                    desc: "打印机端保存文件名 (自动防路径穿越)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--no-slice",
                    arg: None,
                    desc: "不切片直接上传原始 3MF",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--skip-audit",
                    arg: None,
                    desc: "跳过发前 m3f audit 安全互锁 (不推荐)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--dry-run",
                    arg: None,
                    desc: "仅演练校验与目标路径, 不连接打印机",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "输出结构化 JSON 结果",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f send",
                    arg: Some("part.bambu.3mf --dry-run"),
                    desc: "演练体检与上传计划",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f send",
                    arg: Some("part.bambu.3mf --plate 2"),
                    desc: "无头切片第 2 盘并经 FTPS 990 上传",
                    tone: Tone::Example,
                },
            ],
            notes: &[Row {
                left: "安全互锁",
                arg: None,
                desc: "未通过 m3f audit 的 3MF 默认拒绝上传",
                tone: Tone::Note,
            }],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "上传成功或演练通过",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "审计拦截、参数非法或传输失败",
                    tone: Tone::Red,
                },
                Row {
                    left: "4",
                    arg: None,
                    desc: "缺少无头切片后端",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Send, Lang::En) => HelpPage {
            badge: "M3F SEND",
            subtitle: "Audit & Upload .gcode.3mf via Pure-Rust FTPS 990",
            summary: "Runs audit interlock & headless slice, then uploads without starting.",
            usage: &["m3f send <model.3mf> [options]"],
            commands: &[],
            options: &[
                Row {
                    left: "--plate",
                    arg: Some("<N>"),
                    desc: "Target plate ID (default 1)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--host",
                    arg: Some("<IP>"),
                    desc: "Override printer LAN IP",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--remote-name",
                    arg: Some("<F>"),
                    desc: "Remote filename on printer storage",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--no-slice",
                    arg: None,
                    desc: "Upload raw 3MF without slicing",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--skip-audit",
                    arg: None,
                    desc: "Bypass pre-upload m3f audit interlock",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--dry-run",
                    arg: None,
                    desc: "Validate audit & plan without network I/O",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "Emit deterministic machine-readable JSON",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f send",
                    arg: Some("part.bambu.3mf --dry-run"),
                    desc: "Dry-run audit and upload plan",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f send",
                    arg: Some("part.bambu.3mf --plate 2"),
                    desc: "Headless slice plate 2 & upload via FTPS",
                    tone: Tone::Example,
                },
            ],
            notes: &[Row {
                left: "Interlock",
                arg: None,
                desc: "Refuses files that fail m3f audit by default",
                tone: Tone::Note,
            }],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "Upload succeeded or dry-run passed",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "Audit blocked, invalid args, or FTPS error",
                    tone: Tone::Red,
                },
                Row {
                    left: "4",
                    arg: None,
                    desc: "Headless slicer backend missing",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Print, Lang::Zh) => HelpPage {
            badge: "M3F PRINT",
            subtitle: "体检→无头切片→双模式直接开打 (全程零 Bambu Studio)",
            summary: "支持局域网纯 Rust 直连 (lan) 与云端兼容 Bambu Connect (connect) 双模式。",
            usage: &[
                "m3f print <model.3mf> [--mode lan] [--plate N] [选项]",
                "m3f print <model.3mf> --mode connect [--plate N] [-o out.gcode.3mf]",
            ],
            commands: &[],
            options: &[
                Row {
                    left: "--mode",
                    arg: Some("<M>"),
                    desc: "派发模式: lan (直连990+8883) | connect (URI)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--plate",
                    arg: Some("<N>"),
                    desc: "目标盘号 (默认 1)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--ams-mapping",
                    arg: Some("<L>"),
                    desc: "手动指定 AMS 槽位映射 (如 0,1 或 254)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--force-ams",
                    arg: None,
                    desc: "跳过实时 AMS 材质不匹配互锁 (谨慎)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--skip-audit",
                    arg: None,
                    desc: "跳过发前 m3f audit 审计互锁 (不推荐)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--timelapse",
                    arg: None,
                    desc: "开启延时摄影 (支持 --flow-cali 等参数)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--dry-run",
                    arg: None,
                    desc: "演练校验并输出目标指令/URI, 不触发打印",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "输出 JSON (connect 模式下绝不弹 GUI)",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f print",
                    arg: Some("a.3mf --mode lan"),
                    desc: "审计+无头切片+AMS核验+局域网直连开打",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f print",
                    arg: Some("a.3mf --mode connect"),
                    desc: "保留云端/Handy, 交由 Bambu Connect 开打",
                    tone: Tone::Example,
                },
            ],
            notes: &[
                Row {
                    left: "双模式",
                    arg: None,
                    desc: "lan 需局域网+开发者模式; connect 保留手机云端",
                    tone: Tone::Note,
                },
                Row {
                    left: "双重互锁",
                    arg: None,
                    desc: "默认同时阻断体检不通过与 AMS 材质不匹配",
                    tone: Tone::Note,
                },
            ],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "任务派发成功或演练通过",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "审计/AMS 互锁拦截、参数错或通信失败",
                    tone: Tone::Red,
                },
                Row {
                    left: "4",
                    arg: None,
                    desc: "缺少无头切片后端",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Print, Lang::En) => HelpPage {
            badge: "M3F PRINT",
            subtitle: "Audit -> Headless Slice -> Print (Zero Bambu Studio GUI)",
            summary: "Dual dispatch modes: pure-Rust LAN (990+8883) or Bambu Connect URI.",
            usage: &[
                "m3f print <model.3mf> [--mode lan] [--plate N] [options]",
                "m3f print <model.3mf> --mode connect [--plate N] [-o out.gcode.3mf]",
            ],
            commands: &[],
            options: &[
                Row {
                    left: "--mode",
                    arg: Some("<M>"),
                    desc: "Mode: lan (FTPS+MQTTS) | connect (URI)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--plate",
                    arg: Some("<N>"),
                    desc: "Target plate ID (default 1)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--ams-mapping",
                    arg: Some("<L>"),
                    desc: "Explicit AMS tray indices (e.g. 0,1 or 254)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--force-ams",
                    arg: None,
                    desc: "Override live AMS filament mismatch interlock",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--skip-audit",
                    arg: None,
                    desc: "Bypass pre-dispatch m3f audit interlock",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--timelapse",
                    arg: None,
                    desc: "Enable timelapse (also --flow-cali)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--dry-run",
                    arg: None,
                    desc: "Preview plan/URI without touching printer",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "Emit JSON (never launches GUI under connect)",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f print",
                    arg: Some("a.3mf --mode lan"),
                    desc: "Audit, slice, check AMS & start via LAN",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f print",
                    arg: Some("a.3mf --mode connect"),
                    desc: "Hand off via bambu-connect:// (Cloud OK)",
                    tone: Tone::Example,
                },
            ],
            notes: &[
                Row {
                    left: "Dual Mode",
                    arg: None,
                    desc: "lan needs LAN+Dev Mode; connect keeps Handy",
                    tone: Tone::Note,
                },
                Row {
                    left: "Interlocks",
                    arg: None,
                    desc: "Blocks failed audits & live AMS mismatches",
                    tone: Tone::Note,
                },
            ],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "Print dispatched or dry-run passed",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "Audit/AMS blocked, bad args, or LAN error",
                    tone: Tone::Red,
                },
                Row {
                    left: "4",
                    arg: None,
                    desc: "Headless slicer backend missing",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Watch, Lang::Zh) => HelpPage {
            badge: "M3F WATCH",
            subtitle: "经纯 Rust MQTTS 8883 实时监视局域网打印机",
            summary: "实时展示打印状态、层数/进度/剩余时间、喷嘴/热床/腔温、风扇与 AMS 槽位。",
            usage: &["m3f watch [--once] [--interval N] [--json]"],
            commands: &[],
            options: &[
                Row {
                    left: "--once",
                    arg: None,
                    desc: "拉取单帧实时快照后立即退出 (适合脚本)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--interval",
                    arg: Some("<S>"),
                    desc: "刷新间隔秒数 (默认 2 秒)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--host",
                    arg: Some("<IP>"),
                    desc: "覆盖打印机局域网 IP",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--timeout",
                    arg: Some("<S>"),
                    desc: "连接与等待快照超时秒数 (默认 15)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "输出确定性机器可读 JSON 快照",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f watch",
                    arg: Some("--once --json"),
                    desc: "获取单次遥测与 AMS 槽位 JSON",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f watch",
                    arg: Some("--interval 3"),
                    desc: "每 3 秒流式监视打印进度与温控",
                    tone: Tone::Example,
                },
            ],
            notes: &[Row {
                left: "中断退出",
                arg: None,
                desc: "按 Ctrl+C 优雅断开 MQTTS 并以 130 退出",
                tone: Tone::Note,
            }],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "成功读取实时遥测",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "凭据缺失、参数非法或 MQTTS 连接失败",
                    tone: Tone::Red,
                },
                Row {
                    left: "130",
                    arg: None,
                    desc: "收到 Ctrl+C 中断信号",
                    tone: Tone::Note,
                },
            ],
        },
        (HelpTopic::Watch, Lang::En) => HelpPage {
            badge: "M3F WATCH",
            subtitle: "Live Bambu LAN Telemetry & AMS Monitor (MQTTS 8883)",
            summary: "Streams state, layer/progress/ETA, temps, fans, HMS & live AMS trays.",
            usage: &["m3f watch [--once] [--interval N] [--json]"],
            commands: &[],
            options: &[
                Row {
                    left: "--once",
                    arg: None,
                    desc: "Fetch one snapshot and exit immediately",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--interval",
                    arg: Some("<S>"),
                    desc: "Refresh interval in seconds (default 2)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--host",
                    arg: Some("<IP>"),
                    desc: "Override printer LAN IP",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--timeout",
                    arg: Some("<S>"),
                    desc: "Connect/snapshot timeout in secs (default 15)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "Emit machine-readable JSON snapshot",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f watch",
                    arg: Some("--once --json"),
                    desc: "Fetch single telemetry & AMS JSON snapshot",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f watch",
                    arg: Some("--interval 3"),
                    desc: "Watch live print progress every 3 seconds",
                    tone: Tone::Example,
                },
            ],
            notes: &[Row {
                left: "SIGINT",
                arg: None,
                desc: "Press Ctrl+C to disconnect cleanly (exit 130)",
                tone: Tone::Note,
            }],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "Telemetry retrieved cleanly",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "Missing config, invalid args, or MQTTS error",
                    tone: Tone::Red,
                },
                Row {
                    left: "130",
                    arg: None,
                    desc: "Interrupted by Ctrl+C",
                    tone: Tone::Note,
                },
            ],
        },
        (HelpTopic::Lang, Lang::Zh) => HelpPage {
            badge: "M3F LANG",
            subtitle: "查看或设置命令行显示语言偏好",
            summary: "默认跟随操作系统语言, 可固定为中文或英文并持久化保存。",
            usage: &["m3f lang [zh|en|system] [选项]"],
            commands: &[],
            options: &[
                Row {
                    left: "--lang",
                    arg: Some("<mode>"),
                    desc: "仅本次运行临时覆盖语言",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "输出确定性 JSON",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f lang",
                    arg: None,
                    desc: "查看当前生效语言与配置路径",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f lang",
                    arg: Some("en"),
                    desc: "固定界面语言为英文",
                    tone: Tone::Example,
                },
            ],
            notes: &[Row {
                left: "优先级",
                arg: None,
                desc: "--lang > M3F_LANG > CLIS_LANG > lang.json > 系统语言",
                tone: Tone::Note,
            }],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "查看或保存成功",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "语言值非法或写入失败",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Hardware, Lang::Zh) => HelpPage {
            badge: "M3F HARDWARE",
            subtitle: "打印机、热端与打印板精确参数库与持久化配置",
            summary: "内置主流机型/热端/打印板实测参数, 持久化后供 build/solve/audit 复用。",
            usage: &[
                "m3f setup [--profile <name>] [--tui]",
                "m3f hardware [show|list|setup|set|use|delete] [选项]",
            ],
            commands: &[
                Row {
                    left: "show [name]",
                    arg: None,
                    desc: "查看当前生效的硬件配置与物理能力参数",
                    tone: Tone::Command,
                },
                Row {
                    left: "list",
                    arg: None,
                    desc: "列出全部内置打印机、热端与打印板精确参数",
                    tone: Tone::Command,
                },
                Row {
                    left: "setup",
                    arg: None,
                    desc: "弹出本地配置窗体更新硬件 (加 --tui 用终端向导)",
                    tone: Tone::Command,
                },
                Row {
                    left: "set [选项]",
                    arg: None,
                    desc: "一行写入硬件配置 (供脚本与 AI 代理使用)",
                    tone: Tone::Command,
                },
                Row {
                    left: "use <name>",
                    arg: None,
                    desc: "切换当前默认激活的命名硬件配置",
                    tone: Tone::Command,
                },
                Row {
                    left: "delete <name>",
                    arg: None,
                    desc: "删除指定的命名硬件配置",
                    tone: Tone::Command,
                },
            ],
            options: &[
                Row {
                    left: "--printer",
                    arg: Some("<id>"),
                    desc: "打印机 ID (如 bambu_p2s / prusa_core_one)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--hotend",
                    arg: Some("<id>"),
                    desc: "热端/喷嘴 ID (如 bambu_tungsten_carbide_04)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--plate",
                    arg: Some("<id>"),
                    desc: "打印板 ID (如 engineering_plate / textured_pei)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--profile",
                    arg: Some("<name>"),
                    desc: "命名配置名 (默认 default)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--left-aux-fan",
                    arg: Some("<on|off>"),
                    desc: "声明是否加装左辅助风扇 (M106 P10)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--exhaust-kit",
                    arg: Some("<on|off>"),
                    desc: "声明是否启用外排风扇/管道套件",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "输出确定性 JSON",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f init",
                    arg: None,
                    desc: "交互式引导配置并永久保存",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f hardware list",
                    arg: None,
                    desc: "查看全部内置机型/热端/打印板参数",
                    tone: Tone::Example,
                },
            ],
            notes: &[Row {
                left: "优先级",
                arg: None,
                desc: "命令行旗标 > --profile > 项目配置 > 用户配置",
                tone: Tone::Note,
            }],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "查看或保存成功",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "未知硬件 ID 或写入失败",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Hardware, Lang::En) => HelpPage {
            badge: "M3F HARDWARE",
            subtitle: "Verified Printer, Hotend & Plate Specs and Profiles",
            summary: "Persists real hardware specs so build, solve & audit never guess.",
            usage: &[
                "m3f setup [--profile <name>] [--tui]",
                "m3f hardware [show|list|setup|set|use|delete] [options]",
            ],
            commands: &[
                Row {
                    left: "show [name]",
                    arg: None,
                    desc: "Display active hardware profile & physical limits",
                    tone: Tone::Command,
                },
                Row {
                    left: "list",
                    arg: None,
                    desc: "List verified built-in printers, hotends & plates",
                    tone: Tone::Command,
                },
                Row {
                    left: "setup",
                    arg: None,
                    desc: "Open popup config window (--tui for terminal)",
                    tone: Tone::Command,
                },
                Row {
                    left: "set [opts]",
                    arg: None,
                    desc: "Save profile non-interactively (scripts/agents)",
                    tone: Tone::Command,
                },
                Row {
                    left: "use <name>",
                    arg: None,
                    desc: "Switch the active saved hardware profile",
                    tone: Tone::Command,
                },
                Row {
                    left: "delete <name>",
                    arg: None,
                    desc: "Delete a saved hardware profile",
                    tone: Tone::Command,
                },
            ],
            options: &[
                Row {
                    left: "--printer",
                    arg: Some("<id>"),
                    desc: "Printer ID (e.g. bambu_p2s, prusa_core_one)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--hotend",
                    arg: Some("<id>"),
                    desc: "Hotend ID (e.g. bambu_tungsten_carbide_04)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--plate",
                    arg: Some("<id>"),
                    desc: "Plate ID (e.g. engineering_plate, textured_pei)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--profile",
                    arg: Some("<name>"),
                    desc: "Named profile (default: default)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--left-aux-fan",
                    arg: Some("<on|off>"),
                    desc: "Declare optional left aux fan (M106 P10)",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--exhaust-kit",
                    arg: Some("<on|off>"),
                    desc: "Declare external exhaust fan/duct kit",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "Emit deterministic JSON output",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f init",
                    arg: None,
                    desc: "Run guided hardware setup once",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f hardware list",
                    arg: None,
                    desc: "Browse all built-in verified hardware specs",
                    tone: Tone::Example,
                },
            ],
            notes: &[Row {
                left: "Priority",
                arg: None,
                desc: "CLI flags > --profile > project config > user",
                tone: Tone::Note,
            }],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "Displayed or saved",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "Unknown hardware ID or write error",
                    tone: Tone::Red,
                },
            ],
        },
        (HelpTopic::Lang, Lang::En) => HelpPage {
            badge: "M3F LANG",
            subtitle: "Show or Save Display Language Preference",
            summary: "Follows OS locale by default; pin to English or Chinese persistently.",
            usage: &["m3f lang [zh|en|system] [options]"],
            commands: &[],
            options: &[
                Row {
                    left: "--lang",
                    arg: Some("<mode>"),
                    desc: "Override language for this invocation only",
                    tone: Tone::Flag,
                },
                Row {
                    left: "--json",
                    arg: None,
                    desc: "Emit deterministic JSON output",
                    tone: Tone::Flag,
                },
            ],
            examples: &[
                Row {
                    left: "m3f lang",
                    arg: None,
                    desc: "Inspect active language and config path",
                    tone: Tone::Example,
                },
                Row {
                    left: "m3f lang",
                    arg: Some("en"),
                    desc: "Pin display language to English",
                    tone: Tone::Example,
                },
            ],
            notes: &[Row {
                left: "Priority",
                arg: None,
                desc: "--lang > M3F_LANG > CLIS_LANG > lang.json > OS",
                tone: Tone::Note,
            }],
            exits: &[
                Row {
                    left: "0",
                    arg: None,
                    desc: "Displayed or saved",
                    tone: Tone::Green,
                },
                Row {
                    left: "1",
                    arg: None,
                    desc: "Invalid value or write error",
                    tone: Tone::Red,
                },
            ],
        },
    };
    render_page(&page, lang, color)
}

/// Plain (zero-ANSI) help renderer (used for `--help --json` and `NO_COLOR=1`).
#[must_use]
pub fn render_help(topic: HelpTopic, lang: Lang) -> String {
    render_help_styled(topic, lang, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{contains_cjk, display_width};

    #[test]
    fn all_help_pages_satisfy_clis_80col_bilingual_contract() {
        let topics = [
            HelpTopic::Root,
            HelpTopic::Hardware,
            HelpTopic::Lan,
            HelpTopic::Audit,
            HelpTopic::Build,
            HelpTopic::Send,
            HelpTopic::Print,
            HelpTopic::Watch,
            HelpTopic::Interop,
            HelpTopic::Roundtrip,
            HelpTopic::Receipt,
            HelpTopic::Solve,
            HelpTopic::Record,
            HelpTopic::Materials,
            HelpTopic::Cache,
            HelpTopic::Doctor,
            HelpTopic::Lang,
        ];
        let mut violations = Vec::new();
        for topic in topics {
            for lang in [Lang::En, Lang::Zh] {
                let text = render_help(topic, lang);
                assert!(!text.contains('\x1b'), "{topic:?}/{lang:?} leaked ANSI");
                if matches!(lang, Lang::En) {
                    assert!(!contains_cjk(&text), "{topic:?} EN leaked CJK:\n{text}");
                }
                assert!(text.contains("--json"), "{topic:?}/{lang:?} missing --json");
                assert!(
                    text.contains("Exit Codes") || text.contains("退出码"),
                    "{topic:?}/{lang:?} missing exit codes"
                );
                let lines: Vec<&str> = text.lines().collect();
                let div_idx = lines
                    .iter()
                    .position(|l| l.contains("────"))
                    .expect("divider");
                let hdr_count = lines[..div_idx]
                    .iter()
                    .filter(|l| !l.trim().is_empty())
                    .count();
                assert!(
                    hdr_count <= 2,
                    "{topic:?}/{lang:?}: header had {hdr_count} lines before divider"
                );
                for ln in &lines {
                    if ln.trim().starts_with("https://") {
                        continue;
                    }
                    let w = display_width(ln);
                    if w > 80 {
                        violations.push(format!("{topic:?}/{lang:?}: w={w} > 80: {ln:?}"));
                    }
                    let lead = ln.bytes().take_while(|&b| b == b' ').count();
                    if lead >= 8 && !ln.trim().is_empty() {
                        violations.push(format!("{topic:?}/{lang:?}: soft-wrap: {ln:?}"));
                    }
                }
            }
        }
        assert!(
            violations.is_empty(),
            "help violations:\n{}",
            violations.join("\n")
        );
    }
}
