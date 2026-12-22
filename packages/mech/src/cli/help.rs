//! Single-axis East-Asian aligned bilingual help pages (strictly <= 80 display cols).

use crate::cli::ui::{HELP_RULE_WIDTH, capsule, pad_end_display, paint};
use crate::i18n::Lang;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const COL_W: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpTopic {
    Root,
    Tolerance,
    Kinematics,
    Retention,
    Fea,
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
                        "纯 Rust 机械公差、运动学、保持力与截面 FEA CLI",
                        "Pure-Rust tolerance, kinematics, retention & FEA CLI"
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
                    lang.pick(
                        "mech <子命令> [操作] [选项]",
                        "mech <command> [action] [options]"
                    ),
                    "1",
                    color
                )
            ));
            lines.push(String::new());
            lines.push(heading(lang.pick("子命令", "Commands"), color));
            lines.push(row(
                "tolerance <action>",
                lang.pick(
                    "蒙特卡洛公差链、线性 WC/RSS 与 GUM TUR",
                    "Monte Carlo, WC/RSS stackup & GUM TUR",
                ),
                color,
            ));
            lines.push(row(
                "kinematics <action>",
                lang.pick(
                    "SE(3) 自由度秩分析与防呆对称性检测",
                    "SE(3) DOF rank & poka-yoke symmetry",
                ),
                color,
            ));
            lines.push(row(
                "retention <action>",
                lang.pick(
                    "蠕变滑移、热熔螺母、热环境与 26 向跌落",
                    "Creep, fastener, env & 26-way drop",
                ),
                color,
            ));
            lines.push(row(
                "fea section",
                lang.pick(
                    "稀疏 Cholesky/LU 截面 FEA 与单向接触",
                    "Sparse Cholesky/LU FEA & contact",
                ),
                color,
            ));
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
                    "查看缓存占用、调整有效期 (ttl) 或清理",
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
                lang.pick("输出确定性机器可读 JSON", "Emit deterministic JSON"),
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
            lines.push("    https://github.com/iyowei/clis/tree/main/packages/mech".into());
        }
        HelpTopic::Tolerance => {
            lines.push(format!(
                "  {}  {}",
                capsule(color),
                paint(
                    lang.pick(
                        "tolerance — 公差链与测量不确定度",
                        "tolerance - Stackup & GUM TUR"
                    ),
                    "1",
                    color
                )
            ));
            lines.push(rule(color));
            lines.push(String::new());
            lines.push(heading(lang.pick("用法", "Usage"), color));
            lines.push(
                "    mech tolerance montecarlo|stackup|uncertainty [-i <json|->] [--json]".into(),
            );
            lines.push(String::new());
            lines.push(heading(lang.pick("退出码", "Exit Codes"), color));
            lines.push(row("0", lang.pick("求解完成", "Solved"), color));
            lines.push(row(
                "1",
                lang.pick("输入非法或求解失败", "Invalid input or error"),
                color,
            ));
        }
        HelpTopic::Kinematics => {
            lines.push(format!(
                "  {}  {}",
                capsule(color),
                paint(
                    lang.pick(
                        "kinematics — 自由度与防呆对称分析",
                        "kinematics - DOF & Poka-Yoke"
                    ),
                    "1",
                    color
                )
            ));
            lines.push(rule(color));
            lines.push(String::new());
            lines.push(heading(lang.pick("用法", "Usage"), color));
            lines.push("    mech kinematics dof|poka-yoke [-i <json|->] [--json]".into());
            lines.push(String::new());
            lines.push(heading(lang.pick("退出码", "Exit Codes"), color));
            lines.push(row("0", lang.pick("求解完成", "Solved"), color));
            lines.push(row(
                "1",
                lang.pick("输入非法或求解失败", "Invalid input or error"),
                color,
            ));
        }
        HelpTopic::Retention => {
            lines.push(format!(
                "  {}  {}",
                capsule(color),
                paint(
                    lang.pick(
                        "retention — 在役保持、紧固与跌落",
                        "retention - Service, Fastener & Drop"
                    ),
                    "1",
                    color
                )
            ));
            lines.push(rule(color));
            lines.push(String::new());
            lines.push(heading(lang.pick("用法", "Usage"), color));
            lines.push(
                "    mech retention service|fastener|environment|drop26 [-i <json|->] [--json]"
                    .into(),
            );
            lines.push(String::new());
            lines.push(heading(lang.pick("退出码", "Exit Codes"), color));
            lines.push(row("0", lang.pick("求解完成", "Solved"), color));
            lines.push(row(
                "1",
                lang.pick("输入非法或求解失败", "Invalid input or error"),
                color,
            ));
        }
        HelpTopic::Fea => {
            lines.push(format!(
                "  {}  {}",
                capsule(color),
                paint(
                    lang.pick(
                        "fea — 稀疏截面有限元与主动集接触",
                        "fea - Sparse Section FEA"
                    ),
                    "1",
                    color
                )
            ));
            lines.push(rule(color));
            lines.push(String::new());
            lines.push(heading(lang.pick("用法", "Usage"), color));
            lines.push("    mech fea section [-i <json|->] [--json]".into());
            lines.push(String::new());
            lines.push(heading(lang.pick("退出码", "Exit Codes"), color));
            lines.push(row("0", lang.pick("求解完成", "Solved"), color));
            lines.push(row(
                "1",
                lang.pick("刚度矩阵奇异或参数非法", "Singular matrix or invalid input"),
                color,
            ));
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
            lines.push("    mech doctor [--json]".into());
            lines.push(String::new());
            lines.push(heading(lang.pick("退出码", "Exit Codes"), color));
            lines.push(row(
                "0",
                lang.pick("诊断完成", "Diagnostics completed"),
                color,
            ));
            lines.push(row("1", lang.pick("参数错误", "Invalid arguments"), color));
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
            lines.push("    mech cache [status]".into());
            lines.push("    mech cache ttl [30m|12h|7d|never|default]".into());
            lines.push("    mech cache max-size [256MB|1GB|unlimited|default]".into());
            lines.push("    mech cache clean [--expired-only]".into());
            lines.push(String::new());
            lines.push(heading(lang.pick("退出码", "Exit Codes"), color));
            lines.push(row("0", lang.pick("操作成功", "Succeeded"), color));
            lines.push(row(
                "1",
                lang.pick("参数无效或清理失败", "Invalid arguments or clean failed"),
                color,
            ));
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
            lines.push("    mech lang [zh | en | system] [--json]".into());
            lines.push(String::new());
            lines.push(heading(lang.pick("退出码", "Exit Codes"), color));
            lines.push(row(
                "0",
                lang.pick("读取或保存成功", "Read or saved"),
                color,
            ));
            lines.push(row(
                "1",
                lang.pick("不支持的语言值", "Invalid language value"),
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
            HelpTopic::Tolerance,
            HelpTopic::Kinematics,
            HelpTopic::Retention,
            HelpTopic::Fea,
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
                        "help line exceeds 80 cols ({topic:?}/{lang:?}): {line}"
                    );
                }
            }
        }
    }
}
