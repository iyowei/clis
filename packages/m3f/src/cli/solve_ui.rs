//! Apple HIG / `fan-cli` bilingual terminal cards for all 14 `m3f solve` physics solvers.
//!
//! Guarantees:
//! - Zero untranslated English field keys or raw internal enum codes in `--lang zh`
//! - Strictly zero CJK characters in `--lang en` (even on failure/warning diagnostics)
//! - Zero duplicate key labels within any solver card
//! - Zero ANSI escape sequences when `color == false` (`NO_COLOR=1`, `TERM=dumb`, non-TTY)
//! - `--json` output schema remains 100% untouched (handled independently in `commands.rs`)

use serde_json::Value;

use crate::cli::ui::{
    fail_line, header_lines, hint_line, kv_line, neutral_line, ok_line, pad_end_display, paint,
    sanitize_cli_text, section_heading, warn_line,
};
use crate::i18n::{Lang, localize_message, stdout_allows_color};

/// Render a polished bilingual terminal card for any of the 14 `m3f solve` solvers.
#[must_use]
pub fn format_solve_card(solver: &str, material: &str, val: &Value, lang: Lang) -> String {
    format_solve_card_colored(solver, material, val, lang, stdout_allows_color())
}

#[must_use]
pub fn format_solve_card_colored(
    solver: &str,
    material: &str,
    val: &Value,
    lang: Lang,
    color: bool,
) -> String {
    let norm = solver.replace('_', "-");
    let mut lines = match norm.as_str() {
        "ilf" | "initial-layer-flow" => render_ilf(material, val, lang, color),
        "bottom" | "bottom-fusion" => render_bottom_fusion(material, val, lang, color),
        "bridge" => render_bridge(material, val, lang, color),
        "vlh" | "vlh-safe-speed" => render_vlh(material, val, lang, color),
        "vlh-smooth" | "smooth-vlh" | "vlh-adaptive" | "adaptive-vlh" => {
            render_vlh_smooth(material, val, lang, color)
        }
        "speed" | "safe-speed" => render_speed(material, val, lang, color),
        "scarf" | "scarf-seam" => render_scarf(material, val, lang, color),
        "warping" => render_warping(material, val, lang, color),
        "tipping" => render_tipping(material, val, lang, color),
        "overhang" | "overhang-cooling" => render_overhang(material, val, lang, color),
        "adhesion" | "interlayer-adhesion" => render_adhesion(material, val, lang, color),
        "delamination" => render_delamination(material, val, lang, color),
        "buildup" | "anti-buildup" => render_buildup(material, val, lang, color),
        "chamber" => render_chamber(material, val, lang, color),
        "airflow" | "fans" | "airduct" => render_airflow(material, val, lang, color),
        "hdt" => render_hdt(material, val, lang, color),
        "ambient" => render_ambient(val, lang, color),
        _ => render_fallback(solver, material, val, lang, color),
    };
    lines.push(String::new());
    lines.push(neutral_line(
        lang.pick(
            "需要完整机器可读结构请加 --json",
            "Pass --json for full machine-readable output",
        ),
        color,
    ));
    lines.push(String::new());
    lines.join("\n")
}

// ---------------------------------------------------------------------------
// Formatting & localization helpers
// ---------------------------------------------------------------------------

fn lw(lang: Lang) -> usize {
    match lang {
        Lang::Zh => 14,
        Lang::En => 22,
    }
}

fn get_f64(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64)
}

fn get_u64(v: &Value, key: &str) -> Option<u64> {
    v.get(key).and_then(Value::as_u64)
}

fn get_bool(v: &Value, key: &str) -> Option<bool> {
    v.get(key).and_then(Value::as_bool)
}

fn get_str<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn fmt_num(x: f64, max_dec: usize) -> String {
    if !x.is_finite() {
        return "-".into();
    }
    if max_dec == 0 || (x - x.round()).abs() < 1e-6 {
        return format!("{:.0}", x.round());
    }
    let s = format!("{x:.max_dec$}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn fmt_opt_num(v: Option<f64>, max_dec: usize, unit: &str, lang: Lang) -> String {
    match v {
        Some(x) if x.is_finite() => {
            let n = fmt_num(x, max_dec);
            if unit.is_empty() {
                n
            } else if unit == "°C" || unit == "%" || unit == "°" {
                format!("{n}{unit}")
            } else {
                format!("{n} {unit}")
            }
        }
        _ => lang.pick("未采集", "N/A").to_string(),
    }
}

fn yn(b: bool, lang: Lang, color: bool) -> String {
    if b {
        paint(lang.pick("是", "yes"), "32", color)
    } else {
        paint(lang.pick("否", "no"), "2", color)
    }
}

fn pass_word(b: bool, lang: Lang, color: bool) -> String {
    if b {
        paint(lang.pick("通过", "Pass"), "1;32", color)
    } else {
        paint(lang.pick("未通过", "Fail"), "1;31", color)
    }
}

fn badge(plain: &str, sgr: &str, color: bool) -> (String, String) {
    (plain.to_string(), paint(plain, sgr, color))
}

pub(crate) fn loc_plate(raw: &str, lang: Lang) -> String {
    match (raw, lang) {
        ("Engineering Plate", Lang::Zh) => "工程打印板".into(),
        ("Textured PEI" | "Textured PEI Plate", Lang::Zh) => "纹理 PEI 板".into(),
        ("Smooth PEI" | "Smooth PEI Plate" | "High Temp Plate", Lang::Zh) => "光面 PEI 板".into(),
        ("Cool Plate SuperTack", Lang::Zh) => "低温增稳板 SuperTack".into(),
        ("Cool Plate", Lang::Zh) => "低温打印板".into(),
        ("CryoGrip Pro" | "CryoGrip Pro Cold Plate", Lang::Zh) => "低温冷板 CryoGrip Pro".into(),
        ("CryoGrip Pro" | "CryoGrip Pro Cold Plate", Lang::En) => "CryoGrip Pro Cold Plate".into(),
        (other, _) => sanitize_cli_text(other),
    }
}

fn loc_surface_pattern(raw: &str, lang: Lang) -> String {
    match (raw.to_ascii_lowercase().as_str(), lang) {
        ("monotonic", Lang::Zh) => "单调填充".into(),
        ("monotonic", Lang::En) => "Monotonic".into(),
        ("concentric", Lang::Zh) => "同心填充".into(),
        ("concentric", Lang::En) => "Concentric".into(),
        ("monotonicline" | "monotonic_line", Lang::Zh) => "单调直线".into(),
        ("monotonicline" | "monotonic_line", Lang::En) => "Monotonic line".into(),
        ("alignedrectilinear" | "aligned_rectilinear", Lang::Zh) => "同向直线".into(),
        ("alignedrectilinear" | "aligned_rectilinear", Lang::En) => "Aligned rectilinear".into(),
        ("rectilinear", Lang::Zh) => "直线填充".into(),
        ("rectilinear", Lang::En) => "Rectilinear".into(),
        ("archimedeanchords" | "archimedean_chords", Lang::Zh) => "阿基米德螺线".into(),
        ("archimedeanchords" | "archimedean_chords", Lang::En) => "Archimedean chords".into(),
        ("hilbertcurve" | "hilbert_curve", Lang::Zh) => "希尔伯特曲线".into(),
        ("hilbertcurve" | "hilbert_curve", Lang::En) => "Hilbert curve".into(),
        ("octagramspiral" | "octagram_spiral", Lang::Zh) => "八角星螺线".into(),
        ("octagramspiral" | "octagram_spiral", Lang::En) => "Octagram spiral".into(),
        _ => sanitize_cli_text(raw),
    }
}

fn loc_thermal_window(raw: &str, lang: Lang) -> (&'static str, &'static str) {
    match raw {
        "GOLDEN" => (lang.pick("黄金温窗", "Golden"), "1;32"),
        "COLD" => (lang.pick("偏冷温窗", "Cold"), "1;33"),
        "WARM_RISK" => (lang.pick("偏热风险", "Warm Risk"), "1;31"),
        _ => (lang.pick("未知温窗", "Unknown"), "2"),
    }
}

fn loc_bridge_status(raw: &str, lang: Lang) -> (&'static str, &'static str) {
    match raw {
        "DOUBLE_ZERO" => (lang.pick("零缝零溢", "Zero-Gap Optimal"), "1;32"),
        "TANGENT_OK" => (lang.pick("丝径相切合格", "Tangent OK"), "1;32"),
        "MICRO_GAP" => (lang.pick("微小丝缝", "Micro-Gap"), "1;33"),
        "GAP_SPLIT" => (lang.pick("丝缝开裂风险", "Gap Split Risk"), "1;31"),
        "PLOW_DANGER" => (lang.pick("溢料铲丝风险", "Plow Risk"), "1;31"),
        _ => (lang.pick("待核验", "Review"), "33"),
    }
}

fn loc_risk_status(raw: &str, lang: Lang) -> (&'static str, &'static str) {
    match raw {
        "SAFE" => (lang.pick("安全", "Safe"), "1;32"),
        "MARGINAL_WARN" => (lang.pick("临界预警", "Marginal"), "1;33"),
        "WARP_RISK_FAIL" => (lang.pick("翘曲高风险", "Warp Risk"), "1;31"),
        "TIP_RISK_FAIL" => (lang.pick("倾倒高风险", "Tip Risk"), "1;31"),
        _ => (lang.pick("待核验", "Review"), "33"),
    }
}

fn loc_brim(raw: &str, lang: Lang) -> String {
    match (raw, lang) {
        ("no_brim", Lang::Zh) => "无裙边".into(),
        ("no_brim", Lang::En) => "No brim".into(),
        ("outer_only", Lang::Zh) => "仅外裙边".into(),
        ("outer_only", Lang::En) => "Outer brim only".into(),
        ("inner_only", Lang::Zh) => "仅内裙边".into(),
        ("inner_only", Lang::En) => "Inner brim only".into(),
        ("outer_and_inner", Lang::Zh) => "内外裙边".into(),
        ("outer_and_inner", Lang::En) => "Outer & inner brim".into(),
        ("auto_brim", Lang::Zh) => "自动裙边".into(),
        ("auto_brim", Lang::En) => "Auto brim".into(),
        (other, _) => sanitize_cli_text(other),
    }
}

fn loc_kinematics(raw: &str, lang: Lang) -> String {
    match (raw.to_ascii_lowercase().as_str(), lang) {
        ("corexy", Lang::Zh) => "CoreXY 架构".into(),
        ("corexy", Lang::En) => "CoreXY".into(),
        ("bedslinger" | "cartesian", Lang::Zh) => "龙门移动床架构".into(),
        ("bedslinger" | "cartesian", Lang::En) => "Bedslinger".into(),
        ("delta", Lang::Zh) => "并联臂架构".into(),
        ("delta", Lang::En) => "Delta".into(),
        _ => sanitize_cli_text(raw),
    }
}

fn loc_stickiness(raw: &str, lang: Lang) -> (&'static str, &'static str) {
    match raw.to_ascii_lowercase().as_str() {
        "high" => (lang.pick("高粘喷嘴", "High stickiness"), "33"),
        "medium" => (lang.pick("中粘喷嘴", "Medium stickiness"), "36"),
        "low" => (lang.pick("低粘喷嘴", "Low stickiness"), "32"),
        _ => (lang.pick("常规粘附", "Standard"), "2"),
    }
}

fn loc_retraction_mode(raw: &str, lang: Lang) -> String {
    match (raw.to_ascii_lowercase().as_str(), lang) {
        ("disabled", Lang::Zh) => "关闭 (强制回抽防粘嘴积料)".into(),
        ("disabled", Lang::En) => "Disabled (force retraction)".into(),
        ("enabled", Lang::Zh) => "允许开启".into(),
        ("enabled", Lang::En) => "Enabled".into(),
        _ => sanitize_cli_text(raw),
    }
}

fn loc_flow_mode(raw: &str, lang: Lang) -> String {
    match (raw, lang) {
        ("calibrated", Lang::Zh) => "标定流量基准".into(),
        ("calibrated", Lang::En) => "Calibrated flow baseline".into(),
        ("gcode", Lang::Zh) => "G-code 实际挤出倍率".into(),
        ("gcode", Lang::En) => "G-code E-multiplier".into(),
        _ => sanitize_cli_text(raw),
    }
}

fn loc_provenance(raw: &str, lang: Lang) -> String {
    match lang {
        Lang::Zh => {
            if raw == "tait_pvt_literature_model" {
                "Tait-PVT 文献热膨胀模型".into()
            } else if raw == "spool_measured_override" {
                "单卷实测热膨胀标定".into()
            } else if raw.contains("bambu_official_tds") {
                "拓竹官方物性表 + PVT 估算".into()
            } else if raw.contains("tds_") {
                "官方物性表 + PVT 估算".into()
            } else {
                "热膨胀物理模型估算".into()
            }
        }
        Lang::En => {
            if raw == "tait_pvt_literature_model" {
                "Tait-PVT literature model".into()
            } else if raw == "spool_measured_override" {
                "Spool-measured override".into()
            } else if raw.contains("bambu_official_tds") {
                "Bambu official TDS + PVT estimate".into()
            } else if raw.contains("tds_") {
                "Official TDS + PVT estimate".into()
            } else {
                sanitize_cli_text(&raw.replace('_', " "))
            }
        }
    }
}

fn loc_cooling_class(raw: &str, lang: Lang) -> String {
    match (raw, lang) {
        ("I_rigid_curl_sensitive", Lang::Zh) => "I 类 · 刚性防卷边敏感料".into(),
        ("I_rigid_curl_sensitive", Lang::En) => "Class I · Rigid curl-sensitive".into(),
        ("II_high_shrink_wrp_guarded", Lang::Zh) => "II 类 · 高收缩防翘曲料".into(),
        ("II_high_shrink_wrp_guarded", Lang::En) => "Class II · High-shrink warp-guarded".into(),
        ("III_elastomer_exception", Lang::Zh) => "III 类 · 弹性体特例".into(),
        ("III_elastomer_exception", Lang::En) => "Class III · Elastomer exception".into(),
        _ => sanitize_cli_text(raw),
    }
}

pub(crate) fn loc_infill_pattern(raw: &str, lang: Lang) -> String {
    match (raw.to_ascii_lowercase().as_str(), lang) {
        ("gyroid", Lang::Zh) => "螺旋体".into(),
        ("gyroid", Lang::En) => "Gyroid".into(),
        ("crosshatch", Lang::Zh) => "交叉网格".into(),
        ("crosshatch", Lang::En) => "Crosshatch".into(),
        ("3dhoneycomb", Lang::Zh) => "三维蜂窝".into(),
        ("3dhoneycomb", Lang::En) => "3D Honeycomb".into(),
        ("honeycomb", Lang::Zh) => "蜂窝".into(),
        ("honeycomb", Lang::En) => "Honeycomb".into(),
        ("grid", Lang::Zh) => "方格网格".into(),
        ("grid", Lang::En) => "Grid".into(),
        ("rectilinear", Lang::Zh) => "直线填充".into(),
        ("rectilinear", Lang::En) => "Rectilinear".into(),
        ("alignedrectilinear", Lang::Zh) => "同向直线".into(),
        ("alignedrectilinear", Lang::En) => "Aligned rectilinear".into(),
        ("cubic", Lang::Zh) => "立方体".into(),
        ("cubic", Lang::En) => "Cubic".into(),
        ("adaptivecubic", Lang::Zh) => "自适应立方".into(),
        ("adaptivecubic", Lang::En) => "Adaptive cubic".into(),
        ("triangles", Lang::Zh) => "三角形".into(),
        ("triangles", Lang::En) => "Triangles".into(),
        ("lightning", Lang::Zh) => "闪电填充".into(),
        ("lightning", Lang::En) => "Lightning".into(),
        ("line", Lang::Zh) => "单向折线".into(),
        ("line", Lang::En) => "Line".into(),
        _ => sanitize_cli_text(raw),
    }
}

pub(crate) fn loc_enclosure(raw: &str, lang: Lang) -> String {
    match (raw, lang) {
        ("enclosed_exhaust_100", Lang::Zh) => "封闭机箱 + 100% 排风".into(),
        ("enclosed_exhaust_100", Lang::En) => "Enclosed + 100% exhaust".into(),
        ("enclosed_sealed_warm", Lang::Zh) => "密闭保温仓 (关门闷仓)".into(),
        ("enclosed_sealed_warm", Lang::En) => "Sealed warm enclosure".into(),
        ("enclosed_passive", Lang::Zh) => "封闭机箱 (被动保温)".into(),
        ("enclosed_passive", Lang::En) => "Enclosed (passive warm)".into(),
        ("door_open_or_lid_vented", Lang::Zh) => "开门 / 掀顶盖通风".into(),
        ("door_open_or_lid_vented", Lang::En) => "Door open / lid vented".into(),
        ("open_frame", Lang::Zh) => "开放式机架".into(),
        ("open_frame", Lang::En) => "Open frame".into(),
        _ => sanitize_cli_text(raw),
    }
}

fn loc_hvac(raw: &str, lang: Lang) -> String {
    match (raw, lang) {
        ("unconditioned", Lang::Zh) => "自然室内 (无空调/除湿)".into(),
        ("unconditioned", Lang::En) => "Unconditioned room".into(),
        ("ac_cool", Lang::Zh) => "空调制冷".into(),
        ("ac_cool", Lang::En) => "Air-conditioned (cooling)".into(),
        ("heating", Lang::Zh) => "室内供暖".into(),
        ("heating", Lang::En) => "Indoor heating".into(),
        ("dehumidified", Lang::Zh) => "独立除湿环境".into(),
        ("dehumidified", Lang::En) => "Dehumidified room".into(),
        _ => sanitize_cli_text(raw),
    }
}

fn loc_ambient_source(raw: &str, lang: Lang) -> (String, String) {
    match (raw, lang) {
        ("nominal_default", Lang::Zh) => ("标准基准默认值 (离线)".into(), "基准默认".into()),
        ("nominal_default", Lang::En) => ("Nominal default (offline)".into(), "Nominal".into()),
        ("cached_weather", Lang::Zh) => ("本地缓存气象数据".into(), "缓存气象".into()),
        ("cached_weather", Lang::En) => ("Cached local weather".into(), "Cached".into()),
        ("live_open_meteo", Lang::Zh) => ("实时气象观测 (Open-Meteo)".into(), "实时气象".into()),
        ("live_open_meteo", Lang::En) => ("Live weather (Open-Meteo)".into(), "Live".into()),
        ("readiness_snapshot", Lang::Zh) => ("打印账本环境快照".into(), "账本快照".into()),
        ("readiness_snapshot", Lang::En) => ("Readiness ledger snapshot".into(), "Snapshot".into()),
        (other, _) => {
            let s = sanitize_cli_text(other);
            (s.clone(), s)
        }
    }
}

fn loc_intent(raw: &str, lang: Lang) -> String {
    match (raw, lang) {
        ("functional_indoor", Lang::Zh) => "室内功能件".into(),
        ("functional_indoor", Lang::En) => "Functional (indoor)".into(),
        ("functional_outdoor_warm" | "functional_outdoor", Lang::Zh) => "户外 / 温热功能件".into(),
        ("functional_outdoor_warm" | "functional_outdoor", Lang::En) => {
            "Functional (outdoor / warm)".into()
        }
        ("functional_high_temp" | "high_temp", Lang::Zh) => "高温服役功能件".into(),
        ("functional_high_temp" | "high_temp", Lang::En) => "Functional (high-temp)".into(),
        ("prototype_fit_test", Lang::Zh) => "试装打样件".into(),
        ("prototype_fit_test", Lang::En) => "Prototype fit test".into(),
        ("cosmetic", Lang::Zh) => "外观展示件".into(),
        ("cosmetic", Lang::En) => "Cosmetic display".into(),
        ("load_bearing", Lang::Zh) => "承力结构件".into(),
        ("load_bearing", Lang::En) => "Load-bearing".into(),
        _ => sanitize_cli_text(raw),
    }
}

fn loc_gate_code(raw: &str, lang: Lang) -> (String, &'static str) {
    match (raw, lang) {
        ("CHAMBER-OK", Lang::Zh) => ("通过 · 腔温处于安全窗口".into(), "1;32"),
        ("CHAMBER-OK", Lang::En) => ("PASS · Chamber within safe window".into(), "1;32"),
        ("CHAMBER-01", Lang::Zh) => ("阻断 · 腔温过高 (热蠕变堵头风险)".into(), "1;31"),
        ("CHAMBER-01", Lang::En) => ("FAIL · Chamber too hot (heat-creep risk)".into(), "1;31"),
        ("CHAMBER-02", Lang::Zh) => ("阻断 · 腔温过低 (翘曲层裂风险)".into(), "1;31"),
        ("CHAMBER-02", Lang::En) => ("FAIL · Chamber too cold (warp/delam risk)".into(), "1;31"),
        ("HDT-OK", Lang::Zh) => ("通过 · 耐热裕度充足".into(), "1;32"),
        ("HDT-OK", Lang::En) => ("PASS · Adequate thermal margin".into(), "1;32"),
        ("HDT-01", Lang::Zh) => ("阻断 · 耐热裕度不足".into(), "1;31"),
        ("HDT-01", Lang::En) => ("FAIL · Insufficient thermal margin".into(), "1;31"),
        ("HDT-01-PROTOTYPE-EXEMPT", Lang::Zh) => {
            ("放行 · 试装打样豁免 (严禁高温实服)".into(), "1;33")
        }
        ("HDT-01-PROTOTYPE-EXEMPT", Lang::En) => (
            "EXEMPT · Prototype fit test only (no hot service)".into(),
            "1;33",
        ),
        ("HDT-01-ELASTOMER", Lang::Zh) => ("提示 · 弹性体无刚性热变形点".into(), "36"),
        ("HDT-01-ELASTOMER", Lang::En) => ("INFO · Elastomer (no rigid HDT)".into(), "36"),
        (other, _) => (sanitize_cli_text(other), "2"),
    }
}

fn loc_dlm_stage(raw: &str, lang: Lang) -> String {
    match (raw, lang) {
        ("none_already_safe", Lang::Zh) => "无需改模 (当前已达标)".into(),
        ("none_already_safe", Lang::En) => "No geometry change needed".into(),
        ("stage1_step_transition", Lang::Zh) => "第 1 级 · 台阶过渡卸荷".into(),
        ("stage1_step_transition", Lang::En) => "Stage 1 · Step transition relief".into(),
        ("stage2_cascade_step_and_span", Lang::Zh) => "第 2 级 · 台阶过渡 + 跨度分段联动".into(),
        ("stage2_cascade_step_and_span", Lang::En) => "Stage 2 · Step + span cascade relief".into(),
        ("stage2_span_relief", Lang::Zh) => "第 2 级 · 连续跨度截断卸荷".into(),
        ("stage2_span_relief", Lang::En) => "Stage 2 · Continuous span relief".into(),
        _ => sanitize_cli_text(raw),
    }
}

fn loc_transition_kind(raw: &str, lang: Lang) -> String {
    match (raw, lang) {
        ("none", Lang::Zh) => "无".into(),
        ("none", Lang::En) => "None".into(),
        ("fillet", Lang::Zh) => "过渡圆角".into(),
        ("fillet", Lang::En) => "Fillet".into(),
        ("chamfer_45deg", Lang::Zh) => "45° 过渡倒角".into(),
        ("chamfer_45deg", Lang::En) => "45° chamfer".into(),
        _ => sanitize_cli_text(raw),
    }
}

fn loc_pareto_status(raw: &str, lang: Lang) -> (&'static str, &'static str) {
    match raw {
        "FEASIBLE" => (lang.pick("可行", "Feasible"), "1;32"),
        "PARETO_INFEASIBLE" => (
            lang.pick(
                "几何不可行 (需换料或升温保温仓)",
                "Infeasible (change material or heat chamber)",
            ),
            "1;31",
        ),
        _ => (lang.pick("待核验", "Review"), "33"),
    }
}

fn loc_crosstalk_name(code: &str, lang: Lang) -> &'static str {
    match (code, lang) {
        ("C1_brg", Lang::Zh) => "桥接冷却联动",
        ("C1_brg", Lang::En) => "Bridge cooling",
        ("C2_ohc", Lang::Zh) => "悬垂风扇耦合",
        ("C2_ohc", Lang::En) => "Overhang cooling",
        ("C3_str_abl", Lang::Zh) => "喷嘴防拉丝温窗",
        ("C3_str_abl", Lang::En) => "Nozzle temp window",
        ("C4_mlt", Lang::Zh) => "最小层时与固化",
        ("C4_mlt", Lang::En) => "Min layer time",
        ("C5_spd_mvs", Lang::Zh) => "内墙流量与芯温",
        ("C5_spd_mvs", Lang::En) => "Flow & core temp",
        ("C6_sc_thin", Lang::Zh) => "宽厚比与斜接缝",
        ("C6_sc_thin", Lang::En) => "Aspect ratio & scarf",
        (_, Lang::Zh) => "耦合校核项",
        (_, Lang::En) => "Coupling check",
    }
}

