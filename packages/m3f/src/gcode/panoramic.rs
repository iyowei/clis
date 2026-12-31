//! Stage-2 panoramic G-code gates:
//! - `HULL-01`: Benchy hull-line layer-time / solid-ratio jump detector
//! - `PA-01`: `M900 K<val>` pressure-advance physical window validator

use std::collections::BTreeSet;
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::physics::materials::get_material_profile;
use crate::physics::round_n;
use crate::rules::panoramic::{
    HULL_LINE_LAYER_TIME_JUMP_RATIO, PA_K_WINDOW_ELASTOMER, PA_K_WINDOW_RIGID,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HullLineReport {
    pub passed: bool,
    pub max_adjacent_time_jump_ratio: f64,
    pub suspect_layers: Vec<(usize, f64, f64, f64)>,
    pub warnings: Vec<String>,
}

fn parse_f(raw: &str) -> Option<f64> {
    let s = raw.trim().trim_end_matches('%').trim();
    if s.is_empty() {
        return None;
    }
    let v = fast_float2::parse::<f64, _>(s).ok()?;
    v.is_finite().then_some(v)
}

pub fn analyze_benchy_hull_line_gcode(
    gcode_text: &str,
    jump_ratio_threshold: f64,
) -> HullLineReport {
    let mut layer_z: Vec<f64> = Vec::new();
    let mut layer_time_s: Vec<f64> = Vec::new();
    let mut layer_solid_e: Vec<f64> = Vec::new();
    let mut layer_total_e: Vec<f64> = Vec::new();

    let mut cur_z = 0.0_f64;
    let mut cur_t = 0.0_f64;
    let mut cur_solid = 0.0_f64;
    let mut cur_tot = 0.0_f64;
    let mut cur_feat = String::new();
    let mut cur_x = 0.0_f64;
    let mut cur_y = 0.0_f64;
    let mut cur_e = 0.0_f64;
    let mut abs_extrusion = false;
    let mut cur_f_mm_s = 60.0_f64;
    let mut in_layer = false;

    let flush = |in_layer: bool,
                 cur_tot: f64,
                 cur_z: f64,
                 cur_t: f64,
                 cur_solid: f64,
                 layer_z: &mut Vec<f64>,
                 layer_time_s: &mut Vec<f64>,
                 layer_solid_e: &mut Vec<f64>,
                 layer_total_e: &mut Vec<f64>| {
        if in_layer && cur_tot > 0.5 {
            layer_z.push(cur_z);
            layer_time_s.push(cur_t);
            layer_solid_e.push(cur_solid);
            layer_total_e.push(cur_tot);
        }
    };

    for ln in gcode_text.lines() {
        let s = ln.trim();
        if s.is_empty() {
            continue;
        }
        if s.starts_with("M82") {
            abs_extrusion = true;
            continue;
        }
        if s.starts_with("M83") {
            abs_extrusion = false;
            continue;
        }
        if s.starts_with("G92 ") {
            for tok in s.split_ascii_whitespace().skip(1) {
                if tok.starts_with(';') {
                    break;
                }
                if let Some(rest) = tok.strip_prefix('E')
                    && let Some(v) = parse_f(rest)
                {
                    cur_e = v;
                }
            }
            continue;
        }
        if s.starts_with("; CHANGE_LAYER") || s.starts_with(";LAYER_CHANGE") {
            flush(
                in_layer,
                cur_tot,
                cur_z,
                cur_t,
                cur_solid,
                &mut layer_z,
                &mut layer_time_s,
                &mut layer_solid_e,
                &mut layer_total_e,
            );
            cur_t = 0.0;
            cur_solid = 0.0;
            cur_tot = 0.0;
            in_layer = true;
            continue;
        }
        if let Some(rest) = s.strip_prefix("; Z_HEIGHT:") {
            if let Some(zv) = parse_f(rest) {
                cur_z = zv;
            }
            continue;
        }
        if let Some(rest) = s
            .strip_prefix("; FEATURE:")
            .or_else(|| s.strip_prefix(";TYPE:"))
        {
            cur_feat = rest.trim().to_ascii_lowercase();
            continue;
        }
        let is_linear = s.starts_with("G1 ") || s.starts_with("G0 ");
        let is_arc_cw = s.starts_with("G2 ");
        let is_arc_ccw = s.starts_with("G3 ");
        if is_linear || is_arc_cw || is_arc_ccw {
            let mut nx = cur_x;
            let mut ny = cur_y;
            let mut i_off = 0.0_f64;
            let mut j_off = 0.0_f64;
            let mut r_tok: Option<f64> = None;
            let mut de = 0.0_f64;
            for tok in s.split_ascii_whitespace().skip(1) {
                if tok.starts_with(';') {
                    break;
                }
                let tb = tok.as_bytes();
                if tb.len() < 2 {
                    continue;
                }
                match tb[0] {
                    b'X' => {
                        if let Some(v) = parse_f(&tok[1..]) {
                            nx = v;
                        }
                    }
                    b'Y' => {
                        if let Some(v) = parse_f(&tok[1..]) {
                            ny = v;
                        }
                    }
                    b'I' => {
                        if let Some(v) = parse_f(&tok[1..]) {
                            i_off = v;
                        }
                    }
                    b'J' => {
                        if let Some(v) = parse_f(&tok[1..]) {
                            j_off = v;
                        }
                    }
                    b'R' => {
                        if let Some(v) = parse_f(&tok[1..]) {
                            r_tok = Some(v);
                        }
                    }
                    b'F' => {
                        if let Some(v) = parse_f(&tok[1..])
                            && v > 0.0
                        {
                            cur_f_mm_s = v / 60.0;
                        }
                    }
                    b'E' => {
                        if let Some(v) = parse_f(&tok[1..]) {
                            if abs_extrusion {
                                if v > cur_e {
                                    de = v - cur_e;
                                }
                                cur_e = v;
                            } else if v > 0.0 {
                                de = v;
                            }
                        }
                    }
                    _ => {}
                }
            }
            let dist = if is_linear {
                (nx - cur_x).hypot(ny - cur_y)
            } else {
                arc_move_length_2d([cur_x, cur_y], [nx, ny], [i_off, j_off], r_tok, is_arc_ccw)
            };
            cur_x = nx;
            cur_y = ny;
            if dist > 0.0 && cur_f_mm_s > 0.1 {
                cur_t += dist / cur_f_mm_s;
            }
            if de > 0.0 {
                cur_tot += de;
                if cur_feat.contains("solid")
                    || cur_feat.contains("top surface")
                    || cur_feat.contains("bottom surface")
                {
                    cur_solid += de;
                }
            }
        }
    }
    flush(
        in_layer,
        cur_tot,
        cur_z,
        cur_t,
        cur_solid,
        &mut layer_z,
        &mut layer_time_s,
        &mut layer_solid_e,
        &mut layer_total_e,
    );

    let mut max_jump = 1.0_f64;
    let mut suspects: Vec<(usize, f64, f64, f64)> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    for i in 4..layer_time_s.len() {
        let t_prev = layer_time_s[i - 1].max(0.5);
        let t_cur = layer_time_s[i].max(0.5);
        let ratio = (t_cur / t_prev).max(t_prev / t_cur);
        if ratio > max_jump {
            max_jump = ratio;
        }
        let sol_prev = layer_solid_e[i - 1] / layer_total_e[i - 1].max(1e-6);
        let sol_cur = layer_solid_e[i] / layer_total_e[i].max(1e-6);
        if ratio >= jump_ratio_threshold
            && (sol_cur - sol_prev).abs() >= 0.35
            && t_cur.max(t_prev) >= 8.0
        {
            suspects.push((
                i,
                round_n(layer_z[i], 2),
                round_n(t_prev, 1),
                round_n(t_cur, 1),
            ));
        }
    }
    if !suspects.is_empty() {
        let sample: Vec<String> = suspects
            .iter()
            .take(3)
            .map(|(idx, z, tp, tc)| format!("L{idx}@Z={z}mm({tp:.1}s->{tc:.1}s)"))
            .collect();
        warnings.push(format!(
            "HULL-01: 检出 {} 处实心↔稀疏层耗时剧烈阶跃 ({}, max={max_jump:.2}x >= {jump_ratio_threshold}x), 易在外墙形成 Benchy 船体水平收缩线 (建议增加内部倒角/缓冲实心层或保持恒定外墙速度)",
            suspects.len(),
            sample.join(", ")
        ));
    }

    HullLineReport {
        passed: suspects.is_empty(),
        max_adjacent_time_jump_ratio: round_n(max_jump, 3),
        suspect_layers: suspects,
        warnings,
    }
}

fn arc_move_length_2d(
    p0: [f64; 2],
    p1: [f64; 2],
    ij: [f64; 2],
    r_tok: Option<f64>,
    ccw: bool,
) -> f64 {
    let chord = (p1[0] - p0[0]).hypot(p1[1] - p0[1]);
    if let Some(r_raw) = r_tok {
        let r = r_raw.abs();
        if r > 1e-6 && chord > 1e-9 && chord <= 2.0 * r + 1e-6 {
            let sin_half = (0.5 * chord / r).clamp(0.0, 1.0);
            let mut sweep = 2.0 * sin_half.asin();
            if r_raw < 0.0 {
                sweep = std::f64::consts::TAU - sweep;
            }
            return r * sweep;
        }
        return chord;
    }
    let cx = p0[0] + ij[0];
    let cy = p0[1] + ij[1];
    let r = (p0[0] - cx).hypot(p0[1] - cy);
    if r <= 1e-6 {
        return chord;
    }
    let a0 = (p0[1] - cy).atan2(p0[0] - cx);
    let a1 = (p1[1] - cy).atan2(p1[0] - cx);
    let mut sweep = if ccw { a1 - a0 } else { a0 - a1 };
    if sweep <= 1e-9 {
        sweep += std::f64::consts::TAU;
    }
    r * sweep
}

pub fn analyze_benchy_hull_line_gcode_default(gcode_text: &str) -> HullLineReport {
    analyze_benchy_hull_line_gcode(gcode_text, HULL_LINE_LAYER_TIME_JUMP_RATIO)
}

static M900_K_RE: OnceLock<Regex> = OnceLock::new();

fn m900_k_re() -> &'static Regex {
    M900_K_RE.get_or_init(|| {
        Regex::new(r"\bM900\b[^\n;]*?\bK(-?[0-9]+(?:\.[0-9]+)?)\b").expect("valid M900 regex")
    })
}