fn loc_crosstalk_unit(unit: &str, lang: Lang) -> &'static str {
    match (unit, lang) {
        ("mm/s", _) => "mm/s",
        ("C", _) => "°C",
        ("K", _) => "K",
        ("s", _) => "s",
        ("sf_or_s", Lang::Zh) => "×",
        ("sf_or_s", Lang::En) => "x",
        ("ratio_or_deg", _) => "°",
        _ => "",
    }
}

fn loc_anneal_note(raw: &str, chi: f64, lang: Lang) -> String {
    let level = if raw.starts_with("LOW_ISOTROPIC") {
        lang.pick(
            "低形变风险 (各向同性填充)",
            "Low distortion (isotropic infill)",
        )
    } else if raw.starts_with("MODERATE") {
        lang.pick("中等形变风险", "Moderate distortion risk")
    } else if raw.starts_with("HIGH_ANISOTROPIC") {
        lang.pick(
            "高形变风险 (直线各向异性填充)",
            "High distortion (linear infill)",
        )
    } else {
        lang.pick("参考评估", "Advisory")
    };
    let suffix = raw.split_once('|').map(|(_, r)| r.trim()).unwrap_or("");
    match lang {
        Lang::Zh => {
            if suffix.is_empty() {
                format!("{level} (收缩因子 {})", fmt_num(chi, 2))
            } else {
                format!("{level} · {}", sanitize_cli_text(suffix))
            }
        }
        Lang::En => {
            // Keep clean quantitative guidance without broken CJK stripping artifacts
            let temp_hint = suffix
                .split_whitespace()
                .find(|tok| tok.contains("°C"))
                .map(|t| t.trim_matches(|c: char| matches!(c, '(' | ')' | ',' | ';')));
            match temp_hint {
                Some(t) => format!(
                    "{level} (infill factor {}) · sub-Tg stress relief {t} (advisory, zero credit)",
                    fmt_num(chi, 2)
                ),
                None => format!(
                    "{level} (infill factor {}) · advisory only (zero as-printed strength credit)",
                    fmt_num(chi, 2)
                ),
            }
        }
    }
}

fn clean_alert_text(raw: &str, lang: Lang) -> String {
    let base = localize_message(raw, lang);
    let localized = match lang {
        Lang::Zh => base
            .replace("在 enclosed_exhaust_100 下", "在封闭机箱排风模式下")
            .replace("在 enclosed_sealed_warm 下", "在密闭保温仓模式下")
            .replace("在 door_open_or_lid_vented 下", "在开门/掀顶盖通风模式下")
            .replace("在 open_frame 下", "在开放式机架模式下")
            .replace("(enclosed_sealed_warm, ", "(密闭保温仓, ")
            .replace("当前 open_frame", "当前开放式机架")
            .replace("当前 door_open_or_lid_vented", "当前开门/掀顶盖通风")
            .replace(
                "已按 prototype_fit_test 试装打样放行",
                "已按试装打样模式放行",
            ),
        Lang::En => base
            .replace("enclosed_exhaust_100", "enclosed + 100% exhaust")
            .replace("enclosed_sealed_warm", "sealed warm enclosure")
            .replace("door_open_or_lid_vented", "door open / lid vented")
            .replace("open_frame", "open frame"),
    };
    sanitize_cli_text(&localized)
}

fn extract_paren_inner(raw: &str) -> Option<&str> {
    let start = raw.find('(')?;
    let end = raw.rfind(')')?;
    (end > start + 1).then_some(&raw[start + 1..end])
}

fn loc_speed_limiting_factor(raw: &str, lang: Lang) -> String {
    let detail = extract_paren_inner(raw).unwrap_or("");
    if raw.starts_with("ambient_summer_derate") {
        let phi = detail.strip_prefix("phi=").unwrap_or(detail);
        return match lang {
            Lang::Zh => format!("高温环境触发流速保守降额 (缩放因子 {phi})"),
            Lang::En => format!("Warm-ambient flow derating active (scale {phi})"),
        };
    }
    if raw.starts_with("v1_chord_l2") {
        let r = detail.strip_prefix("R=").unwrap_or(detail);
        return match lang {
            Lang::Zh => format!("外墙小圆孔防抽弦限速已介入 (半径 {r})"),
            Lang::En => format!("Outer-wall concave-hole chord-pulling speed cap active (R={r})"),
        };
    }
    if raw == "v1_outer_q_cap" {
        return lang
            .pick(
                "外墙速度受 65% 最大体积流量上限约束",
                "Outer-wall speed capped by 65% max volumetric flow limit",
            )
            .to_string();
    }
    if raw.starts_with("v1_vlh_squeeze_outer") {
        let h = detail.strip_prefix("H=").unwrap_or(detail);
        return match lang {
            Lang::Zh => format!("薄层外墙防铲料挤压限速已介入 (层高 {h})"),
            Lang::En => format!("Thin-layer outer-wall squeeze speed cap active (H={h})"),
        };
    }
    if raw.starts_with("v1_owq_vlh_lock") {
        return match lang {
            Lang::Zh => format!("变层高外墙光泽流量一致锁已介入 (上限 {detail})"),
            Lang::En => format!("VLH outer-wall sheen flow-ratio lock active (cap {detail})"),
        };
    }
    if raw.starts_with("v2_chord_l1") {
        let r = detail.strip_prefix("R=").unwrap_or(detail);
        return match lang {
            Lang::Zh => format!("首层小圆孔防抽弦限速已介入 (半径 {r})"),
            Lang::En => format!("First-layer concave-hole chord-pulling speed cap active (R={r})"),
        };
    }
    if raw.starts_with("v3_vlh_squeeze_cap") {
        let h = detail.strip_prefix("H=").unwrap_or(detail);
        return match lang {
            Lang::Zh => format!("薄层内墙与填充挤压限速已介入 (层高 {h})"),
            Lang::En => format!("Thin-layer internal squeeze speed cap active (H={h})"),
        };
    }
    if raw.starts_with("v4_tip_slend_accel") {
        return match lang {
            Lang::Zh => format!("高瘦件防倾倒加速度限幅已介入 ({detail})"),
            Lang::En => format!("Tall-part tipping acceleration cap active ({detail})"),
        };
    }
    if raw.starts_with("v5_mlt_clamp") {
        return match lang {
            Lang::Zh => format!("最小层时间防过热坍塌限速已介入 ({detail})"),
            Lang::En => format!("Minimum layer-time cooling speed clamp active ({detail})"),
        };
    }
    clean_alert_text(raw, lang)
}

fn loc_ilf_ambient_note(raw: &str, lang: Lang) -> String {
    if let Some(rest) = raw.strip_prefix("ambient_tighten:") {
        let cleaned = rest
            .replace("k_plow_cap 收紧 ", "")
            .replace("T_ch=", "")
            .replace("ξ_moist=", "");
        let parts: Vec<&str> = cleaned.split("->").collect();
        let delta = parts.get(1).map(|s| s.trim()).unwrap_or("");
        return match lang {
            Lang::Zh => format!("湿热环境收紧首层防铲料流量上限 ({delta})"),
            Lang::En => format!("Warm/humid ambient tightened first-layer plow cap ({delta})"),
        };
    }
    clean_alert_text(raw, lang)
}

fn loc_vlh_violation(raw: &str, mat: &str, dn: f64, h_min: f64, lang: Lang) -> String {
    if raw.starts_with("VLH-CF-MIN-01") {
        let h_val = raw
            .split("H=")
            .nth(1)
            .and_then(|s| s.split_whitespace().next())
            .unwrap_or("?");
        return match lang {
            Lang::Zh => format!(
                "VLH-CF-MIN-01: 层高 {h_val} mm 低于 {mat} 在 {} mm 喷嘴下的最低安全层高 {} mm",
                fmt_num(dn, 2),
                fmt_num(h_min, 3),
            ),
            Lang::En => format!(
                "VLH-CF-MIN-01: Layer height {h_val} mm is below {mat} minimum safe floor ({} mm on {} mm nozzle)",
                fmt_num(h_min, 3),
                fmt_num(dn, 2),
            ),
        };
    }
    if raw.starts_with("VLH-STEP-01") {
        let jump = raw
            .split_whitespace()
            .find(|t| t.contains("->"))
            .unwrap_or("?");
        let ratio = raw
            .split("比值 ")
            .nth(1)
            .and_then(|s| s.split_whitespace().next())
            .unwrap_or("?");
        let mid = raw
            .split("约 ")
            .nth(1)
            .and_then(|s| s.split_whitespace().next())
            .unwrap_or("?");
        return match lang {
            Lang::Zh => format!(
                "VLH-STEP-01: 相邻层高跳变 {jump} mm (比值 {ratio} 超过 2× 上限, 建议插入约 {mid} mm 过渡层高)"
            ),
            Lang::En => format!(
                "VLH-STEP-01: Adjacent layer-height jump {jump} mm ({ratio} exceeds 2x cap; insert an intermediate band near {mid} mm)"
            ),
        };
    }
    if raw.starts_with("VLH-OWQ-01") {
        let owq = raw
            .split("owQ=")
            .nth(1)
            .and_then(|s| s.split_whitespace().next())
            .unwrap_or("?");
        let cap = raw
            .split("上限 ")
            .nth(1)
            .and_then(|s| s.split_whitespace().next())
            .unwrap_or("1.45x");
        return match lang {
            Lang::Zh => format!("VLH-OWQ-01: 多档变层高外墙体积流量比 {owq} 超出上限 {cap}"),
            Lang::En => {
                format!("VLH-OWQ-01: Multi-band outer-wall flow ratio {owq} exceeds {cap} limit")
            }
        };
    }
    if raw.contains("0.75*D_n") {
        let h_val = raw
            .split("H=")
            .nth(1)
            .and_then(|s| s.split_whitespace().next())
            .unwrap_or("?");
        return match lang {
            Lang::Zh => format!(
                "层高 {h_val} mm 超出 0.75 倍喷嘴直径上限 ({} mm), 易导致层间结合失效",
                fmt_num(0.75 * dn, 2)
            ),
            Lang::En => format!(
                "Layer height {h_val} mm exceeds 0.75x nozzle ceiling ({} mm), risking weak interlayer bonding",
                fmt_num(0.75 * dn, 2)
            ),
        };
    }
    clean_alert_text(raw, lang)
}

// ---------------------------------------------------------------------------
// 1. ILF (Initial Layer Flow)
// ---------------------------------------------------------------------------