pub fn audit_gcode_pressure_advance_window(
    gcode_text: &str,
    material_id: &str,
    require_explicit_m900: bool,
) -> (bool, Vec<f64>, Vec<String>) {
    // Scan executable G-code outside config/comment/end-macro blocks so Bambu Studio's
    // `filament_start_gcode` (`M900 K...` emitted prior to `; CHANGE_LAYER`) is properly observed.
    let mut exec_lines = Vec::new();
    let mut in_config_block = false;
    let mut in_end_macro = false;
    for ln in gcode_text.lines() {
        let s = ln.trim();
        if s.starts_with("; CONFIG_BLOCK_START") {
            in_config_block = true;
            continue;
        }
        if s.starts_with("; CONFIG_BLOCK_END") {
            in_config_block = false;
            continue;
        }
        if in_config_block {
            continue;
        }
        if s.starts_with("; MACHINE_END_GCODE") && !s.starts_with("; MACHINE_END_GCODE_END") {
            in_end_macro = true;
            continue;
        }
        if s.starts_with("; EXECUTABLE_BLOCK_END") || s.starts_with("; END gcode") {
            break;
        }
        if in_end_macro {
            continue;
        }
        if s.starts_with(';') || s.is_empty() {
            continue;
        }
        let code = match s.find(';') {
            Some(pos) => s[..pos].trim(),
            None => s,
        };
        if !code.is_empty() {
            exec_lines.push(code);
        }
    }
    let scan_text = exec_lines.join("\n");

    let mut vals_set: BTreeSet<i64> = BTreeSet::new();
    for cap in m900_k_re().captures_iter(&scan_text) {
        if let Some(m) = cap.get(1)
            && let Some(fv) = parse_f(m.as_str())
        {
            vals_set.insert((round_n(fv, 4) * 10_000.0).round() as i64);
        }
    }
    if vals_set.is_empty() {
        if require_explicit_m900 {
            return (
                false,
                Vec::new(),
                vec![format!(
                    "PA-01: 3MF 已启用 enable_pressure_advance=1, 但实切 G-code 中未检出任何有效 M900 K<val> 指令 (请检查 {material_id} 槽 filament_start_gcode 是否注入 M900)"
                )],
            );
        }
        return (true, Vec::new(), Vec::new());
    }
    let uniq: Vec<f64> = vals_set
        .into_iter()
        .map(|i| (i as f64) / 10_000.0)
        .collect();
    let is_elastomer = get_material_profile(material_id)
        .map(|m| m.is_elastomer)
        .unwrap_or_else(|_| material_id.to_ascii_uppercase().contains("TPU"));
    let (lo, hi) = if is_elastomer {
        PA_K_WINDOW_ELASTOMER
    } else {
        PA_K_WINDOW_RIGID
    };
    let mut failures = Vec::new();
    for &kv in &uniq {
        if kv < lo - 1e-6 || kv > hi + 1e-6 {
            failures.push(format!(
                "PA-01: G-code 实切压力提前 M900 K={kv} 越出 {material_id} 直驱安全物理窗 [{lo}, {hi}] (负值/过小致拐角鼓包/小面积过挤, 过大致拐角拉断/孔洞)"
            ));
        }
    }
    (failures.is_empty(), uniq, failures)
}