fn render_ilf(material: &str, v: &Value, lang: Lang, color: bool) -> Vec<String> {
    let mat = get_str(v, "material_id").unwrap_or(material);
    let bed = loc_plate(get_str(v, "bed_type").unwrap_or("Engineering Plate"), lang);
    let (win_label, win_sgr) =
        loc_thermal_window(get_str(v, "thermal_window_status").unwrap_or(""), lang);
    let plow_risk = get_bool(v, "plow_risk").unwrap_or(false);
    let clamped = get_bool(v, "clamped_by_plow_cap").unwrap_or(false);

    let (right_plain, right_styled) = if plow_risk {
        badge(
            &format!("! {} · {mat}", lang.pick("铲料风险", "Plow Risk")),
            "1;31",
            color,
        )
    } else {
        badge(&format!("✓ {win_label} · {mat}"), win_sgr, color)
    };
    let mut lines = header_lines(
        lang.pick("首层流量求解", "First-Layer Flow"),
        &right_plain,
        Some(&right_styled),
        color,
        lang,
    );
    let w = lw(lang);

    let k_final = get_f64(v, "k_final").unwrap_or(1.0);
    let k_min = get_f64(v, "k_min").unwrap_or(0.95);
    let k_cap = get_f64(v, "k_plow_cap").unwrap_or(1.05);
    let k_raw = get_f64(v, "k_raw").unwrap_or(k_final);
    let eff = get_f64(v, "effective_first_layer_flow").unwrap_or(k_final);
    let fr = get_f64(v, "filament_flow_ratio").unwrap_or(1.0);
    let dn = get_f64(v, "nozzle_diameter_mm").unwrap_or(0.4);
    let t_init = get_f64(v, "initial_layer_temp_c").unwrap_or(0.0);
    let t_noz = get_f64(v, "nozzle_temp_c").unwrap_or(t_init);
    let mvs = get_f64(v, "max_volumetric_speed_mm3s").unwrap_or(0.0);

    lines.push(kv_line(
        lang.pick("耗材与热床", "Material & plate"),
        &format!(
            "{} · {bed} · {} mm {} · {}°C",
            paint(mat, "1", color),
            fmt_num(dn, 2),
            lang.pick("喷嘴", "nozzle"),
            fmt_num(t_init, 1),
        ),
        w,
        color,
    ));
    let clamp_note = if clamped {
        format!(
            " · {}",
            paint(
                lang.pick("已触发防铲料限幅", "clamped by plow cap"),
                "33",
                color
            )
        )
    } else {
        String::new()
    };
    lines.push(kv_line(
        lang.pick("推荐首层流量", "Recommended flow"),
        &format!(
            "{} ({} {} · {} {}–{}){}",
            paint(&fmt_num(k_final, 4), "1;36", color),
            lang.pick("理论", "raw"),
            fmt_num(k_raw, 4),
            lang.pick("安全窗", "window"),
            fmt_num(k_min, 3),
            fmt_num(k_cap, 3),
            clamp_note
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("综合实际流量", "Effective flow"),
        &format!(
            "{} ({} {} · {} {} mm³/s)",
            paint(&fmt_num(eff, 4), "1", color),
            lang.pick("耗材流量比", "filament flow"),
            fmt_num(fr, 4),
            lang.pick("最大体积流量", "max flow"),
            fmt_num(mvs, 1),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("首层几何速度", "First layer"),
        &format!(
            "{} {} mm · {} {} mm ({} {}) · {} {} mm · {} mm/s",
            lang.pick("层高", "H"),
            fmt_num(get_f64(v, "initial_layer_height_mm").unwrap_or(0.2), 3),
            lang.pick("线宽", "W"),
            fmt_num(get_f64(v, "initial_layer_line_width_mm").unwrap_or(0.45), 3),
            lang.pick("宽厚比", "W/H"),
            fmt_num(get_f64(v, "aspect_ratio_w_h").unwrap_or(0.0), 2),
            lang.pick("间距", "spacing"),
            fmt_num(get_f64(v, "initial_layer_spacing_mm").unwrap_or(0.0), 4),
            fmt_num(get_f64(v, "initial_layer_speed_mm_s").unwrap_or(0.0), 1),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("稳态参考参数", "Steady-state ref"),
        &format!(
            "{} {} mm · {} {} mm · {} mm/s · {} {}°C ({})",
            lang.pick("层高", "H"),
            fmt_num(get_f64(v, "steady_layer_height_mm").unwrap_or(0.2), 3),
            lang.pick("线宽", "W"),
            fmt_num(get_f64(v, "steady_line_width_mm").unwrap_or(0.45), 3),
            fmt_num(get_f64(v, "steady_speed_mm_s").unwrap_or(0.0), 1),
            lang.pick("喷嘴", "nozzle"),
            fmt_num(t_noz, 1),
            paint(win_label, win_sgr, color),
        ),
        w,
        color,
    ));
    let plow_text = if plow_risk {
        paint(
            lang.pick(
                "存在铲料风险 (建议降低首层流量或抬高首层高)",
                "Elevated plow risk",
            ),
            "1;31",
            color,
        )
    } else {
        paint(
            lang.pick("安全 (未触发铲料风险)", "Safe (no plow risk)"),
            "32",
            color,
        )
    };
    lines.push(kv_line(
        lang.pick("铲料风险评估", "Plow risk"),
        &plow_text,
        w,
        color,
    ));

    lines.push(String::new());
    lines.push(section_heading(
        lang.pick("修正因子分解", "Correction Factors"),
        color,
    ));
    lines.push(kv_line(
        lang.pick("几何与热床", "Geometry & plate"),
        &format!(
            "{} {} · {} {} ({} {} mm)",
            lang.pick("几何补偿", "geometry"),
            fmt_num(get_f64(v, "f_geo").unwrap_or(1.0), 4),
            lang.pick("面板补偿", "plate"),
            fmt_num(get_f64(v, "f_plate").unwrap_or(1.0), 4),
            lang.pick("有效粗糙度", "roughness"),
            fmt_num(get_f64(v, "h_bed_eff_mm").unwrap_or(0.0), 4),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("流变与热态", "Rheology & temp"),
        &format!(
            "{} {} · {} {} · {} {}",
            lang.pick("剪切稀化", "shear"),
            fmt_num(get_f64(v, "f_shear").unwrap_or(1.0), 4),
            lang.pick("模口膨胀", "die swell"),
            fmt_num(get_f64(v, "f_swell").unwrap_or(1.0), 4),
            lang.pick("热态修正", "thermal"),
            fmt_num(get_f64(v, "f_therm").unwrap_or(1.0), 4),
        ),
        w,
        color,
    ));

    if let Some(notes) = v.get("ambient_notes").and_then(Value::as_array) {
        for note in notes {
            if let Some(s) = note.as_str() {
                let text = loc_ilf_ambient_note(s, lang);
                if !text.is_empty() {
                    lines.push(warn_line(&text, color));
                }
            }
        }
    }
    lines
}

// ---------------------------------------------------------------------------
// 2. Bridge Physics
// ---------------------------------------------------------------------------

fn render_bridge(material: &str, v: &Value, lang: Lang, color: bool) -> Vec<String> {
    let mat = get_str(v, "material_id").unwrap_or(material);
    let status_raw = get_str(v, "status").unwrap_or("");
    let (st_label, st_sgr) = loc_bridge_status(status_raw, lang);
    let icon = match status_raw {
        "DOUBLE_ZERO" | "TANGENT_OK" => "✓",
        "MICRO_GAP" => "!",
        _ => "✗",
    };
    let (right_plain, right_styled) = badge(&format!("{icon} {st_label} · {mat}"), st_sgr, color);
    let mut lines = header_lines(
        lang.pick("桥接物理与热膨胀", "Bridge Physics & Swell"),
        &right_plain,
        Some(&right_styled),
        color,
        lang,
    );
    let w = lw(lang);

    let bf = get_f64(v, "bridge_flow").unwrap_or(1.0);
    let k_cpl = get_f64(v, "coupled_tangent_flow").unwrap_or(bf);
    let k_cold = get_f64(v, "cold_tangent_flow").unwrap_or(bf);
    let k_gc = get_f64(v, "gcode_coupled_tangent_flow").unwrap_or(bf);
    let gc_e = get_f64(v, "gcode_e_multiplier").unwrap_or(1.0);
    let d_th = get_f64(v, "thermal_wire_diameter_mm").unwrap_or(0.0);
    let d_cold = get_f64(v, "cold_wire_diameter_mm").unwrap_or(0.0);
    let sp = get_f64(v, "spacing_mm").unwrap_or(0.0);
    let gap = get_f64(v, "wire_gap_mm").unwrap_or(0.0);
    let anc_r = get_f64(v, "anchor_volume_ratio").unwrap_or(1.0);
    let anc_ov = get_f64(v, "anchor_overflow_pct").unwrap_or(0.0);
    let ib_ov = get_f64(v, "internal_bridge_anchor_overflow_pct").unwrap_or(0.0);
    let thin_haz = get_bool(v, "thin_layer_bridge_hazard").unwrap_or(false);

    lines.push(kv_line(
        lang.pick("工艺条件", "Process setup"),
        &format!(
            "{} · {} mm {} · {} {} mm · {} {} mm · {}°C",
            paint(mat, "1", color),
            fmt_num(get_f64(v, "nozzle_diameter_mm").unwrap_or(0.4), 2),
            lang.pick("喷嘴", "nozzle"),
            lang.pick("层高", "H"),
            fmt_num(get_f64(v, "layer_height_mm").unwrap_or(0.2), 3),
            lang.pick("实心线宽", "solid W"),
            fmt_num(get_f64(v, "solid_infill_width_mm").unwrap_or(0.33), 3),
            fmt_num(get_f64(v, "nozzle_temp_c").unwrap_or(0.0), 1),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("推荐桥接流量", "Bridge flow"),
        &format!(
            "{} ({} {} · {} {} · {} {})",
            paint(&fmt_num(bf, 3), "1;36", color),
            lang.pick("热耦合相切", "coupled"),
            fmt_num(k_cpl, 3),
            lang.pick("冷态相切", "cold"),
            fmt_num(k_cold, 3),
            lang.pick("G-code 耦合", "G-code"),
            fmt_num(k_gc, 3),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("丝径与丝缝", "Wire & gap"),
        &format!(
            "{} {} mm ({} {} mm) · {} {} mm · {} {} mm",
            lang.pick("热态丝径", "hot dia"),
            paint(&fmt_num(d_th, 4), "1", color),
            lang.pick("冷态", "cold"),
            fmt_num(d_cold, 4),
            lang.pick("中心距", "spacing"),
            fmt_num(sp, 4),
            lang.pick("丝缝", "gap"),
            fmt_num(gap, 4),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("锚固与挤出", "Anchor & extrude"),
        &format!(
            "{} {} ({} {}%) · {} {} · {} {} mm²",
            lang.pick("体积比", "vol ratio"),
            fmt_num(anc_r, 3),
            lang.pick("溢料", "overflow"),
            fmt_num(anc_ov, 2),
            lang.pick("G-code 倍率", "E-mult"),
            fmt_num(gc_e, 4),
            lang.pick("基准截面", "base area"),
            fmt_num(get_f64(v, "base_area_mm2").unwrap_or(0.0), 4),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("内部桥接参考", "Internal bridge"),
        &format!(
            "{} {} mm · {} {} mm · {} {}%",
            lang.pick("丝径", "bead"),
            fmt_num(get_f64(v, "internal_bridge_bead_mm").unwrap_or(0.0), 4),
            lang.pick("间距", "spacing"),
            fmt_num(get_f64(v, "internal_bridge_spacing_mm").unwrap_or(0.0), 4),
            lang.pick("锚固溢料", "anchor overflow"),
            fmt_num(ib_ov, 1),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("环境与标定", "Ambient & mode"),
        &format!(
            "{} {}°C ({} {} K) · {} ({} {})",
            lang.pick("估算腔温", "chamber"),
            fmt_num(get_f64(v, "ambient_chamber_temp_c").unwrap_or(0.0), 2),
            lang.pick("冷却裕度", "cooling margin"),
            fmt_num(get_f64(v, "ambient_cooling_margin_k").unwrap_or(0.0), 2),
            loc_flow_mode(get_str(v, "flow_ratio_mode").unwrap_or("calibrated"), lang),
            lang.pick("耗材流量比", "flow ratio"),
            fmt_num(get_f64(v, "filament_flow_ratio").unwrap_or(1.0), 3),
        ),
        w,
        color,
    ));

    if thin_haz {
        lines.push(warn_line(
            lang.pick(
                "当前层高过薄 (< 0.45×喷嘴径), 悬空桥接存在断丝与塌陷风险",
                "Thin-layer bridge hazard (< 0.45x nozzle): risk of sagging or snapped strands",
            ),
            color,
        ));
    }

    if let Some(th) = v.get("thermal").filter(|x| x.is_object()) {
        let (tw_label, tw_sgr) =
            loc_thermal_window(get_str(th, "thermal_window_status").unwrap_or(""), lang);
        lines.push(String::new());
        lines.push(section_heading(
            lang.pick("热膨胀耦合模型", "Thermal Expansion Model"),
            color,
        ));
        lines.push(kv_line(
            lang.pick("热窗与密度", "Window & density"),
            &format!(
                "{} · {} {} g/cm³ · {}°C",
                paint(tw_label, tw_sgr, color),
                lang.pick("熔体密度", "melt density"),
                fmt_num(get_f64(th, "melt_density_g_cm3").unwrap_or(0.0), 3),
                fmt_num(get_f64(th, "temp_c").unwrap_or(0.0), 1),
            ),
            w,
            color,
        ));
        lines.push(kv_line(
            lang.pick("总热膨胀倍率", "Total expansion"),
            &format!(
                "{} (+{}%) · {} {} · {} {} · {} {}",
                paint(
                    &fmt_num(get_f64(th, "total_factor").unwrap_or(1.0), 4),
                    "1",
                    color
                ),
                fmt_num(get_f64(th, "total_expansion_pct").unwrap_or(0.0), 2),
                lang.pick("热体积", "PVT"),
                fmt_num(get_f64(th, "pvt_factor").unwrap_or(1.0), 4),
                lang.pick("粘弹", "visco"),
                fmt_num(get_f64(th, "visco_factor").unwrap_or(1.0), 4),
                lang.pick("骤冷保留", "quench"),
                fmt_num(get_f64(th, "quench_retention").unwrap_or(1.0), 3),
            ),
            w,
            color,
        ));
        lines.push(kv_line(
            lang.pick("热模型来源", "Model provenance"),
            &loc_provenance(get_str(th, "expansion_provenance").unwrap_or(""), lang),
            w,
            color,
        ));
    }

    lines
}

// ---------------------------------------------------------------------------
// 3. VLH Safe Speed & Thin-Layer Stack Plan
// ---------------------------------------------------------------------------

fn render_vlh(material: &str, v: &Value, lang: Lang, color: bool) -> Vec<String> {
    let mat = get_str(v, "material_id").unwrap_or(material);
    let plan = v.get("multi_vlh_stack_plan");
    let feasible = plan.and_then(|p| get_bool(p, "feasible")).unwrap_or(true);
    let (right_plain, right_styled) = if feasible {
        badge(
            &format!("✓ {} · {mat}", lang.pick("方案可行", "Feasible")),
            "1;32",
            color,
        )
    } else {
        badge(
            &format!("✗ {} · {mat}", lang.pick("存在越界", "Violations")),
            "1;31",
            color,
        )
    };
    let mut lines = header_lines(
        lang.pick("变层高与薄层安全预算", "VLH & Thin-Layer Plan"),
        &right_plain,
        Some(&right_styled),
        color,
        lang,
    );
    let w = lw(lang);

    let eval_h = get_f64(v, "evaluated_thin_height_mm").unwrap_or(0.12);
    let h_min = get_f64(v, "min_safe_layer_height_mm").unwrap_or(0.10);
    let dn = get_f64(v, "nozzle_diameter_mm").unwrap_or(0.4);
    let dwell_v = get_f64(v, "post_bridge_dwell_recovery_speed_mm_s").unwrap_or(0.0);
    let (stick_label, stick_sgr) = plan
        .and_then(|p| get_str(p, "metal_stickiness"))
        .map(|s| loc_stickiness(s, lang))
        .unwrap_or((lang.pick("常规", "Standard"), "2"));
    let is_cf = plan.and_then(|p| get_bool(p, "is_cf")).unwrap_or(false);

    lines.push(kv_line(
        lang.pick("耗材与喷嘴", "Material & nozzle"),
        &format!(
            "{} ({} · {}) · {} mm {}",
            paint(mat, "1", color),
            paint(stick_label, stick_sgr, color),
            if is_cf {
                lang.pick("纤维增强", "fiber-filled")
            } else {
                lang.pick("非纤维", "unfilled")
            },
            fmt_num(dn, 2),
            lang.pick("喷嘴", "nozzle"),
        ),
        w,
        color,
    ));
    let buf_z = plan
        .and_then(|p| get_f64(p, "first_layer_buffer_min_z_mm"))
        .unwrap_or(0.6);
    lines.push(kv_line(
        lang.pick("层高安全边界", "Height bounds"),
        &format!(
            "{} {} mm · {} {} mm · {} >= {} mm",
            lang.pick("最低安全层高", "min safe"),
            paint(&fmt_num(h_min, 3), "1", color),
            lang.pick("评估薄层", "eval thin"),
            paint(&fmt_num(eval_h, 3), "36", color),
            lang.pick("首层缓冲 Z", "first-layer buffer"),
            fmt_num(buf_z, 2),
        ),
        w,
        color,
    ));
    if let Some(p) = plan {
        let step_r = get_f64(p, "max_adjacent_step_ratio").unwrap_or(1.0);
        let ow_qr = get_f64(p, "outer_wall_q_ratio").unwrap_or(1.0);
        let order = p
            .get("recommended_transition_order_mm")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_f64)
                    .map(|x| format!("{} mm", fmt_num(x, 3)))
                    .collect::<Vec<_>>()
                    .join(" → ")
            })
            .unwrap_or_default();
        lines.push(kv_line(
            lang.pick("相邻层跃迁", "Band transition"),
            &format!(
                "{} {}× · {} {}×{}",
                lang.pick("最大层高比", "max step"),
                fmt_num(step_r, 3),
                lang.pick("外墙流量比", "outer-wall Q ratio"),
                fmt_num(ow_qr, 3),
                if order.is_empty() {
                    String::new()
                } else {
                    format!(" · {order}")
                }
            ),
            w,
            color,
        ));
    }
    lines.push(kv_line(
        lang.pick("桥后恢复速度", "Post-bridge speed"),
        &format!("{} mm/s", paint(&fmt_num(dwell_v, 1), "1", color)),
        w,
        color,
    ));
    let scarf_text = match v.get("scarf_clearance_override").filter(|x| x.is_object()) {
        Some(sc) => {
            let iw = get_bool(sc, "seam_slope_inner_walls").unwrap_or(false);
            let sh = get_str(sc, "seam_slope_start_height").unwrap_or("-");
            format!(
                "{}: {} · {}: {}",
                lang.pick("内墙斜接", "inner-wall scarf"),
                yn(iw, lang, color),
                lang.pick("起始高度", "start height"),
                paint(&sanitize_cli_text(sh), "1", color),
            )
        }
        None => lang
            .pick("无需额外斜接清障", "No extra scarf override required")
            .to_string(),
    };
    lines.push(kv_line(
        lang.pick("斜接缝清障", "Scarf clearance"),
        &scarf_text,
        w,
        color,
    ));

    // Thin-layer speed caps & line widths side by side
    let caps = v.get("squeeze_speed_caps_mm_s");
    let widths = v.get("thin_layer_widths_mm");
    lines.push(String::new());
    lines.push(section_heading(
        &match lang {
            Lang::Zh => format!("薄层挤压限速与推荐线宽 ({} mm)", fmt_num(eval_h, 3)),
            Lang::En => format!("Thin-Layer Speed Caps & Widths ({} mm)", fmt_num(eval_h, 3)),
        },
        color,
    ));
    let rows = [
        (
            lang.pick("外墙", "Outer wall"),
            "outer_wall",
            "outer_wall_line_width",
        ),
        (
            lang.pick("内墙", "Inner wall"),
            "inner_wall",
            "inner_wall_line_width",
        ),
        (
            lang.pick("内部实心", "Solid infill"),
            "internal_solid",
            "internal_solid_infill_line_width",
        ),
        (
            lang.pick("稀疏填充", "Sparse infill"),
            "sparse_infill",
            "sparse_infill_line_width",
        ),
    ];
    for (label, cap_k, w_k) in rows {
        let spd = caps.and_then(|c| get_f64(c, cap_k)).unwrap_or(0.0);
        let wd = widths.and_then(|c| get_f64(c, w_k)).unwrap_or(0.0);
        lines.push(kv_line(
            label,
            &format!(
                "{} {} mm/s · {} {} mm",
                lang.pick("限速", "cap"),
                paint(&fmt_num(spd, 1), "1", color),
                lang.pick("线宽", "width"),
                fmt_num(wd, 2),
            ),
            w,
            color,
        ));
    }

    // Multi-band stack summary
    if let Some(bands) = plan
        .and_then(|p| p.get("bands"))
        .and_then(Value::as_array)
        .filter(|b| !b.is_empty())
    {
        lines.push(String::new());
        lines.push(section_heading(
            lang.pick("多档层高分带明细", "Multi-Band Stack Summary"),
            color,
        ));
        for b in bands {
            let bh = get_f64(b, "layer_height_mm").unwrap_or(0.2);
            let ow = get_f64(b, "outer_wall_speed_mm_s").unwrap_or(0.0);
            let iw = get_f64(b, "inner_wall_speed_mm_s").unwrap_or(0.0);
            let sp = get_f64(b, "sparse_infill_speed_mm_s").unwrap_or(0.0);
            let sqz = get_f64(b, "relative_squeeze_pressure").unwrap_or(1.0);
            let wn = get_f64(b, "weld_neck_ratio_inner").unwrap_or(0.0);
            let band_valid = bh >= h_min - 1e-6 && bh <= 0.75 * dn + 1e-6;
            let row_text = format!(
                "{}  {} {}/{}/{} mm/s · {} {}× · {} {}",
                paint(
                    &pad_end_display(&format!("{} mm", fmt_num(bh, 2)), 8),
                    if band_valid { "1;36" } else { "1;31" },
                    color
                ),
                lang.pick("外/内/填", "OW/IW/Inf"),
                fmt_num(ow, 1),
                fmt_num(iw, 1),
                fmt_num(sp, 1),
                lang.pick("相对挤压力", "squeeze"),
                fmt_num(sqz, 2),
                lang.pick("焊颈比", "weld neck"),
                fmt_num(wn, 3),
            );
            if band_valid {
                lines.push(ok_line(&row_text, color));
            } else {
                lines.push(fail_line(&row_text, color));
            }
        }
    }

    if let Some(p) = plan
        && let Some(viols) = p.get("violations").and_then(Value::as_array)
    {
        for viol in viols {
            if let Some(s) = viol.as_str() {
                lines.push(fail_line(
                    &loc_vlh_violation(s, mat, dn, h_min, lang),
                    color,
                ));
            }
        }
    }
    lines
}

// ---------------------------------------------------------------------------
// 4. Safe Speed & Acceleration Budget
// ---------------------------------------------------------------------------

fn render_speed(material: &str, v: &Value, lang: Lang, color: bool) -> Vec<String> {
    let mat = get_str(v, "material_id")
        .or_else(|| get_str(v, "material_key"))
        .unwrap_or(material);
    let mvs = get_f64(v, "mvs_mm3s").unwrap_or(0.0);
    let (right_plain, right_styled) = badge(
        &format!("✓ {} mm³/s · {mat}", fmt_num(mvs, 1)),
        "1;32",
        color,
    );
    let mut lines = header_lines(
        lang.pick("安全速度与加速度预算", "Safe Speed & Accel Budget"),
        &right_plain,
        Some(&right_styled),
        color,
        lang,
    );
    let w = lw(lang);

    let bed = loc_plate(get_str(v, "bed_type").unwrap_or("Engineering Plate"), lang);
    let kin = loc_kinematics(get_str(v, "machine_kinematics").unwrap_or("corexy"), lang);
    let lh = get_f64(v, "layer_height_mm").unwrap_or(0.2);

    lines.push(kv_line(
        lang.pick("耗材与配置", "Material & setup"),
        &format!(
            "{} · {bed} · {kin} · {} {} mm",
            paint(mat, "1", color),
            lang.pick("层高", "H"),
            fmt_num(lh, 3),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("体积流量预算", "Volumetric cap"),
        &format!(
            "{} {} mm³/s · {} {} · {} {} · {} {}%",
            lang.pick("上限", "max"),
            paint(&fmt_num(mvs, 1), "1;36", color),
            lang.pick("外墙", "outer wall"),
            fmt_num(get_f64(v, "outer_wall_q_mm3s").unwrap_or(0.0), 2),
            lang.pick("顶面", "top"),
            fmt_num(get_f64(v, "top_surface_q_mm3s").unwrap_or(0.0), 2),
            lang.pick("内部峰值占比", "peak internal"),
            fmt_num(
                get_f64(v, "peak_internal_q_ratio").unwrap_or(0.0) * 100.0,
                0
            ),
        ),
        w,
        color,
    ));
    let mlt_note = if get_bool(v, "mlt_clamped").unwrap_or(false) {
        lang.pick("已触发层时限幅", "MLT clamped")
    } else {
        lang.pick("未触发限幅", "unclamped")
    };
    lines.push(kv_line(
        lang.pick("层时与环境", "Layer time"),
        &format!(
            "{} {} s ({} {} s, {mlt_note}) · {} {}",
            lang.pick("有效最小层时", "min layer time"),
            fmt_num(get_f64(v, "effective_min_layer_time_s").unwrap_or(0.0), 2),
            lang.pick("坍塌基准", "collapse ref"),
            fmt_num(get_f64(v, "t_collapse_eff_s").unwrap_or(0.0), 2),
            lang.pick("环境缩放", "ambient scale"),
            fmt_num(get_f64(v, "ambient_scale_phi").unwrap_or(1.0), 3),
        ),
        w,
        color,
    ));

    lines.push(String::new());
    lines.push(section_heading(
        lang.pick("标准层高速度预算 (mm/s)", "Standard Speeds (mm/s)"),
        color,
    ));
    lines.push(kv_line(
        lang.pick("外墙 / 内墙", "Outer / Inner wall"),
        &format!(
            "{} / {} mm/s",
            paint(
                &fmt_num(get_f64(v, "outer_wall_speed_mm_s").unwrap_or(0.0), 1),
                "1",
                color
            ),
            fmt_num(get_f64(v, "inner_wall_speed_mm_s").unwrap_or(0.0), 1),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("首层 / 填充", "First layer"),
        &format!(
            "{} / {} mm/s{}",
            fmt_num(get_f64(v, "initial_layer_speed_mm_s").unwrap_or(0.0), 1),
            fmt_num(
                get_f64(v, "initial_layer_infill_speed_mm_s").unwrap_or(0.0),
                1
            ),
            get_f64(v, "initial_layer_chord_cap_mm_s")
                .map(|c| format!(
                    " ({} {} mm/s)",
                    lang.pick("弦拉限速", "chord cap"),
                    fmt_num(c, 1)
                ))
                .unwrap_or_default(),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("顶面 / 实心", "Top / Solid infill"),
        &format!(
            "{} / {} mm/s",
            fmt_num(get_f64(v, "top_surface_speed_mm_s").unwrap_or(0.0), 1),
            fmt_num(
                get_f64(v, "internal_solid_infill_speed_mm_s").unwrap_or(0.0),
                1
            ),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("稀疏 / 间隙", "Sparse / Gap infill"),
        &format!(
            "{} / {} mm/s",
            fmt_num(get_f64(v, "sparse_infill_speed_mm_s").unwrap_or(0.0), 1),
            fmt_num(get_f64(v, "gap_infill_speed_mm_s").unwrap_or(0.0), 1),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("桥接 / 空移", "Bridge / Travel"),
        &format!(
            "{} ({} {}) / {} mm/s",
            fmt_num(get_f64(v, "bridge_speed_mm_s").unwrap_or(0.0), 1),
            lang.pick("封盖", "seal"),
            fmt_num(
                get_f64(v, "post_bridge_sealing_speed_mm_s").unwrap_or(0.0),
                1
            ),
            fmt_num(get_f64(v, "travel_speed_mm_s").unwrap_or(0.0), 0),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("悬垂阶梯减速", "Overhang tiers"),
        &format!(
            "10-25%: {} · 25-50%: {} · 50-75%: {} · 75-100%: {} mm/s",
            fmt_num(get_f64(v, "overhang_1_4_speed_mm_s").unwrap_or(0.0), 0),
            fmt_num(get_f64(v, "overhang_2_4_speed_mm_s").unwrap_or(0.0), 0),
            fmt_num(get_f64(v, "overhang_3_4_speed_mm_s").unwrap_or(0.0), 0),
            fmt_num(get_f64(v, "overhang_4_4_speed_mm_s").unwrap_or(0.0), 0),
        ),
        w,
        color,
    ));

    lines.push(String::new());
    lines.push(section_heading(
        lang.pick("加速度预算 (mm/s²)", "Accelerations (mm/s²)"),
        color,
    ));
    lines.push(kv_line(
        lang.pick("基础加速度", "Base / Travel accel"),
        &format!(
            "{} {} / {} {} mm/s²",
            lang.pick("默认", "default"),
            fmt_num(get_f64(v, "default_accel_mm_s2").unwrap_or(0.0), 0),
            lang.pick("空移", "travel"),
            fmt_num(get_f64(v, "travel_accel_mm_s2").unwrap_or(0.0), 0),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("墙体加速度", "Wall accel"),
        &format!(
            "{} {} / {} {} mm/s²",
            lang.pick("外墙", "outer"),
            fmt_num(get_f64(v, "outer_wall_accel_mm_s2").unwrap_or(0.0), 0),
            lang.pick("内墙", "inner"),
            fmt_num(get_f64(v, "inner_wall_accel_mm_s2").unwrap_or(0.0), 0),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("表层加速度", "Surface accel"),
        &format!(
            "{} {} / {} {} mm/s²",
            lang.pick("顶面", "top"),
            fmt_num(get_f64(v, "top_surface_accel_mm_s2").unwrap_or(0.0), 0),
            lang.pick("首层", "first layer"),
            fmt_num(get_f64(v, "initial_layer_accel_mm_s2").unwrap_or(0.0), 0),
        ),
        w,
        color,
    ));
    if let Some(cap) =
        get_f64(v, "tip_accel_cap_mm_s2").or_else(|| get_f64(v, "slenderness_accel_cap_mm_s2"))
    {
        lines.push(kv_line(
            lang.pick("防倾倒限幅", "Tipping accel cap"),
            &format!("{} mm/s²", paint(&fmt_num(cap, 0), "33", color)),
            w,
            color,
        ));
    }

    lines.push(String::new());
    lines.push(section_heading(
        lang.pick(
            "0.12 mm 薄层限速参考 (mm/s)",
            "0.12 mm Thin-Layer Speed Caps (mm/s)",
        ),
        color,
    ));
    lines.push(kv_line(
        lang.pick("薄层各路径", "Thin-layer caps"),
        &format!(
            "{} {} · {} {} · {} {} · {} {} · {} {}",
            lang.pick("外墙", "OW"),
            fmt_num(
                get_f64(v, "outer_wall_vlh_012_speed_mm_s").unwrap_or(0.0),
                1
            ),
            lang.pick("内墙", "IW"),
            fmt_num(
                get_f64(v, "vlh_012_inner_wall_speed_mm_s").unwrap_or(0.0),
                1
            ),
            lang.pick("实心", "solid"),
            fmt_num(
                get_f64(v, "vlh_012_internal_solid_infill_speed_mm_s").unwrap_or(0.0),
                1
            ),
            lang.pick("稀疏", "sparse"),
            fmt_num(
                get_f64(v, "vlh_012_sparse_infill_speed_mm_s").unwrap_or(0.0),
                1
            ),
            lang.pick("间隙", "gap"),
            fmt_num(
                get_f64(v, "vlh_012_gap_infill_speed_mm_s").unwrap_or(0.0),
                1
            ),
        ),
        w,
        color,
    ));

    if let Some(factors) = v.get("limiting_factors").and_then(Value::as_array) {
        for f in factors {
            if let Some(s) = f.as_str() {
                let text = loc_speed_limiting_factor(s, lang);
                if !text.is_empty() {
                    lines.push(warn_line(&text, color));
                }
            }
        }
    }
    if get_bool(v, "provisional_pending_s7").unwrap_or(false) {
        lines.push(warn_line(
            lang.pick(
                "部分参数为理论暂定值, 建议经实打标定后锁版",
                "Provisional physics estimate; confirm on physical test print",
            ),
            color,
        ));
    }
    lines
}

// ---------------------------------------------------------------------------
// 5. Scarf Seam Physics
// ---------------------------------------------------------------------------

fn render_scarf(material: &str, v: &Value, lang: Lang, color: bool) -> Vec<String> {
    let gap_rec = get_u64(v, "gap_recommended_pct").unwrap_or(0);
    let (right_plain, right_styled) = badge(
        &format!("✓ {} {gap_rec}% · {material}", lang.pick("缝隙", "Gap")),
        "1;32",
        color,
    );
    let mut lines = header_lines(
        lang.pick("斜接缝闭式物理解", "Scarf Seam Physics"),
        &right_plain,
        Some(&right_styled),
        color,
        lang,
    );
    let w = lw(lang);

    lines.push(kv_line(
        lang.pick("打印条件", "Process setup"),
        &format!(
            "{} · {} mm {} ({} {} mm) · {} {} mm · {}°C",
            paint(material, "1", color),
            fmt_num(get_f64(v, "nozzle_diameter_mm").unwrap_or(0.4), 2),
            lang.pick("喷嘴", "nozzle"),
            lang.pick("平端宽", "flat"),
            fmt_num(get_f64(v, "nozzle_flat_width_mm").unwrap_or(0.85), 2),
            lang.pick("层高", "H"),
            fmt_num(get_f64(v, "layer_height_mm").unwrap_or(0.2), 3),
            fmt_num(get_f64(v, "nozzle_temp_c").unwrap_or(0.0), 1),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("推荐缝隙比", "Recommended gap"),
        &format!(
            "{} ({} {}% · {} {}%)",
            paint(&format!("{gap_rec}%"), "1;36", color),
            lang.pick("理论原始", "raw"),
            fmt_num(get_f64(v, "gap_raw_pct").unwrap_or(0.0), 2),
            lang.pick("9.9 mm 截断", "at 9.9 mm"),
            fmt_num(get_f64(v, "gap_at_truncated_9p9mm_pct").unwrap_or(0.0), 2),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("推荐起始高度", "Start height"),
        &format!(
            "{} ({} {}% · {} {} µm)",
            paint(
                &format!(
                    "{}%",
                    get_u64(v, "start_height_recommended_pct").unwrap_or(0)
                ),
                "1;36",
                color
            ),
            lang.pick("理论", "raw"),
            fmt_num(get_f64(v, "start_height_raw_pct").unwrap_or(0.0), 1),
            lang.pick("清障间隙", "clearance"),
            fmt_num(get_f64(v, "start_height_clearance_um").unwrap_or(0.0), 1),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("斜坡长度步数", "Slope & steps"),
        &format!(
            "{} mm ({} {} mm) · {} {} ({} {} mm / {} {} mm)",
            fmt_num(get_f64(v, "scarf_length_mm").unwrap_or(20.0), 1),
            lang.pick("最短要求", "min"),
            fmt_num(get_f64(v, "min_scarf_length_at_nom_h_mm").unwrap_or(0.0), 2),
            paint(
                &get_u64(v, "recommended_steps").unwrap_or(20).to_string(),
                "1",
                color
            ),
            lang.pick("步", "steps"),
            lang.pick("实际步长", "actual"),
            fmt_num(get_f64(v, "step_length_actual_mm").unwrap_or(1.0), 2),
            lang.pick("目标", "target"),
            fmt_num(get_f64(v, "step_length_target_mm").unwrap_or(1.0), 2),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("斜坡倾角外墙", "Slope & wall"),
        &format!(
            "{} {}° ({} {}°) · {} {} mm @ {} mm/s",
            lang.pick("名义倾角", "nominal"),
            fmt_num(get_f64(v, "nominal_slope_angle_deg").unwrap_or(0.0), 3),
            lang.pick("上限", "max"),
            fmt_num(get_f64(v, "max_scarf_slope_angle_deg").unwrap_or(0.0), 2),
            lang.pick("外墙", "outer wall"),
            fmt_num(get_f64(v, "outer_wall_line_width_mm").unwrap_or(0.45), 2),
            fmt_num(get_f64(v, "outer_wall_speed_mm_s").unwrap_or(0.0), 1),
        ),
        w,
        color,
    ));

    lines.push(String::new());
    lines.push(section_heading(
        lang.pick("物理分量明细", "Physical Breakdown"),
        color,
    ));
    lines.push(kv_line(
        lang.pick("膨胀与刚性", "Swell & rigidity"),
        &format!(
            "{} {} · {} {} · {} {} · {} {}",
            lang.pick("热粘弹倍率", "thermal-visco"),
            fmt_num(get_f64(v, "b_total_thermal_visco").unwrap_or(1.0), 4),
            lang.pick("纤维阻胀", "fiber"),
            fmt_num(get_f64(v, "einstein_fiber_factor").unwrap_or(1.0), 3),
            lang.pick("弹性体焊合", "elastomer"),
            fmt_num(get_f64(v, "elastomer_weld_factor").unwrap_or(1.0), 3),
            lang.pick("流量比", "flow"),
            fmt_num(get_f64(v, "flow_ratio_used").unwrap_or(1.0), 3),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("缝隙贡献项", "Gap components"),
        &format!(
            "{} {}% · {} {}% · {} {}% · {} {}",
            lang.pick("端头", "endcap"),
            fmt_num(get_f64(v, "eps_endcap_pct").unwrap_or(0.0), 2),
            lang.pick("侧向膨胀", "lateral swell"),
            fmt_num(get_f64(v, "eps_swell_lateral_pct").unwrap_or(0.0), 2),
            lang.pick("斜坡铲料", "slope plow"),
            fmt_num(get_f64(v, "eps_slope_plow_pct").unwrap_or(0.0), 2),
            lang.pick("侧翼比", "flank ratio"),
            fmt_num(get_f64(v, "eta_flank_ratio").unwrap_or(0.0), 3),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("薄层高度约束", "Thin-layer limit"),
        &format!(
            "{} {} mm · {} {} mm",
            lang.pick("最低层高", "min height"),
            fmt_num(get_f64(v, "min_layer_height_mm").unwrap_or(0.12), 3),
            lang.pick("喷嘴平端高差上限", "nozzle flat ΔZ"),
            fmt_num(get_f64(v, "delta_z_flat_max_mm").unwrap_or(0.0), 4),
        ),
        w,
        color,
    ));
    lines
}

// ---------------------------------------------------------------------------
// 6. Warping Risk Budget
// ---------------------------------------------------------------------------

fn render_warping(material: &str, v: &Value, lang: Lang, color: bool) -> Vec<String> {
    let mat = get_str(v, "material_id")
        .or_else(|| get_str(v, "material_key"))
        .unwrap_or(material);
    let sf = get_f64(v, "safety_factor").unwrap_or(0.0);
    let status_raw = get_str(v, "status").unwrap_or("SAFE");
    let (st_label, st_sgr) = loc_risk_status(status_raw, lang);
    let icon = match status_raw {
        "SAFE" => "✓",
        "MARGINAL_WARN" => "!",
        _ => "✗",
    };
    let (right_plain, right_styled) = badge(
        &format!("{icon} {st_label} · {}×", fmt_num(sf, 2)),
        st_sgr,
        color,
    );
    let mut lines = header_lines(
        lang.pick("翘曲风险预算", "Warping Risk Budget"),
        &right_plain,
        Some(&right_styled),
        color,
        lang,
    );
    let w = lw(lang);

    let bed = loc_plate(get_str(v, "bed_type").unwrap_or("Engineering Plate"), lang);
    let brim = loc_brim(get_str(v, "brim_type").unwrap_or("no_brim"), lang);

    lines.push(kv_line(
        lang.pick("抗翘曲安全系数", "Safety factor"),
        &format!(
            "{} ({})",
            paint(&format!("{}×", fmt_num(sf, 3)), st_sgr, color),
            paint(st_label, st_sgr, color),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("耗材与热床", "Material & plate"),
        &format!(
            "{} · {bed} · {} {}°C → {} {}°C ({} {}°C)",
            paint(mat, "1", color),
            lang.pick("首层", "init"),
            fmt_num(get_f64(v, "bed_temp_init_c").unwrap_or(0.0), 1),
            lang.pick("巡航", "cruise"),
            fmt_num(get_f64(v, "bed_temp_cruise_c").unwrap_or(0.0), 1),
            lang.pick("温降", "drop"),
            fmt_num(get_f64(v, "bed_temp_drop_c").unwrap_or(0.0), 1),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("零件几何尺寸", "Part geometry"),
        &format!(
            "{} {} mm · {} {} mm · {} {} mm",
            lang.pick("底面对角", "footprint diag"),
            fmt_num(get_f64(v, "footprint_diag_mm").unwrap_or(0.0), 1),
            lang.pick("高度", "height"),
            fmt_num(get_f64(v, "height_mm").unwrap_or(0.0), 1),
            lang.pick("外角圆角", "corner R"),
            fmt_num(get_f64(v, "corner_radius_mm").unwrap_or(0.0), 2),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("腔温与风道", "Chamber & fans"),
        &format!(
            "{} {}°C · {} {}% · {} {}%",
            lang.pick("估算腔温", "chamber"),
            fmt_num(get_f64(v, "chamber_temp_c").unwrap_or(0.0), 2),
            lang.pick("辅助风扇", "aux fan"),
            fmt_num(get_f64(v, "aux_fan_pct").unwrap_or(0.0), 0),
            lang.pick("排风扇", "exhaust"),
            fmt_num(get_f64(v, "exhaust_fan_pct").unwrap_or(0.0), 0),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("裙边配置", "Brim setup"),
        &format!(
            "{brim} · {} {} mm · {} {} mm ({} {})",
            lang.pick("宽度", "width"),
            fmt_num(get_f64(v, "brim_width_mm").unwrap_or(0.0), 1),
            lang.pick("间隙", "gap"),
            fmt_num(get_f64(v, "brim_object_gap_mm").unwrap_or(0.1), 2),
            lang.pick("增效系数", "gain"),
            fmt_num(get_f64(v, "eta_brim").unwrap_or(0.0), 3),
        ),
        w,
        color,
    ));

    lines.push(String::new());
    lines.push(section_heading(
        lang.pick("力学剥离平衡", "Peel Force Balance"),
        color,
    ));
    let strain = get_f64(v, "thermal_strain").unwrap_or(0.0);
    lines.push(kv_line(
        lang.pick("热收缩应变", "Thermal strain"),
        &format!("{}% ({})", fmt_num(strain * 100.0, 3), fmt_num(strain, 5)),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("剥离与抵抗力", "Peel vs Resist"),
        &format!(
            "{} {} N/mm · {} {} N/mm",
            lang.pick("剥离力", "peel"),
            fmt_num(get_f64(v, "peel_force_n_per_mm").unwrap_or(0.0), 4),
            lang.pick("热床抵抗力", "resist"),
            fmt_num(get_f64(v, "resist_force_n_per_mm").unwrap_or(0.0), 4),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("应力放大系数", "Stress factors"),
        &format!(
            "{} {}× · {} {}× · {} {}×",
            lang.pick("尖角效应", "corner"),
            fmt_num(get_f64(v, "k_corner").unwrap_or(1.0), 3),
            lang.pick("侧风冷却", "aux fan"),
            fmt_num(get_f64(v, "k_aux").unwrap_or(1.0), 3),
            lang.pick("热床温降", "bed drop"),
            fmt_num(get_f64(v, "k_drop").unwrap_or(1.0), 3),
        ),
        w,
        color,
    ));
    lines
}

// ---------------------------------------------------------------------------
// 7. Tipping Stability Margin
// ---------------------------------------------------------------------------

fn render_tipping(material: &str, v: &Value, lang: Lang, color: bool) -> Vec<String> {
    let mat = get_str(v, "material_id")
        .or_else(|| get_str(v, "material_key"))
        .unwrap_or(material);
    let sf = get_f64(v, "safety_factor").unwrap_or(0.0);
    let status_raw = get_str(v, "status").unwrap_or("SAFE");
    let (st_label, st_sgr) = loc_risk_status(status_raw, lang);
    let icon = match status_raw {
        "SAFE" => "✓",
        "MARGINAL_WARN" => "!",
        _ => "✗",
    };
    let (right_plain, right_styled) = badge(
        &format!("{icon} {st_label} · {}×", fmt_num(sf, 2)),
        st_sgr,
        color,
    );
    let mut lines = header_lines(
        lang.pick("倾倒稳定裕度", "Tipping Stability Margin"),
        &right_plain,
        Some(&right_styled),
        color,
        lang,
    );
    let w = lw(lang);

    let bed = loc_plate(get_str(v, "bed_type").unwrap_or("Engineering Plate"), lang);
    let brim = loc_brim(get_str(v, "brim_type").unwrap_or("no_brim"), lang);

    lines.push(kv_line(
        lang.pick("抗倾倒安全系数", "Safety factor"),
        &format!(
            "{} ({})",
            paint(&format!("{}×", fmt_num(sf, 3)), st_sgr, color),
            paint(st_label, st_sgr, color),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("耗材与热床", "Material & plate"),
        &format!("{} · {bed}", paint(mat, "1", color)),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("高宽与接触面", "Geometry"),
        &format!(
            "{} {} mm · {} {} mm² · {} {} mm · {} {}",
            lang.pick("高度", "H"),
            fmt_num(get_f64(v, "height_mm").unwrap_or(0.0), 1),
            lang.pick("底面积", "area"),
            fmt_num(get_f64(v, "bed_contact_area_mm2").unwrap_or(0.0), 1),
            lang.pick("等效直径", "D_eq"),
            fmt_num(get_f64(v, "bed_d_eq_mm").unwrap_or(0.0), 2),
            lang.pick("细长比", "slenderness"),
            fmt_num(get_f64(v, "slenderness_h_over_d_eq").unwrap_or(0.0), 3),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("质心与支承", "Centroid & base"),
        &format!(
            "{} {} mm · {} {} mm · {} {} mm",
            lang.pick("质心高", "CG Z"),
            fmt_num(get_f64(v, "centroid_z_mm").unwrap_or(0.0), 1),
            lang.pick("支承半径", "base R"),
            fmt_num(get_f64(v, "r_base_mm").unwrap_or(0.0), 1),
            lang.pick("质心悬出", "CG overhang"),
            fmt_num(get_f64(v, "centroid_overhang_margin_mm").unwrap_or(0.0), 2),
        ),
        w,
        color,
    ));
    let rec_brim = get_f64(v, "recommended_brim_width_mm").unwrap_or(0.0);
    lines.push(kv_line(
        lang.pick("裙边状态建议", "Brim & advice"),
        &format!(
            "{brim} ({} {} mm, {} {} mm, {} {}) · {} {} mm",
            lang.pick("宽", "W"),
            fmt_num(get_f64(v, "brim_width_mm").unwrap_or(0.0), 1),
            lang.pick("间隙", "gap"),
            fmt_num(get_f64(v, "brim_object_gap_mm").unwrap_or(0.1), 2),
            lang.pick("传递率", "eff"),
            fmt_num(get_f64(v, "eta_gap").unwrap_or(0.0), 2),
            lang.pick("建议裙边宽", "recommended"),
            paint(
                &fmt_num(rec_brim, 1),
                if rec_brim > 0.0 { "33" } else { "2" },
                color
            ),
        ),
        w,
        color,
    ));

    lines.push(String::new());
    lines.push(section_heading(
        lang.pick("力矩平衡 (N·mm)", "Moment Balance (N·mm)"),
        color,
    ));
    lines.push(kv_line(
        lang.pick("倾覆力矩", "Overturn moment"),
        &format!(
            "{} N·mm",
            fmt_num(get_f64(v, "overturn_moment_n_mm").unwrap_or(0.0), 3)
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("总抗倾覆力矩", "Resisting moment"),
        &format!(
            "{} N·mm ({} {} + {} {} + {} {})",
            paint(
                &fmt_num(get_f64(v, "resist_moment_n_mm").unwrap_or(0.0), 2),
                "1",
                color
            ),
            lang.pick("底面附着", "bed"),
            fmt_num(get_f64(v, "m_bed_n_mm").unwrap_or(0.0), 2),
            lang.pick("自重", "gravity"),
            fmt_num(get_f64(v, "m_grav_n_mm").unwrap_or(0.0), 2),
            lang.pick("裙边", "brim"),
            fmt_num(get_f64(v, "m_brim_n_mm").unwrap_or(0.0), 2),
        ),
        w,
        color,
    ));
    lines
}

// ---------------------------------------------------------------------------
// 8. Overhang Cooling Coupling
// ---------------------------------------------------------------------------

fn render_overhang(material: &str, v: &Value, lang: Lang, color: bool) -> Vec<String> {
    let mat = get_str(v, "material_id")
        .or_else(|| get_str(v, "material_key"))
        .unwrap_or(material);
    let passed = get_bool(v, "passed").unwrap_or(false);
    let sf = get_f64(v, "cooling_safety_factor").unwrap_or(0.0);
    let (right_plain, right_styled) = if passed {
        badge(
            &format!("✓ {} · {}×", lang.pick("通过", "Pass"), fmt_num(sf, 2)),
            "1;32",
            color,
        )
    } else {
        badge(
            &format!(
                "✗ {} · {}×",
                lang.pick("冷却不足", "Under-cooled"),
                fmt_num(sf, 2)
            ),
            "1;31",
            color,
        )
    };
    let mut lines = header_lines(
        lang.pick("悬垂冷却热耦合", "Overhang Cooling Coupling"),
        &right_plain,
        Some(&right_styled),
        color,
        lang,
    );
    let w = lw(lang);

    let cls = loc_cooling_class(get_str(v, "cooling_class").unwrap_or(""), lang);
    let win_arr = v
        .get("overhang_fan_speed_window_pct")
        .and_then(Value::as_array);
    let win_lo = win_arr
        .and_then(|a| a.first())
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let win_hi = win_arr
        .and_then(|a| a.get(1))
        .and_then(Value::as_f64)
        .unwrap_or(100.0);

    lines.push(kv_line(
        lang.pick("冷却门禁判定", "Cooling gate"),
        &format!(
            "{} · {} {}× ({} {}×)",
            pass_word(passed, lang, color),
            lang.pick("冷却安全系数", "cooling SF"),
            paint(&fmt_num(sf, 3), if passed { "1;32" } else { "1;31" }, color),
            lang.pick("下限", "min"),
            fmt_num(get_f64(v, "min_cooling_sf").unwrap_or(1.0), 2),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("耗材冷却分级", "Cooling class"),
        &format!("{} · {cls}", paint(mat, "1", color)),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("悬垂打印工况", "Overhang setup"),
        &format!(
            "{} {}° · {} {} mm · {} {} mm · {} {} mm/s ({} {} mm/s)",
            lang.pick("悬垂角", "angle"),
            fmt_num(get_f64(v, "overhang_angle_deg").unwrap_or(45.0), 1),
            lang.pick("层高", "H"),
            fmt_num(get_f64(v, "layer_height_mm").unwrap_or(0.2), 3),
            lang.pick("外墙", "OW"),
            fmt_num(get_f64(v, "outer_wall_line_width_mm").unwrap_or(0.45), 2),
            lang.pick("悬垂速", "overhang"),
            fmt_num(get_f64(v, "overhang_speed_mm_s").unwrap_or(0.0), 1),
            lang.pick("外墙速", "outer wall"),
            fmt_num(get_f64(v, "outer_wall_speed_mm_s").unwrap_or(0.0), 1),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("推荐风扇策略", "Recommended fan"),
        &format!(
            "{} {} ({} {}% · {} {}–{}%) · {} {} ({} <= {}%)",
            lang.pick("悬垂风扇", "overhang fan"),
            paint(
                &format!(
                    "{}%",
                    get_u64(v, "recommended_overhang_fan_speed_pct").unwrap_or(0)
                ),
                "1;36",
                color
            ),
            lang.pick("最低需求", "min req"),
            fmt_num(get_f64(v, "min_required_fan_speed_pct").unwrap_or(0.0), 1),
            lang.pick("安全窗", "window"),
            fmt_num(win_lo, 0),
            fmt_num(win_hi, 0),
            lang.pick("触发阈值", "threshold"),
            paint(
                get_str(v, "recommended_overhang_fan_threshold").unwrap_or("25%"),
                "1",
                color
            ),
            lang.pick("上限", "cap"),
            fmt_num(
                get_f64(v, "max_allowed_overhang_fan_threshold_pct").unwrap_or(25.0),
                0
            ),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("常规风速对比", "Fan boost"),
        &format!(
            "{} {}% → {} {}% ({} {}×)",
            lang.pick("常规风", "normal"),
            fmt_num(get_f64(v, "normal_fan_speed_pct").unwrap_or(0.0), 0),
            lang.pick("悬垂风", "overhang"),
            fmt_num(get_f64(v, "overhang_fan_speed_pct").unwrap_or(0.0), 0),
            lang.pick("对流增效", "boost"),
            fmt_num(get_f64(v, "cooling_boost_ratio").unwrap_or(1.0), 2),
        ),
        w,
        color,
    ));

    lines.push(String::new());
    lines.push(section_heading(
        lang.pick("传热与固化时间", "Heat Transfer & Solidification"),
        color,
    ));
    lines.push(kv_line(
        lang.pick("关键温度", "Temperatures"),
        &format!(
            "{} {}°C · {} {}°C · {} {}°C",
            lang.pick("喷嘴", "nozzle"),
            fmt_num(get_f64(v, "nozzle_temp_c").unwrap_or(0.0), 1),
            lang.pick("腔温", "chamber"),
            fmt_num(get_f64(v, "chamber_temp_c").unwrap_or(0.0), 1),
            lang.pick("固化阈值", "solidify"),
            fmt_num(get_f64(v, "t_solid_c").unwrap_or(0.0), 1),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("固化时间对比", "Solidification"),
        &format!(
            "{} {} s ({} {} s) · {} {} s vs {} {} s",
            lang.pick("有效固化", "effective"),
            paint(
                &fmt_num(get_f64(v, "t_eff_overhang_s").unwrap_or(0.0), 3),
                "1",
                color
            ),
            lang.pick("坍塌上限", "collapse"),
            fmt_num(get_f64(v, "t_collapse_s").unwrap_or(0.0), 2),
            lang.pick("悬垂风", "overhang fan"),
            fmt_num(get_f64(v, "t_solid_overhang_fan_s").unwrap_or(0.0), 3),
            lang.pick("常规风", "normal fan"),
            fmt_num(get_f64(v, "t_solid_normal_fan_s").unwrap_or(0.0), 3),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("对流与烘烤", "Convection & bake"),
        &format!(
            "{} {} / {} W/(m²·K) · {} {}× ({} {} s, {} {}×)",
            lang.pick("常规/悬垂对流", "h norm/oh"),
            fmt_num(get_f64(v, "h_normal_w_m2k").unwrap_or(0.0), 1),
            fmt_num(get_f64(v, "h_overhang_w_m2k").unwrap_or(0.0), 1),
            lang.pick("烘烤惩罚", "bake"),
            fmt_num(get_f64(v, "bake_penalty_factor").unwrap_or(1.0), 2),
            lang.pick("停留", "dwell"),
            fmt_num(get_f64(v, "dwell_time_s").unwrap_or(0.0), 3),
            lang.pick("慢速比", "ratio"),
            fmt_num(get_f64(v, "dwell_ratio_vs_outer_wall").unwrap_or(1.0), 2),
        ),
        w,
        color,
    ));
    let lumped = get_bool(v, "lumped_valid").unwrap_or(true);
    lines.push(kv_line(
        lang.pick("传热特征参数", "Thermal geometry"),
        &format!(
            "{} {} ({}) · {} {} · {} {} mm · {} {} mm²",
            lang.pick("毕渥数", "Biot"),
            fmt_num(get_f64(v, "biot_number").unwrap_or(0.0), 4),
            if lumped {
                lang.pick("集中参数有效", "lumped valid")
            } else {
                lang.pick("需梯度修正", "gradient regime")
            },
            lang.pick("悬挑比", "cantilever"),
            fmt_num(get_f64(v, "cantilever_ratio").unwrap_or(0.0), 3),
            lang.pick("特征长", "Lc"),
            fmt_num(get_f64(v, "characteristic_length_mm").unwrap_or(0.0), 4),
            lang.pick("丝截面", "bead area"),
            fmt_num(get_f64(v, "bead_area_mm2").unwrap_or(0.0), 4),
        ),
        w,
        color,
    ));
    lines
}

// ---------------------------------------------------------------------------
// 9. Interlayer Adhesion & Process Window
// ---------------------------------------------------------------------------

fn render_adhesion(material: &str, v: &Value, lang: Lang, color: bool) -> Vec<String> {
    let mat = get_str(v, "material").unwrap_or(material);
    let passed = get_bool(v, "passed").unwrap_or(false);
    let (right_plain, right_styled) = if passed {
        badge(
            &format!("✓ {} · {mat}", lang.pick("全部通过", "All Pass")),
            "1;32",
            color,
        )
    } else {
        badge(
            &format!("✗ {} · {mat}", lang.pick("存在阻断", "Failed")),
            "1;31",
            color,
        )
    };
    let mut lines = header_lines(
        lang.pick("层间结合与工艺窗口", "Interlayer Adhesion Window"),
        &right_plain,
        Some(&right_styled),
        color,
        lang,
    );
    let w = lw(lang);

    let ila_ok = get_bool(v, "ila_passed").unwrap_or(false);
    let dlm_ok = get_bool(v, "dlm_passed").unwrap_or(false);
    let warp_ok = get_bool(v, "warp_passed").unwrap_or(false);
    let xtalk_ok = get_bool(v, "all_crosstalk_passed").unwrap_or(false);
    let (warp_lbl, warp_sgr) = loc_risk_status(get_str(v, "warp_status").unwrap_or("SAFE"), lang);
    let sf_dlm = get_f64(v, "sf_dlm").unwrap_or(0.0);
    let min_dlm = get_f64(v, "min_dlm_sf").unwrap_or(1.35);
    let sf_warp = get_f64(v, "sf_warp").unwrap_or(0.0);
    let eta = get_f64(v, "eta_ila_as_printed").unwrap_or(0.0);
    let chi = get_f64(v, "chi_infill").unwrap_or(0.72);

    lines.push(kv_line(
        lang.pick("综合门禁结论", "Overall verdict"),
        &format!(
            "{} · {} {} · {} {} · {} {} · {} {}",
            pass_word(passed, lang, color),
            lang.pick("焊合", "weld"),
            yn(ila_ok, lang, color),
            lang.pick("抗层裂", "delam"),
            yn(dlm_ok, lang, color),
            lang.pick("抗翘曲", "warp"),
            paint(warp_lbl, warp_sgr, color),
            lang.pick("串扰", "crosstalk"),
            yn(xtalk_ok, lang, color),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("安全系数对比", "Safety factors"),
        &format!(
            "{} {} ({} {}×) · {} {} · {} {}",
            lang.pick("抗层裂", "delam SF"),
            paint(
                &format!("{}×", fmt_num(sf_dlm, 2)),
                if dlm_ok { "1;32" } else { "1;31" },
                color
            ),
            lang.pick("下限", "min"),
            fmt_num(min_dlm, 2),
            lang.pick("抗翘曲", "warp SF"),
            paint(
                &format!("{}×", fmt_num(sf_warp, 2)),
                if warp_ok { "1;32" } else { "1;31" },
                color
            ),
            lang.pick("层裂脆弱比", "vuln ratio"),
            fmt_num(get_f64(v, "dlm_vulnerability_ratio").unwrap_or(0.0), 3),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("层间焊合质量", "Interlayer weld"),
        &format!(
            "{} {}% · {} {} · {} {}",
            lang.pick("打印态焊合率", "weld ratio"),
            paint(&fmt_num(eta * 100.0, 1), "1;36", color),
            lang.pick("扩散愈合度", "healing"),
            fmt_num(get_f64(v, "d_h").unwrap_or(0.0), 4),
            lang.pick("焊颈比", "neck ratio"),
            fmt_num(get_f64(v, "phi_neck").unwrap_or(0.0), 4),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("层间应力分布", "Stress (MPa)"),
        &format!(
            "{} {} MPa ({} {}) · {} {} · {} {} · {} {}",
            lang.pick("有效 Z 强", "Z eff"),
            paint(
                &fmt_num(get_f64(v, "sigma_z_eff_mpa").unwrap_or(0.0), 2),
                "1",
                color
            ),
            lang.pick("基准", "base"),
            fmt_num(get_f64(v, "sigma_z_0_mpa").unwrap_or(0.0), 2),
            lang.pick("残余", "res"),
            fmt_num(get_f64(v, "sigma_res_mpa").unwrap_or(0.0), 2),
            lang.pick("剥离", "peel"),
            fmt_num(get_f64(v, "sigma_z_peel_mpa").unwrap_or(0.0), 2),
            lang.pick("底剪", "bed τ"),
            fmt_num(get_f64(v, "tau_bed_mpa").unwrap_or(0.0), 3),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("温度与填充", "Thermal & infill"),
        &format!(
            "{} {}°C ({} {}°C) · {} {}°C · {} {} ({} {})",
            lang.pick("出嘴温", "exit"),
            fmt_num(get_f64(v, "t_exit_c").unwrap_or(0.0), 1),
            lang.pick("芯温降", "core ΔT"),
            fmt_num(get_f64(v, "dt_core_c").unwrap_or(0.0), 3),
            lang.pick("环境温", "env"),
            fmt_num(get_f64(v, "t_env_z_c").unwrap_or(0.0), 1),
            lang.pick("填充", "infill"),
            loc_infill_pattern(get_str(v, "infill_pattern").unwrap_or("gyroid"), lang),
            lang.pick("收缩因子", "χ"),
            fmt_num(chi, 2),
        ),
        w,
        color,
    ));
    let ncfl = get_u64(v, "no_cooling_first_layers").unwrap_or(0);
    let ncfl_ok = get_bool(v, "no_cooling_first_layers_passed").unwrap_or(true);
    lines.push(kv_line(
        lang.pick("首层与修正项", "First layers"),
        &format!(
            "{} ({}) · {} {} · {} {} · {} {}",
            match lang {
                Lang::Zh => format!("首层无风 {ncfl} 层"),
                Lang::En => format!("no-fan first {ncfl} layers"),
            },
            pass_word(ncfl_ok, lang, color),
            lang.pick("风道因子", "draft"),
            fmt_num(get_f64(v, "k_draft").unwrap_or(1.0), 3),
            lang.pick("台阶因子", "step"),
            fmt_num(get_f64(v, "k_step").unwrap_or(1.0), 2),
            lang.pick("底板附着", "plate"),
            fmt_num(get_f64(v, "plate_adhesion_factor").unwrap_or(1.0), 2),
        ),
        w,
        color,
    ));
    if let Some(anneal) = get_str(v, "anneal_distortion_risk") {
        lines.push(kv_line(
            lang.pick("退火形变参考", "Anneal advisory"),
            &loc_anneal_note(anneal, chi, lang),
            w,
            color,
        ));
    }

    if let Some(h) = v.get("healing").filter(|x| x.is_object()) {
        lines.push(String::new());
        lines.push(section_heading(
            lang.pick("热愈合动力学", "Thermal Healing Kinetics"),
            color,
        ));
        lines.push(kv_line(
            lang.pick("焊合界面温度", "Weld interface"),
            &format!(
                "{} {}°C · {} {}°C · {} {} s · {} {}%",
                lang.pick("焊合界面", "weld"),
                paint(
                    &fmt_num(get_f64(h, "t_weld_c").unwrap_or(0.0), 1),
                    "1",
                    color
                ),
                lang.pick("基材层", "substrate"),
                fmt_num(get_f64(h, "t_sub_c").unwrap_or(0.0), 1),
                lang.pick("固化时长", "solidify"),
                fmt_num(get_f64(h, "t_solid_s").unwrap_or(0.0), 2),
                lang.pick("有效风扇", "eff fan"),
                fmt_num(get_f64(h, "u_fan_effective_pct").unwrap_or(0.0), 0),
            ),
            w,
            color,
        ));
    }

    if let Some(rw) = v.get("recommended_window").filter(|x| x.is_object()) {
        lines.push(String::new());
        lines.push(section_heading(
            lang.pick("推荐工艺安全窗", "Recommended Process Window"),
            color,
        ));
        lines.push(kv_line(
            lang.pick("喷嘴与风冷", "Nozzle & cooling"),
            &format!(
                "{} {}°C · {} {}–{}% · {} {}% · {} >= {} {}",
                lang.pick("喷嘴", "nozzle"),
                paint(
                    &fmt_num(get_f64(rw, "t_noz_c").unwrap_or(0.0), 0),
                    "1",
                    color
                ),
                lang.pick("常规风", "fan"),
                fmt_num(get_f64(rw, "fan_min_pct").unwrap_or(0.0), 0),
                fmt_num(get_f64(rw, "fan_max_pct").unwrap_or(0.0), 0),
                lang.pick("辅助风", "aux"),
                fmt_num(get_f64(rw, "aux_fan_pct").unwrap_or(0.0), 0),
                lang.pick("首层无风", "no-fan"),
                get_u64(rw, "no_cooling_first_layers_min").unwrap_or(3),
                lang.pick("层", "layers"),
            ),
            w,
            color,
        ));
        lines.push(kv_line(
            lang.pick("层时与流量", "Timing & flow"),
            &format!(
                "{} {} s · {} {} s · {} {} mm³/s",
                lang.pick("减速层时", "slow-down"),
                fmt_num(get_f64(rw, "slow_down_layer_time_s").unwrap_or(0.0), 1),
                lang.pick("最优冷却层时", "opt cool"),
                fmt_num(
                    get_f64(rw, "fan_cooling_layer_time_opt_s").unwrap_or(0.0),
                    2
                ),
                lang.pick("内墙流量上限", "max IW Q"),
                fmt_num(get_f64(rw, "max_inner_wall_q_mm3_s").unwrap_or(0.0), 1),
            ),
            w,
            color,
        ));
        if let Some(pats) = rw
            .get("recommended_infill_patterns")
            .and_then(Value::as_array)
        {
            let joined = pats
                .iter()
                .filter_map(Value::as_str)
                .map(|p| loc_infill_pattern(p, lang))
                .collect::<Vec<_>>()
                .join(" / ");
            if !joined.is_empty() {
                lines.push(kv_line(
                    lang.pick("推荐低应力填充", "Low-stress infill"),
                    &joined,
                    w,
                    color,
                ));
            }
        }
    }

    if let Some(xtalk) = v.get("crosstalk_checks").and_then(Value::as_object)
        && !xtalk.is_empty()
    {
        lines.push(String::new());
        lines.push(section_heading(
            lang.pick("六维耦合串扰校核", "6-Axis Crosstalk Checks"),
            color,
        ));
        let name_w = if matches!(lang, Lang::Zh) { 16 } else { 22 };
        for (code, item) in xtalk {
            let ok = get_bool(item, "passed").unwrap_or(false);
            let margin = get_f64(item, "margin").unwrap_or(0.0);
            let unit = loc_crosstalk_unit(get_str(item, "unit").unwrap_or(""), lang);
            let m_str = if unit.is_empty() {
                format!("{margin:+.2}")
            } else if unit == "°" || unit == "×" || unit == "x" {
                format!("{margin:+.2}{unit}")
            } else {
                format!("{margin:+.2} {unit}")
            };
            let row = format!(
                "{}  {}  {} {}",
                paint(
                    &pad_end_display(loc_crosstalk_name(code, lang), name_w),
                    "1",
                    color
                ),
                pass_word(ok, lang, color),
                paint(lang.pick("裕度", "margin"), "2", color),
                paint(&m_str, if ok { "2" } else { "31" }, color),
            );
            if ok {
                lines.push(ok_line(&row, color));
            } else {
                lines.push(fail_line(&row, color));
            }
        }
    }

    if get_bool(v, "provisional_pending_s7_physical").unwrap_or(false) {
        lines.push(String::new());
        lines.push(neutral_line(
            lang.pick(
                "层间结合动力学参数尚待实打剥离试件校准 (当前为保守理论下限)",
                "Adhesion kinetics remain provisional pending physical peel-coupon calibration",
            ),
            color,
        ));
    }
    lines
}

// ---------------------------------------------------------------------------
// 10. Delamination Risk & Geometry Inverse
// ---------------------------------------------------------------------------

fn render_delamination(material: &str, v: &Value, lang: Lang, color: bool) -> Vec<String> {
    let sf = get_f64(v, "sf_dlm").unwrap_or(0.0);
    let min_sf = get_f64(v, "min_dlm_sf").unwrap_or(1.35);
    let inv = v.get("delamination_geometry_inverse");
    let adh = v.get("adhesion_window");
    let mat = adh.and_then(|a| get_str(a, "material")).unwrap_or(material);
    let triggered = inv.and_then(|i| get_bool(i, "triggered")).unwrap_or(false);
    let feasible = inv.and_then(|i| get_bool(i, "feasible")).unwrap_or(true);

    let (right_plain, right_styled) = if !triggered {
        badge(
            &format!(
                "✓ {} · {}×",
                lang.pick("抗层裂安全", "Safe"),
                fmt_num(sf, 2)
            ),
            "1;32",
            color,
        )
    } else if feasible {
        badge(
            &format!(
                "! {} · {}×",
                lang.pick("需几何卸荷", "Relief Needed"),
                fmt_num(sf, 2)
            ),
            "1;33",
            color,
        )
    } else {
        badge(
            &format!(
                "✗ {} · {}×",
                lang.pick("几何不可行", "Infeasible"),
                fmt_num(sf, 2)
            ),
            "1;31",
            color,
        )
    };
    let mut lines = header_lines(
        lang.pick("层裂风险与几何反解", "Delamination & Geometry Inverse"),
        &right_plain,
        Some(&right_styled),
        color,
        lang,
    );
    let w = lw(lang);

    let sf_warp = adh.and_then(|a| get_f64(a, "sf_warp")).unwrap_or(0.0);
    lines.push(kv_line(
        lang.pick("抗层裂安全系数", "Delamination SF"),
        &format!(
            "{} ({} {}× · {} {}×)",
            paint(
                &format!("{}×", fmt_num(sf, 3)),
                if !triggered { "1;32" } else { "1;31" },
                color
            ),
            lang.pick("安全下限", "min"),
            fmt_num(min_sf, 2),
            lang.pick("抗翘曲", "warp SF"),
            fmt_num(sf_warp, 2),
        ),
        w,
        color,
    ));
    if let Some(a) = adh {
        let eta = get_f64(a, "eta_ila_as_printed").unwrap_or(0.0);
        lines.push(kv_line(
            lang.pick("层间结合摘要", "Adhesion summary"),
            &format!(
                "{} · {} {}% · {} {} MPa · {} {} MPa · {} {} MPa",
                paint(mat, "1", color),
                lang.pick("焊合率", "weld"),
                fmt_num(eta * 100.0, 1),
                lang.pick("有效 Z 强", "Z eff"),
                fmt_num(get_f64(a, "sigma_z_eff_mpa").unwrap_or(0.0), 2),
                lang.pick("剥离", "peel"),
                fmt_num(get_f64(a, "sigma_z_peel_mpa").unwrap_or(0.0), 2),
                lang.pick("残余", "res"),
                fmt_num(get_f64(a, "sigma_res_mpa").unwrap_or(0.0), 2),
            ),
            w,
            color,
        ));
    }

    if let Some(i) = inv {
        let stage_lbl = loc_dlm_stage(get_str(i, "stage").unwrap_or("none_already_safe"), lang);
        let (pareto_lbl, pareto_sgr) =
            loc_pareto_status(get_str(i, "pareto_status").unwrap_or("FEASIBLE"), lang);
        let trans_lbl = loc_transition_kind(get_str(i, "transition_kind").unwrap_or("none"), lang);

        lines.push(String::new());
        lines.push(section_heading(
            lang.pick("几何反解结论", "Geometry Inverse"),
            color,
        ));
        lines.push(kv_line(
            lang.pick("反解阶段状态", "Inverse stage"),
            &format!(
                "{stage_lbl} · {} {}",
                lang.pick("可行性", "feasibility"),
                paint(pareto_lbl, pareto_sgr, color),
            ),
            w,
            color,
        ));
        lines.push(kv_line(
            lang.pick("触发改模需求", "CAD change"),
            &yn(triggered, lang, color),
            w,
            color,
        ));
        lines.push(kv_line(
            lang.pick("跨度与台阶", "Span & step"),
            &format!(
                "{} {} → {} mm · {} {trans_lbl} ({} → {} mm) · {} {} → {}",
                lang.pick("连续跨度", "span"),
                fmt_num(get_f64(i, "current_span_mm").unwrap_or(0.0), 1),
                fmt_num(get_f64(i, "proposed_span_max_mm").unwrap_or(0.0), 1),
                lang.pick("过渡", "transition"),
                fmt_num(get_f64(i, "current_step_radius_mm").unwrap_or(0.0), 2),
                fmt_num(get_f64(i, "proposed_step_transition_mm").unwrap_or(0.0), 2),
                lang.pick("应力集中", "K_step"),
                fmt_num(get_f64(i, "k_step_before").unwrap_or(1.0), 3),
                fmt_num(get_f64(i, "k_step_after").unwrap_or(1.0), 3),
            ),
            w,
            color,
        ));
        lines.push(kv_line(
            lang.pick("分段与改后预测", "Relief & forecast"),
            &format!(
                "{} {} · {} {} · {} {}×",
                lang.pick("最少分段", "segments"),
                get_u64(i, "min_segments").unwrap_or(1),
                lang.pick("卸荷槽", "relief slots"),
                get_u64(i, "min_relief_slots").unwrap_or(0),
                lang.pick("预测改后安全系数", "predicted SF"),
                paint(
                    &fmt_num(get_f64(i, "predicted_sf_after").unwrap_or(sf), 2),
                    "1;36",
                    color
                ),
            ),
            w,
            color,
        ));

        if get_str(i, "conflict_equation").is_some() {
            let prop_span = get_f64(i, "proposed_span_max_mm").unwrap_or(0.0);
            let target_sf = get_f64(i, "sf_dlm_target").unwrap_or(min_sf);
            let conflict_msg = match lang {
                Lang::Zh => format!(
                    "最大安全连续跨度 {} mm 低于功能下限 (抗层裂安全系数 {}× 不可放宽, 请换低收缩/高 Z 焊合耗材或升温保温仓)",
                    fmt_num(prop_span, 2),
                    fmt_num(target_sf, 2),
                ),
                Lang::En => format!(
                    "Max safe continuous span ({} mm) is below functional floor (min delamination SF {}x cannot be relaxed; switch to lower-shrink/higher-Z-weld material or warm chamber)",
                    fmt_num(prop_span, 2),
                    fmt_num(target_sf, 2),
                ),
            };
            lines.push(warn_line(&conflict_msg, color));
        }
        if let Some(alts) = i.get("alternative_actions").and_then(Value::as_array)
            && !alts.is_empty()
        {
            lines.push(String::new());
            lines.push(section_heading(
                lang.pick("可选几何改模措施", "Alternative Geometry Actions"),
                color,
            ));
            let r_prop = get_f64(i, "proposed_step_transition_mm").unwrap_or(0.0);
            let k_before = get_f64(i, "k_step_before").unwrap_or(1.0);
            let k_after = get_f64(i, "k_step_after").unwrap_or(1.0);
            for alt in alts {
                if let Some(s) = alt.as_str() {
                    let rendered = if s.contains("向下悬垂外台阶") && s.contains("钳位至上限")
                    {
                        match lang {
                            Lang::Zh => format!(
                                "第 1 级已将向下悬垂外台阶 45° 倒角放至上限 {} mm (应力集中 {} → {})",
                                fmt_num(r_prop, 2),
                                fmt_num(k_before, 3),
                                fmt_num(k_after, 3),
                            ),
                            Lang::En => format!(
                                "Stage 1 clamped downward step 45° chamfer to {} mm (stress factor {} -> {})",
                                fmt_num(r_prop, 2),
                                fmt_num(k_before, 3),
                                fmt_num(k_after, 3),
                            ),
                        }
                    } else if s.contains("向上凹台阶圆角钳位至上限") {
                        match lang {
                            Lang::Zh => format!(
                                "第 1 级已将向上凹台阶过渡圆角放至上限 {} mm (应力集中 {} → {})",
                                fmt_num(r_prop, 2),
                                fmt_num(k_before, 3),
                                fmt_num(k_after, 3),
                            ),
                            Lang::En => format!(
                                "Stage 1 clamped upward step fillet to {} mm (stress factor {} -> {})",
                                fmt_num(r_prop, 2),
                                fmt_num(k_before, 3),
                                fmt_num(k_after, 3),
                            ),
                        }
                    } else if s.contains("向下悬垂外台阶") {
                        match lang {
                            Lang::Zh => format!(
                                "向下悬垂外台阶强制采用 45° 过渡倒角 {} mm (防悬垂回归, 禁止圆角)",
                                fmt_num(r_prop, 2),
                            ),
                            Lang::En => format!(
                                "Use a {} mm 45° chamfer on the downward overhang step (do not use a fillet)",
                                fmt_num(r_prop, 2),
                            ),
                        }
                    } else if s.contains("向上凹台阶") {
                        match lang {
                            Lang::Zh => format!(
                                "向上凹台阶增设至少 {} mm 过渡圆角以缓和应力集中",
                                fmt_num(r_prop, 2),
                            ),
                            Lang::En => format!(
                                "Add at least a {} mm transition fillet on the upward concave step",
                                fmt_num(r_prop, 2),
                            ),
                        }
                    } else if s.contains("热应力释放槽") {
                        let w_slot = s
                            .split("宽 ")
                            .nth(1)
                            .and_then(|x| x.split_whitespace().next())
                            .unwrap_or("0.90");
                        let d_slot = s
                            .split("深 ")
                            .nth(1)
                            .and_then(|x| x.split_whitespace().next())
                            .unwrap_or("0.45");
                        match lang {
                            Lang::Zh => format!(
                                "在非承力侧增设宽 {w_slot} mm (2 倍外墙宽)、深 {d_slot} mm (半壁厚) 的热应力释放槽"
                            ),
                            Lang::En => format!(
                                "Add a {w_slot} mm wide (2x outer wall) x {d_slot} mm deep (0.5x wall) thermal stress-relief slot on the non-load side"
                            ),
                        }
                    } else if s.contains("模块化分体") {
                        lang.pick(
                            "采用定位键槽 + M3 热熔螺母模块化分体, 截断连续热收缩直壁",
                            "Split into modular sections joined with alignment keys + M3 heat-set inserts to break continuous shrinkage walls",
                        )
                        .to_string()
                    } else if s.contains("PARETO_INFEASIBLE") {
                        lang.pick(
                            "仅靠几何卸荷仍不可行: 建议改用低收缩/高 Z 焊合耗材或启用主动保温仓",
                            "Geometry relief alone cannot reach target SF: switch to lower-shrink/higher-Z-weld material or heated enclosure",
                        )
                        .to_string()
                    } else {
                        clean_alert_text(s, lang)
                    };
                    lines.push(hint_line(&rendered, color));
                }
            }
        }
    }
    lines
}

// ---------------------------------------------------------------------------
// 11. Anti-Buildup Process Budget
// ---------------------------------------------------------------------------

fn render_buildup(material: &str, v: &Value, lang: Lang, color: bool) -> Vec<String> {
    let mat = get_str(v, "material_id").unwrap_or(material);
    let (stick_lbl, stick_sgr) =
        loc_stickiness(get_str(v, "metal_stickiness").unwrap_or("Medium"), lang);
    let (right_plain, right_styled) = badge(&format!("✓ {stick_lbl} · {mat}"), stick_sgr, color);
    let mut lines = header_lines(
        lang.pick("防积料与防粘嘴预算", "Anti-Buildup Process Budget"),
        &right_plain,
        Some(&right_styled),
        color,
        lang,
    );
    let w = lw(lang);

    let is_fiber = get_bool(v, "is_fiber_reinforced").unwrap_or(false);
    let has_thin = get_bool(v, "has_thin_vlh").unwrap_or(false);

    lines.push(kv_line(
        lang.pick("耗材与配置", "Material & setup"),
        &format!(
            "{} ({} · {}) · {} mm {} · {} {}",
            paint(mat, "1", color),
            paint(stick_lbl, stick_sgr, color),
            if is_fiber {
                lang.pick("纤维增强", "fiber-filled")
            } else {
                lang.pick("非纤维", "unfilled")
            },
            fmt_num(get_f64(v, "nozzle_diameter_mm").unwrap_or(0.4), 2),
            lang.pick("喷嘴", "nozzle"),
            get_u64(v, "wall_loops").unwrap_or(4),
            lang.pick("壁", "walls"),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("层高范围", "Layer heights"),
        &format!(
            "{} {} mm · {} {} mm ({})",
            lang.pick("名义", "nominal"),
            fmt_num(get_f64(v, "nominal_layer_height_mm").unwrap_or(0.2), 3),
            lang.pick("最薄", "min"),
            fmt_num(get_f64(v, "min_layer_height_mm").unwrap_or(0.2), 3),
            if has_thin {
                lang.pick("含变层高薄层", "thin VLH active")
            } else {
                lang.pick("标准层高", "standard height")
            },
        ),
        w,
        color,
    ));
    let retract_mode = loc_retraction_mode(
        get_str(v, "reduce_infill_retraction_mode").unwrap_or("Disabled"),
        lang,
    );
    lines.push(kv_line(
        lang.pick("填充回抽策略", "Infill retraction"),
        &paint(&retract_mode, "1;36", color),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("填充墙重叠度", "Infill overlap"),
        &format!(
            "{} {} ({} {}% · {} {} / {} mm)",
            lang.pick("推荐", "rec"),
            paint(
                &format!(
                    "{}%",
                    get_u64(v, "recommended_infill_wall_overlap_pct").unwrap_or(15)
                ),
                "1;36",
                color
            ),
            lang.pick("上限", "cap"),
            get_u64(v, "max_infill_wall_overlap_pct").unwrap_or(15),
            lang.pick("侵入量", "penetration"),
            fmt_num(get_f64(v, "overlap_penetration_mm").unwrap_or(0.0), 4),
            fmt_num(get_f64(v, "max_overlap_penetration_mm").unwrap_or(0.0), 4),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("双边流量窗口", "Flow window"),
        &format!(
            "{} {}–{} · {} <= {} · {} {} ({}–{})",
            lang.pick("耗材", "filament"),
            fmt_num(get_f64(v, "min_filament_flow_ratio").unwrap_or(0.93), 3),
            fmt_num(get_f64(v, "max_filament_flow_ratio").unwrap_or(1.0), 3),
            lang.pick("首层上限", "first-layer max"),
            fmt_num(
                get_f64(v, "max_initial_layer_flow_ratio").unwrap_or(1.04),
                3
            ),
            lang.pick("顶面推荐", "top rec"),
            paint(
                &fmt_num(
                    get_f64(v, "recommended_top_solid_infill_flow_ratio").unwrap_or(1.0),
                    3
                ),
                "1",
                color
            ),
            fmt_num(
                get_f64(v, "min_top_surface_effective_flow").unwrap_or(0.94),
                3
            ),
            fmt_num(
                get_f64(v, "max_top_surface_effective_flow").unwrap_or(1.01),
                3
            ),
        ),
        w,
        color,
    ));

    lines.push(String::new());
    lines.push(section_heading(
        lang.pick("防拥挤线宽预算 (mm)", "Anti-Crowding Line Widths (mm)"),
        color,
    ));
    lines.push(kv_line(
        lang.pick("内墙线宽", "Inner wall"),
        &format!(
            "{} {} mm ({} {} · {} {} mm)",
            lang.pick("推荐", "rec"),
            paint(
                &fmt_num(
                    get_f64(v, "recommended_inner_wall_line_width_mm").unwrap_or(0.45),
                    2
                ),
                "1",
                color
            ),
            lang.pick("上限", "cap"),
            fmt_num(get_f64(v, "max_inner_wall_line_width_mm").unwrap_or(0.5), 2),
            lang.pick("薄层", "thin"),
            fmt_num(
                get_f64(v, "thin_layer_inner_wall_line_width_mm").unwrap_or(0.45),
                2
            ),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("内部实心线宽", "Solid infill"),
        &format!(
            "{} {} mm ({} {} · {} {} mm)",
            lang.pick("推荐", "rec"),
            paint(
                &fmt_num(
                    get_f64(v, "recommended_internal_solid_infill_line_width_mm").unwrap_or(0.45),
                    2
                ),
                "1",
                color
            ),
            lang.pick("上限", "cap"),
            fmt_num(
                get_f64(v, "max_internal_solid_infill_line_width_mm").unwrap_or(0.46),
                2
            ),
            lang.pick("薄层", "thin"),
            fmt_num(
                get_f64(v, "thin_layer_internal_solid_infill_line_width_mm").unwrap_or(0.45),
                2
            ),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("稀疏填充线宽", "Sparse infill"),
        &format!(
            "{} {} mm ({} {} · {} {} mm)",
            lang.pick("推荐", "rec"),
            paint(
                &fmt_num(
                    get_f64(v, "recommended_sparse_infill_line_width_mm").unwrap_or(0.45),
                    2
                ),
                "1",
                color
            ),
            lang.pick("上限", "cap"),
            fmt_num(
                get_f64(v, "max_sparse_infill_line_width_mm").unwrap_or(0.48),
                2
            ),
            lang.pick("薄层", "thin"),
            fmt_num(
                get_f64(v, "thin_layer_sparse_infill_line_width_mm").unwrap_or(0.45),
                2
            ),
        ),
        w,
        color,
    ));

    // Clean human-readable decision chain summary (zero raw node_id / branch_taken dumps)
    if let Some(tree) = v.get("decision_tree").and_then(Value::as_array)
        && !tree.is_empty()
    {
        lines.push(String::new());
        lines.push(section_heading(
            lang.pick("物理决策链路", "Decision Chain"),
            color,
        ));
        let amb_node = tree
            .iter()
            .find(|n| get_str(n, "node_id") == Some("D6_AMBIENT_HYGRO_THERMAL"))
            .and_then(|n| n.get("value"));
        let flow_t = amb_node
            .and_then(|x| get_f64(x, "flow_tighten"))
            .unwrap_or(0.0);
        let ilf_t = amb_node
            .and_then(|x| get_f64(x, "ilf_tighten"))
            .unwrap_or(0.0);
        let ov_t = amb_node
            .and_then(|x| get_u64(x, "overlap_tighten_pct"))
            .unwrap_or(0);
        let amb_summary = if flow_t.abs() < 1e-6 && ilf_t.abs() < 1e-6 && ov_t == 0 {
            lang.pick(
                "标准基准环境, 无需额外收紧",
                "Nominal ambient; no extra tightening",
            )
            .to_string()
        } else {
            format!(
                "{} -{} · {} -{} · {} -{}%",
                lang.pick("耗材流量", "flow"),
                fmt_num(flow_t, 3),
                lang.pick("首层流量", "ILF"),
                fmt_num(ilf_t, 3),
                lang.pick("重叠度", "overlap"),
                ov_t,
            )
        };
        let steps = [
            (lang.pick("粘附分级", "Stickiness"), stick_lbl.to_string()),
            (lang.pick("回抽锁定", "Retraction"), retract_mode),
            (
                lang.pick("重叠预算", "Overlap"),
                format!(
                    "{}% ({} {}%)",
                    get_u64(v, "recommended_infill_wall_overlap_pct").unwrap_or(15),
                    lang.pick("上限", "cap"),
                    get_u64(v, "max_infill_wall_overlap_pct").unwrap_or(15),
                ),
            ),
            (lang.pick("环境收紧", "Ambient"), amb_summary),
        ];
        for (title, desc) in steps {
            lines.push(hint_line(&format!("{title}: {desc}"), color));
        }
    }
    lines
}

// ---------------------------------------------------------------------------
// 12. Chamber Thermal Gate
// ---------------------------------------------------------------------------

fn render_chamber(material: &str, v: &Value, lang: Lang, color: bool) -> Vec<String> {
    let mat = get_str(v, "material_id").unwrap_or(material);
    let passed = get_bool(v, "passed").unwrap_or(false);
    let t_ch = get_f64(v, "estimated_chamber_temp_c").unwrap_or(0.0);
    let (gate_lbl, gate_sgr) = loc_gate_code(get_str(v, "gate_code").unwrap_or("CHAMBER-OK"), lang);
    let (right_plain, right_styled) = if passed {
        badge(
            &format!("✓ {} · {}°C", lang.pick("通过", "Pass"), fmt_num(t_ch, 1)),
            "1;32",
            color,
        )
    } else {
        badge(
            &format!(
                "✗ {} · {}°C",
                lang.pick("阻断", "Blocked"),
                fmt_num(t_ch, 1)
            ),
            "1;31",
            color,
        )
    };
    let mut lines = header_lines(
        lang.pick("腔温热稳定性门禁", "Chamber Thermal Gate"),
        &right_plain,
        Some(&right_styled),
        color,
        lang,
    );
    let w = lw(lang);

    let win = v.get("chamber_safe_window_c").and_then(Value::as_array);
    let w_lo = win
        .and_then(|a| a.first())
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let w_hi = win
        .and_then(|a| a.get(1))
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let enc = loc_enclosure(get_str(v, "enclosure_state").unwrap_or(""), lang);

    lines.push(kv_line(
        lang.pick("门禁结论", "Verdict"),
        &paint(&gate_lbl, gate_sgr, color),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("耗材与舱态", "Material & state"),
        &format!("{} · {enc}", paint(mat, "1", color)),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("估算腔温", "Est. chamber"),
        &format!(
            "{} ({} {}–{}°C)",
            paint(
                &format!("{}°C", fmt_num(t_ch, 2)),
                if passed { "1;36" } else { "1;31" },
                color
            ),
            lang.pick("安全窗口", "safe window"),
            fmt_num(w_lo, 0),
            fmt_num(w_hi, 0),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("热源与室温", "Thermal inputs"),
        &format!(
            "{} {}°C · {} {}°C · {} {}%",
            lang.pick("热床", "bed"),
            fmt_num(get_f64(v, "bed_temp_c").unwrap_or(0.0), 1),
            lang.pick("室温", "indoor"),
            fmt_num(get_f64(v, "indoor_temp_c").unwrap_or(0.0), 1),
            lang.pick("辅助风扇", "aux fan"),
            fmt_num(get_f64(v, "aux_fan_pct").unwrap_or(0.0), 0),
        ),
        w,
        color,
    ));

    let aux_pct = get_f64(v, "aux_fan_pct").unwrap_or(0.0);
    if let Some(fails) = v.get("failures").and_then(Value::as_array) {
        for f in fails {
            if let Some(s) = f.as_str() {
                let text = match lang {
                    Lang::Zh => clean_alert_text(s, lang),
                    Lang::En => {
                        if s.contains("严禁开启辅助侧吹风扇") {
                            format!(
                                "CHAMBER-02: {mat} forbids auxiliary side fan (currently {}% > 0%)",
                                fmt_num(aux_pct, 0)
                            )
                        } else if s.contains("处于封闭闷仓状态") {
                            format!(
                                "CHAMBER-01: {mat} in {enc} (est. {}°C) risks heat-creep clogs during long prints (limit {}°C); open door/lid or run 100% exhaust",
                                fmt_num(t_ch, 1),
                                fmt_num(w_hi, 1),
                            )
                        } else if s.starts_with("CHAMBER-01") {
                            format!(
                                "CHAMBER-01: {mat} in {enc} has est. chamber {}°C > safe max {}°C (heat-creep risk; open door/lid or run 100% exhaust)",
                                fmt_num(t_ch, 1),
                                fmt_num(w_hi, 1),
                            )
                        } else if s.starts_with("CHAMBER-02") {
                            format!(
                                "CHAMBER-02: {mat} is a high-shrink engineering polymer; {enc} (est. {}°C < {}°C) risks warping/delamination — close enclosure and preheat",
                                fmt_num(t_ch, 1),
                                fmt_num(w_lo, 0),
                            )
                        } else {
                            clean_alert_text(s, lang)
                        }
                    }
                };
                lines.push(fail_line(&text, color));
            }
        }
    }
    if let Some(warns) = v.get("warnings").and_then(Value::as_array) {
        for wn in warns {
            if let Some(s) = wn.as_str() {
                let text = match lang {
                    Lang::Zh => clean_alert_text(s, lang),
                    Lang::En => {
                        if s.starts_with("CHAMBER-01-WARN") {
                            format!(
                                "CHAMBER-01-WARN: {mat} est. chamber {}°C is close to {}°C limit; vent lid or open door to avoid heat creep",
                                fmt_num(t_ch, 1),
                                fmt_num(w_hi, 1),
                            )
                        } else if s.starts_with("CHAMBER-02-WARN") {
                            format!(
                                "CHAMBER-02-WARN: {mat} est. chamber {}°C < 40°C; preheat bed 10-15 min before printing",
                                fmt_num(t_ch, 1),
                            )
                        } else {
                            clean_alert_text(s, lang)
                        }
                    }
                };
                lines.push(warn_line(&text, color));
            }
        }
    }
    lines
}

// ---------------------------------------------------------------------------
// 13. HDT Service Thermal Gate
// ---------------------------------------------------------------------------

fn render_hdt(material: &str, v: &Value, lang: Lang, color: bool) -> Vec<String> {
    let mat = get_str(v, "material_id").unwrap_or(material);
    let passed = get_bool(v, "passed").unwrap_or(false);
    let gate_code = get_str(v, "gate_code").unwrap_or("HDT-OK");
    let (gate_lbl, gate_sgr) = loc_gate_code(gate_code, lang);
    let margin = get_f64(v, "thermal_margin_c");

    let (right_plain, right_styled) = match (passed, gate_code, margin) {
        (true, "HDT-01-PROTOTYPE-EXEMPT", Some(m)) => badge(
            &format!("! {} · {m:+.1} K", lang.pick("试装豁免", "Exempt")),
            "1;33",
            color,
        ),
        (true, "HDT-01-ELASTOMER", _) => badge(
            &format!("✓ {} · {mat}", lang.pick("弹性体提示", "Elastomer")),
            "36",
            color,
        ),
        (true, _, Some(m)) => badge(
            &format!("✓ {} · {m:+.1} K", lang.pick("通过", "Pass")),
            "1;32",
            color,
        ),
        (false, _, Some(m)) => badge(
            &format!("✗ {} · {m:+.1} K", lang.pick("裕度不足", "Blocked")),
            "1;31",
            color,
        ),
        (true, _, None) => badge(
            &format!("✓ {} · {mat}", lang.pick("通过", "Pass")),
            "1;32",
            color,
        ),
        (false, _, None) => badge(
            &format!("✗ {} · {mat}", lang.pick("阻断", "Blocked")),
            "1;31",
            color,
        ),
    };
    let mut lines = header_lines(
        lang.pick("热变形温度服役门禁", "HDT Service Thermal Gate"),
        &right_plain,
        Some(&right_styled),
        color,
        lang,
    );
    let w = lw(lang);

    let intent = loc_intent(
        get_str(v, "print_intent").unwrap_or("functional_indoor"),
        lang,
    );
    let hdt_text = match get_f64(v, "hdt_045mpa_c") {
        Some(h) => format!("{}°C", paint(&fmt_num(h, 1), "1", color)),
        None => lang
            .pick("无刚性热变形点 (弹性体)", "N/A (elastomer)")
            .to_string(),
    };
    let margin_text = match margin {
        Some(m) => format!(
            "{} ({} >= {} K)",
            paint(&format!("{m:+.1} K"), gate_sgr, color),
            lang.pick("最低要求", "min required"),
            fmt_num(get_f64(v, "min_required_margin_c").unwrap_or(10.0), 1),
        ),
        None => lang
            .pick("不适用 (核验压缩永久变形)", "N/A (check compression set)")
            .to_string(),
    };

    lines.push(kv_line(
        lang.pick("门禁结论", "Verdict"),
        &paint(&gate_lbl, gate_sgr, color),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("耗材与用途", "Material & intent"),
        &format!("{} · {intent}", paint(mat, "1", color)),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("热变形温度", "HDT (0.45 MPa)"),
        &hdt_text,
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("最高服役温度", "Max service temp"),
        &format!(
            "{}°C",
            fmt_num(get_f64(v, "service_temp_max_c").unwrap_or(40.0), 1)
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("耐热安全裕度", "Thermal margin"),
        &margin_text,
        w,
        color,
    ));

    let t_srv = get_f64(v, "service_temp_max_c").unwrap_or(40.0);
    let min_req = get_f64(v, "min_required_margin_c").unwrap_or(10.0);
    let hdt_val = get_f64(v, "hdt_045mpa_c");
    if let Some(fails) = v.get("failures").and_then(Value::as_array) {
        for f in fails {
            if let Some(s) = f.as_str() {
                let text = match lang {
                    Lang::Zh => clean_alert_text(s, lang),
                    Lang::En => {
                        if s.starts_with("HDT-01:") {
                            format!(
                                "HDT-01: {mat} HDT ({}°C) minus service temp ({}°C) gives {:+.1} K < {} K floor; pass --intent prototype_fit_test for fit tests only, or switch to PETG/PETG-CF/ABS/ASA/PA6-CF",
                                fmt_num(hdt_val.unwrap_or(0.0), 1),
                                fmt_num(t_srv, 1),
                                margin.unwrap_or(0.0),
                                fmt_num(min_req, 1),
                            )
                        } else {
                            clean_alert_text(s, lang)
                        }
                    }
                };
                lines.push(fail_line(&text, color));
            }
        }
    }
    if let Some(warns) = v.get("warnings").and_then(Value::as_array) {
        for wn in warns {
            if let Some(s) = wn.as_str() {
                let text = match lang {
                    Lang::Zh => clean_alert_text(s, lang),
                    Lang::En => {
                        if s.starts_with("HDT-01-ELASTOMER") {
                            format!(
                                "HDT-01-ELASTOMER: {mat} is an elastomer with no rigid HDT; verify compression set and softening creep at {}°C",
                                fmt_num(t_srv, 1),
                            )
                        } else if s.starts_with("HDT-01-PROTOTYPE-EXEMPT") {
                            format!(
                                "HDT-01-PROTOTYPE-EXEMPT: {mat} HDT ({}°C) is insufficient for {}°C functional service (margin {:+.1} K < {} K); allowed for prototype fit tests only",
                                fmt_num(hdt_val.unwrap_or(0.0), 1),
                                fmt_num(t_srv, 1),
                                margin.unwrap_or(0.0),
                                fmt_num(min_req, 1),
                            )
                        } else {
                            clean_alert_text(s, lang)
                        }
                    }
                };
                lines.push(warn_line(&text, color));
            }
        }
    }
    lines
}

// ---------------------------------------------------------------------------
// 14. Ambient Environment Snapshot
// ---------------------------------------------------------------------------

fn render_ambient(v: &Value, lang: Lang, color: bool) -> Vec<String> {
    let (src_full, src_short) =
        loc_ambient_source(get_str(v, "source").unwrap_or("nominal_default"), lang);
    let t_in = get_f64(v, "indoor_temp_c");
    let rh_in = get_f64(v, "indoor_rh_pct");
    let right_plain = match (t_in, rh_in) {
        (Some(t), Some(rh)) => format!("{src_short} · {}°C / {}%", fmt_num(t, 1), fmt_num(rh, 0)),
        _ => src_short,
    };
    let right_styled = paint(&right_plain, "36", color);
    let mut lines = header_lines(
        lang.pick("打印环境温湿度快照", "Ambient Environment Snapshot"),
        &right_plain,
        Some(&right_styled),
        color,
        lang,
    );
    let w = lw(lang);

    lines.push(kv_line(
        lang.pick("数据来源", "Data source"),
        &src_full,
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("室内温湿度", "Indoor climate"),
        &match lang {
            Lang::Zh => format!(
                "{} · 相对湿度 {}",
                paint(&fmt_opt_num(t_in, 1, "°C", lang), "1", color),
                fmt_opt_num(rh_in, 1, "%", lang),
            ),
            Lang::En => format!(
                "{} · {} RH",
                paint(&fmt_opt_num(t_in, 1, "°C", lang), "1", color),
                fmt_opt_num(rh_in, 1, "%", lang),
            ),
        },
        w,
        color,
    ));
    let t_out = get_f64(v, "outdoor_temp_c");
    let rh_out = get_f64(v, "outdoor_rh_pct");
    lines.push(kv_line(
        lang.pick("室外温湿度", "Outdoor climate"),
        &if t_out.is_none() && rh_out.is_none() {
            paint(
                lang.pick("未采集 (离线基准模式)", "Not measured (offline nominal)"),
                "2",
                color,
            )
        } else {
            match lang {
                Lang::Zh => format!(
                    "{} · 相对湿度 {}",
                    fmt_opt_num(t_out, 1, "°C", lang),
                    fmt_opt_num(rh_out, 1, "%", lang),
                ),
                Lang::En => format!(
                    "{} · {} RH",
                    fmt_opt_num(t_out, 1, "°C", lang),
                    fmt_opt_num(rh_out, 1, "%", lang),
                ),
            }
        },
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("机箱与腔内", "Enclosure"),
        &format!(
            "{} · {} {} · {} {}",
            loc_enclosure(
                get_str(v, "enclosure_type").unwrap_or("enclosed_exhaust_100"),
                lang
            ),
            lang.pick("腔温", "chamber"),
            fmt_opt_num(get_f64(v, "chamber_temp_c"), 1, "°C", lang),
            lang.pick("腔湿", "RH"),
            fmt_opt_num(get_f64(v, "chamber_rh_pct"), 1, "%", lang),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("暖通与干箱", "HVAC & AMS"),
        &format!(
            "{} · {} {}",
            loc_hvac(get_str(v, "hvac_mode").unwrap_or("unconditioned"), lang),
            lang.pick("耗材箱湿度", "AMS RH"),
            fmt_opt_num(get_f64(v, "ams_rh_pct"), 1, "%", lang),
        ),
        w,
        color,
    ));
    if let Some(obs) = get_str(v, "observed_at_utc") {
        lines.push(kv_line(
            lang.pick("观测时间", "Observed (UTC)"),
            &sanitize_cli_text(obs),
            w,
            color,
        ));
    }
    lines
}

// ---------------------------------------------------------------------------
// 15. Airduct Mode & 4-Fan Coupled Control Plan
// ---------------------------------------------------------------------------

fn render_airflow(material: &str, v: &Value, lang: Lang, color: bool) -> Vec<String> {
    let mat = get_str(v, "material_id").unwrap_or(material);
    let mode_raw = get_str(v, "airduct_mode").unwrap_or("chamber_retention_mode");
    let mode_lbl = match (mode_raw, lang) {
        ("cooling_mode", Lang::Zh) => "冷却模式 (M145 P0 · 外吸冷风)",
        ("cooling_mode", Lang::En) => "Cooling Mode (M145 P0 · external cold intake)",
        ("chamber_retention_mode", Lang::Zh) => "腔温保持模式 (M145 P1 · 腔内循环过滤)",
        ("chamber_retention_mode", Lang::En) => {
            "Chamber Retention Mode (M145 P1 · internal filtration)"
        }
        ("open_ambient", Lang::Zh) => "开放式自然对流 (无封箱风道)",
        ("open_ambient", Lang::En) => "Open Ambient (no chamber airduct)",
        (other, _) => other,
    };
    let right_plain = format!("{mat} · {mode_lbl}");
    let right_styled = paint(
        &right_plain,
        if mode_raw == "cooling_mode" {
            "36"
        } else {
            "32"
        },
        color,
    );
    let mut lines = header_lines(
        lang.pick(
            "机箱风道与四风扇协同控制方案",
            "Chamber Airduct & 4-Fan Plan",
        ),
        &right_plain,
        Some(&right_styled),
        color,
        lang,
    );
    let w = lw(lang);

    lines.push(kv_line(
        lang.pick("风道模式", "Airduct Mode"),
        &paint(mode_lbl, "1", color),
        w,
        color,
    ));

    let pmin = get_f64(v, "part_fan_min_pct").unwrap_or(0.0);
    let pmax = get_f64(v, "part_fan_max_pct").unwrap_or(0.0);
    let pov = get_f64(v, "overhang_fan_pct").unwrap_or(0.0);
    let ov_thr = get_str(v, "overhang_fan_threshold").unwrap_or("25%");
    lines.push(kv_line(
        lang.pick("部件风扇 (P1)", "Part Fan (P1)"),
        &format!(
            "{}% ~ {}% · {} {}% (@ {ov_thr})",
            fmt_num(pmin, 0),
            fmt_num(pmax, 0),
            lang.pick("悬垂/桥接", "overhang/bridge"),
            fmt_num(pov, 0),
        ),
        w,
        color,
    ));

    let r_role = get_str(v, "right_fan_role").unwrap_or("none");
    let r_pct = get_f64(v, "right_fan_pct").unwrap_or(0.0);
    let r_role_lbl = match (r_role, lang) {
        ("internal_filtration", Lang::Zh) => "腔内循环过滤",
        ("internal_filtration", Lang::En) => "Internal carbon/HEPA filtration",
        ("cooling_intake", Lang::Zh) => "外吸冷风辅助冷却",
        ("cooling_intake", Lang::En) => "External cold air intake cooling",
        ("side_aux", Lang::Zh) => "单侧辅助冷却",
        ("side_aux", Lang::En) => "Side auxiliary cooling",
        (_, Lang::Zh) => "关闭 / 无",
        (_, Lang::En) => "Off / None",
    };
    lines.push(kv_line(
        lang.pick("右风扇 (P2)", "Right Fan (P2)"),
        &format!("{}% ({r_role_lbl})", fmt_num(r_pct, 0)),
        w,
        color,
    ));

    let l_dec = get_str(v, "left_aux_decision").unwrap_or("disable");
    let l_pct = get_f64(v, "left_aux_fan_pct").unwrap_or(0.0);
    let l_rec = get_f64(v, "left_aux_recommended_if_installed_pct").unwrap_or(0.0);
    let (l_lbl, l_tone) = match (l_dec, lang) {
        ("enable", Lang::Zh) => ("建议开启", "1;32"),
        ("enable", Lang::En) => ("Enable", "1;32"),
        ("conditional_low", Lang::Zh) => ("条件低档开启", "1;33"),
        ("conditional_low", Lang::En) => ("Conditional low", "1;33"),
        ("disable", Lang::Zh) => ("严禁开启 (强制关闭)", "1;31"),
        ("disable", Lang::En) => ("Disable (forced 0%)", "1;31"),
        (_, Lang::Zh) => ("未装或接口被过滤占用 (关闭)", "2"),
        (_, Lang::En) => ("Unavailable / replaced (off)", "2"),
    };
    let l_extra = if l_dec == "unavailable" && l_rec > 0.0 {
        format!(
            " · {} {}%",
            lang.pick("若加装建议", "if installed"),
            fmt_num(l_rec, 0)
        )
    } else {
        String::new()
    };
    lines.push(kv_line(
        lang.pick("左辅助 (P10)", "Left Aux (P10)"),
        &format!(
            "{} · {}%{l_extra}",
            paint(l_lbl, l_tone, color),
            fmt_num(l_pct, 0),
        ),
        w,
        color,
    ));

    let exh = get_f64(v, "exhaust_fan_pct").unwrap_or(0.0);
    let m142_s = get_str(v, "exhaust_autocool_m142")
        .map(|s| format!(" · {s}"))
        .unwrap_or_else(|| {
            if get_bool(v, "post_print_air_filtration").unwrap_or(false) {
                format!(
                    " · {}",
                    lang.pick(
                        "打印中锁温, 完成后外排净化",
                        "sealed in-print, purge on finish"
                    )
                )
            } else {
                String::new()
            }
        });
    lines.push(kv_line(
        lang.pick("外排 (P3/M142)", "Exhaust (P3)"),
        &format!("{}%{m142_s}", fmt_num(exh, 0)),
        w,
        color,
    ));

    let vitrif = get_u64(v, "temperature_vitrification_c").unwrap_or(55);
    let ch_t = get_u64(v, "chamber_temperature_target_c").unwrap_or(0);
    let slicer_aux = get_f64(v, "slicer_additional_cooling_fan_speed_pct").unwrap_or(0.0);
    let first_x = get_f64(v, "slicer_first_x_layer_fan_speed_pct").unwrap_or(0.0);
    let close_l = get_u64(v, "close_aux_fan_first_layers").unwrap_or(3);
    let full_l = get_u64(v, "aux_fan_full_speed_layer").unwrap_or(5);
    lines.push(kv_line(
        lang.pick("切片触发键", "Slicer Keys"),
        &format!(
            "vitrif={vitrif}°C · chamber={ch_t}°C · aux={}% · L1_aux={}% · ramp=L{close_l}->L{full_l}",
            fmt_num(slicer_aux, 0),
            fmt_num(first_x, 0),
        ),
        w,
        color,
    ));

    let t_ch = get_f64(v, "estimated_chamber_temp_c").unwrap_or(30.0);
    let hc = get_str(v, "heat_creep_risk").unwrap_or("OK");
    let enc_rec = loc_enclosure(
        get_str(v, "enclosure_recommendation").unwrap_or("enclosed_exhaust_100"),
        lang,
    );
    lines.push(kv_line(
        lang.pick("仓温与封箱", "Chamber & Door"),
        &format!(
            "{}°C · {} {hc} · {} {enc_rec}",
            fmt_num(t_ch, 1),
            lang.pick("热蠕变", "heat-creep"),
            lang.pick("建议", "recommended"),
        ),
        w,
        color,
    ));

    if let Some(reasons) = v.get("left_aux_trigger_reasons").and_then(Value::as_array)
        && !reasons.is_empty()
    {
        lines.push(String::new());
        lines.push(section_heading(
            lang.pick("左辅助风扇与风道决策依据", "Left-Aux & Airduct Rationale"),
            color,
        ));
        for r in reasons {
            if let Some(s) = r.as_str() {
                let text = match lang {
                    Lang::Zh => clean_alert_text(s, lang),
                    Lang::En => localize_airflow_note_en(s),
                };
                lines.push(neutral_line(&text, color));
            }
        }
    }
    if let Some(warns) = v.get("warnings").and_then(Value::as_array) {
        for wn in warns {
            if let Some(s) = wn.as_str() {
                let text = match lang {
                    Lang::Zh => clean_alert_text(s, lang),
                    Lang::En => localize_airflow_note_en(s),
                };
                lines.push(warn_line(&text, color));
            }
        }
    }
    lines
}

fn localize_airflow_note_en(raw: &str) -> String {
    crate::i18n::translate_airflow_note_en(raw).unwrap_or_else(|| clean_alert_text(raw, Lang::En))
}

fn render_bottom_fusion(material: &str, v: &Value, lang: Lang, color: bool) -> Vec<String> {
    let w = lang.pick("20", "22").parse::<usize>().unwrap_or(20);
    let mat = get_str(v, "material_id").unwrap_or(material);
    let bed = loc_plate(get_str(v, "bed_type").unwrap_or("Engineering Plate"), lang);
    let right = format!("{mat} · {bed}");
    let mut lines = header_lines(
        lang.pick("底面无缝融合预算", "Seamless Bottom Fusion"),
        &right,
        Some(&paint(&right, "36", color)),
        color,
        lang,
    );
    let min_lbl = lang.pick("下限", "min");
    let cap_lbl = lang.pick("上限", "cap");
    lines.push(kv_line(
        lang.pick("推荐首层流量比", "Rec. 1st-Layer Flow"),
        &format!(
            "{} ({min_lbl} {}, {cap_lbl} {})",
            fmt_num(get_f64(v, "k_seamless_recommended").unwrap_or(1.05), 3),
            fmt_num(get_f64(v, "k_seamless_min").unwrap_or(1.03), 3),
            fmt_num(get_f64(v, "k_plow_max_allowed").unwrap_or(1.10), 3),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("等效底面挤出", "Effective Bottom E1"),
        &format!(
            "{} ({min_lbl} {}, {cap_lbl} {})",
            fmt_num(get_f64(v, "effective_bottom_flow").unwrap_or(1.03), 4),
            fmt_num(
                get_f64(v, "effective_bottom_flow_seamless_min").unwrap_or(1.015),
                3
            ),
            fmt_num(
                get_f64(v, "effective_bottom_flow_plow_cap").unwrap_or(1.05),
                3
            ),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("首层填充速度", "1st-Layer Infill V"),
        &format!(
            "{} mm/s ({cap_lbl} {} mm/s)",
            fmt_num(
                get_f64(v, "recommended_initial_layer_infill_speed_mm_s").unwrap_or(35.0),
                1
            ),
            fmt_num(
                get_f64(v, "max_initial_layer_infill_speed_mm_s").unwrap_or(42.0),
                1
            ),
        ),
        w,
        color,
    ));
    let pat = loc_surface_pattern(
        get_str(v, "recommended_bottom_surface_pattern").unwrap_or("monotonic"),
        lang,
    );
    lines.push(kv_line(
        lang.pick("推荐底面图案", "Bottom Pattern"),
        &pat,
        w,
        color,
    ));
    lines
}

fn render_vlh_smooth(material: &str, v: &Value, lang: Lang, color: bool) -> Vec<String> {
    let w = lang.pick("20", "22").parse::<usize>().unwrap_or(20);
    let mat = get_str(v, "material_id").unwrap_or(material);
    let base_h = fmt_num(get_f64(v, "base_layer_height_mm").unwrap_or(0.20), 2);
    let right = match lang {
        Lang::Zh => format!("{mat} · 基准层高 {base_h}mm"),
        Lang::En => format!("{mat} · H={base_h}mm"),
    };
    let mut lines = header_lines(
        lang.pick("变层高余弦平滑规划", "Cosine VLH Curve Smoother"),
        &right,
        Some(&paint(&right, "36", color)),
        color,
        lang,
    );
    lines.push(kv_line(
        lang.pick("原始最大阶跃", "Raw Max Jump"),
        &format!(
            "{}x (ΔH={} mm)",
            fmt_num(get_f64(v, "raw_max_step_ratio").unwrap_or(1.0), 2),
            fmt_num(get_f64(v, "raw_max_step_delta_mm").unwrap_or(0.0), 3),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("平滑后最大阶跃", "Smoothed Max Jump"),
        &format!(
            "{}x (ΔH={} mm)",
            fmt_num(get_f64(v, "smoothed_max_step_ratio").unwrap_or(1.0), 2),
            fmt_num(get_f64(v, "smoothed_max_step_delta_mm").unwrap_or(0.0), 3),
        ),
        w,
        color,
    ));
    lines.push(kv_line(
        lang.pick("插入过渡区间数", "Transition Bands"),
        &v.get("transition_bands_inserted")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .to_string(),
        w,
        color,
    ));
    if let Some(arr) = v.get("bands").and_then(Value::as_array) {
        for b in arr.iter().take(12) {
            let z0 = fmt_num(get_f64(b, "min_z_mm").unwrap_or(0.0), 2);
            let z1 = fmt_num(get_f64(b, "max_z_mm").unwrap_or(0.0), 2);
            let lh = fmt_num(get_f64(b, "layer_height_mm").unwrap_or(0.20), 2);
            let vw = fmt_num(get_f64(b, "outer_wall_speed_mm_s").unwrap_or(45.0), 0);
            let ww = fmt_num(get_f64(b, "outer_wall_line_width_mm").unwrap_or(0.45), 2);
            let tag = if b
                .get("is_transition")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                lang.pick("过渡", "ramp")
            } else {
                lang.pick("目标", "band")
            };
            let line = match lang {
                Lang::Zh => {
                    format!("  [{z0}..{z1}] 层高 {lh}mm · 外墙宽 {ww} · 外墙速 {vw} ({tag})")
                }
                Lang::En => {
                    format!("  [{z0}..{z1}] H={lh}mm · wall {ww}mm · speed {vw}mm/s ({tag})")
                }
            };
            lines.push(line);
        }
    }
    lines
}

// ---------------------------------------------------------------------------
// Defensive fallback (should never be reached for the 14 registered solvers)
// ---------------------------------------------------------------------------

fn render_fallback(
    solver: &str,
    material: &str,
    val: &Value,
    lang: Lang,
    color: bool,
) -> Vec<String> {
    let right = format!("{solver} · {material}");
    let mut lines = header_lines(
        lang.pick("FDM 物理模型求解", "FDM Physics Solver"),
        &right,
        Some(&paint(&right, "36", color)),
        color,
        lang,
    );
    lines.push(format!("  {val}"));
    lines
}
