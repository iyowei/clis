use std::collections::{BTreeMap, BTreeSet};

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::archive::context::ThreeMFArchiveContext;
use crate::geometry::mesh_topology::{
    analyze_bottom_surface_regions_core, analyze_top_surface_regions_core,
};
use crate::physics::{require_finite, round_n};

pub const BASELINE_TOP_SURFACE_PATTERN: &str = "monotonic";
pub const BASELINE_BOTTOM_SURFACE_PATTERN: &str = "monotonic";
pub const FORBIDDEN_BASELINE_PATTERNS: &[&str] = &["monotonicline", "rectilinear"];
pub const VALID_SURFACE_PATTERNS: &[&str] = &[
    "monotonic",
    "monotonicline",
    "rectilinear",
    "alignedrectilinear",
    "concentric",
    "hilbertcurve",
    "archimedeanchords",
    "octagramspiral",
];
pub const VALID_IRONING_TYPES: &[&str] = &["no ironing", "top", "topmost", "all"];
pub const VALID_IRONING_PATTERNS: &[&str] = &["zig-zag", "concentric"];

pub const TSP_MIN_CIRCULARITY: f64 = 0.96;
pub const TSP_MAX_RADIAL_RUNOUT_DELTA_R: f64 = 0.04;
pub const TSP_MAX_CONCENTRICITY_ECCENTRICITY: f64 = 0.10;
pub const TSP_MAX_NARROW_RING_CORE_WIDTH_FACTOR: f64 = 8.0;
pub const TSP_WALL_CONSUMED_SLIT_FACTOR: f64 = 2.5;
pub const TSP_MIN_ELIGIBLE_AREA_RATIO: f64 = 0.70;
pub const TSP_MIN_SOLID_DISC_TOP_SHELL_MM: f64 = 1.0;
pub const TSP_MAX_SPARSE_DISC_RADIUS_MM: f64 = 50.0;
pub const TSP_MAX_COMPOSITE_DISC_RADIUS_MM: f64 = 40.0;
pub const TSP_HOOP_SIDE_WELD_EFFICIENCY: f64 = 0.75;

pub const REGION_CLASS_R1: &str = "R1_NARROW_ANNULUS";
pub const REGION_CLASS_R1_SPLIT: &str = "R1_SPLIT_CURVED_RING";
pub const REGION_CLASS_R1_D1: &str = "R1_D1_COMPOSITE_AXISYMMETRIC";
pub const REGION_CLASS_D1: &str = "D1_SOLID_DISC";
pub const REGION_CLASS_M1: &str = "M1_MONOTONIC_REQUIRED";

pub const BSP_MIN_CIRCULARITY: f64 = 0.96;
pub const BSP_MAX_RADIAL_RUNOUT_DELTA_R: f64 = 0.04;
pub const BSP_MAX_CONCENTRICITY_ECCENTRICITY: f64 = 0.10;
pub const BSP_MAX_NARROW_RING_CORE_WIDTH_FACTOR: f64 = 8.0;
pub const BSP_MIN_ELIGIBLE_AREA_RATIO: f64 = 0.70;
pub const BSP_MAX_SOLID_DISC_RADIUS_MM: f64 = 35.0;
pub const BSP_MAX_OVERHANG_BOTTOM_AREA_RATIO: f64 = 0.10;
pub const BSP_MAX_OVERHANG_BOTTOM_SPAN_FACTOR: f64 = 2.0;
pub const BSP_MAX_FIRST_LAYER_FLOW_FOR_DISC_SPIRAL: f64 = 1.04;

pub const REGION_CLASS_B_R1: &str = "B_R1_BED_NARROW_ANNULUS";
pub const REGION_CLASS_B_R1_SPLIT: &str = "B_R1_BED_SPLIT_CURVED_RING";
pub const REGION_CLASS_B_D1: &str = "B_D1_BED_COMPACT_DISC";
pub const REGION_CLASS_B_M1: &str = "B_M1_MONOTONIC_REQUIRED";

pub const IRN_VALID_SCENARIOS: &[&str] = &["none", "slide", "seal", "cosmetic_flat"];
pub const IRN_NOZZLE_FLAT_DIAMETER_MM: f64 = 1.0;
pub const IRN_MIN_FEATURE_WIDTH_MM: f64 = 6.0;
pub const IRN_MIN_AREA_MM2: f64 = 200.0;
pub const IRN_MIN_COSMETIC_FLAT_AREA_MM2: f64 = 400.0;
pub const IRN_MAX_R1_AREA_RATIO: f64 = 0.30;
pub const IRN_MIN_TOP_SHELL_THICKNESS_MM: f64 = 1.20;
pub const IRN_HIGH_INFILL_BYPASS_DENSITY: f64 = 0.40;
pub const IRN_MAX_TOP_SOLID_FLOW_RATIO: f64 = 1.00;
pub const IRN_GROOVE_AREA_COEFF: f64 = (1.0 - std::f64::consts::FRAC_PI_4) / 2.0;
pub const IRN_SPEED_RANGE_MM_S: (f64, f64) = (30.0, 50.0);
pub const IRN_SPACING_RANGE_MM: (f64, f64) = (0.12, 0.20);
pub const IRN_INSET_RANGE_MM: (f64, f64) = (0.18, 0.25);
pub const IRN_FLOW_RANGE_NEAT_PCT: (f64, f64) = (8.0, 18.0);
pub const IRN_FLOW_RANGE_PETG_PCT: (f64, f64) = (10.0, 15.0);
pub const IRN_FLOW_RANGE_CF_EXEMPT_PCT: (f64, f64) = (10.0, 12.0);

fn line_spacing_mm(w: f64, h: f64) -> f64 {
    (w - h * (1.0 - std::f64::consts::FRAC_PI_4)).max(0.05)
}

pub fn is_fiber_material(material_id: &str) -> bool {
    let low = material_id.trim().to_ascii_lowercase();
    ["-cf", "_cf", "-gf", "_gf", "petg-cf", "pa-cf", "pla-cf"]
        .iter()
        .any(|tok| low.contains(tok))
}

fn is_textured_bed(bed_type: &str) -> bool {
    let low = bed_type.trim().to_ascii_lowercase();
    low.contains("textured") || low.contains("纹理")
}

pub fn cfg_val_str(val: Option<&Value>) -> String {
    match val {
        None => String::new(),
        Some(Value::Array(arr)) => arr
            .first()
            .map(|v| cfg_val_str(Some(v)))
            .unwrap_or_default(),
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

pub fn parse_cfg_float_val(val: Option<&Value>, default: f64) -> f64 {
    let s = cfg_val_str(val);
    parse_cfg_float_str(&s, default)
}

pub fn parse_cfg_float_str(raw: &str, default: f64) -> f64 {
    let s = raw.trim().trim_end_matches('%').trim();
    if s.is_empty() {
        return default;
    }
    match s.parse::<f64>() {
        Ok(v) if v.is_finite() => v,
        _ => default,
    }
}

pub fn parse_cfg_density_val(val: Option<&Value>, default: f64) -> f64 {
    let s = cfg_val_str(val);
    parse_cfg_density_str(&s, default)
}

pub fn parse_cfg_density_str(raw: &str, default: f64) -> f64 {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return default;
    }
    let is_pct = trimmed.ends_with('%');
    let num = trimmed.trim_end_matches('%').trim();
    let Ok(mut fv) = num.parse::<f64>() else {
        return default;
    };
    if !fv.is_finite() || fv <= 0.0 {
        return default;
    }
    if is_pct || fv > 1.0 {
        fv /= 100.0;
    }
    fv.clamp(1e-3, 1.0)
}

// ---------------------------------------------------------------------------
// TSP: Top Surface Pattern Decision Tree & Carrier Audit
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopSurfacePatternBudgetReport {
    pub region_class: String,
    pub recommended_pattern: String,
    pub allowed_patterns: Vec<String>,
    pub sub_top_surface_pattern: String,
    pub is_annulus: bool,
    pub c_out: f64,
    pub delta_r_out: f64,
    pub w_ring_mm: f64,
    pub w_ch_mm: f64,
    pub w_span_mm: f64,
    pub l_cell_mm: f64,
    pub eligible_area_ratio: f64,
    pub chi_zipper: f64,
    pub hoop_strength_gain_est: f64,
    pub zero_zipper_turn_voids: bool,
    pub t0_locked: bool,
    pub t0_lock_reasons: Vec<String>,
    pub rationale: String,
    pub provisional_pending_s7_physical: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopSurfacePatternCarrierAuditReport {
    pub passed: bool,
    pub failures: Vec<String>,
    pub warnings: Vec<String>,
    pub global_top_surface_pattern: String,
    pub process_top_surface_pattern: Option<String>,
    pub object_patterns_by_id: BTreeMap<i64, String>,
    pub object_names_by_id: BTreeMap<i64, String>,
    pub object_budgets_by_id: BTreeMap<i64, TopSurfacePatternBudgetReport>,
    pub lcr_top_surface_pattern_hits: Vec<String>,
    pub lcr_duplicate_object_ids: Vec<usize>,
    pub part_smuggling_hits: Vec<String>,
    pub ironing_active_scopes: Vec<String>,
    pub provisional_pending_s7_physical: bool,
}

/// Closed-form recommendation when a multi-wall axisymmetric annular shoulder (e.g., threaded
/// dial nut or collar) leaves a tiny crescent/ring sliver (`<= 3 * w_top`) between inner and outer
/// wall stacks due to wall-loop rounding or helical thread crest/root radius variation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnnulusWallClosureAdvice {
    pub shoulder_z_mm: f64,
    pub r_in_min_mm: f64,
    pub r_in_max_mm: f64,
    pub r_out_mm: f64,
    pub bore_radial_spread_mm: f64,
    pub w_wall_min_mm: f64,
    pub w_wall_max_mm: f64,
    pub current_wall_loops: usize,
    pub effective_inner_wall_width_mm: f64,
    pub effective_outer_wall_width_mm: f64,
    pub effective_layer_height_mm: f64,
    pub leftover_sliver_mm: f64,
    pub recommended_wall_loops: usize,
}

/// Detect whether `current_wall_loops` nearly closes a 360° hollow annular shoulder right below
/// `z_shoulder_mm`, leaving only a thin sliver/crescent (`0.05 < leftover_max <= 3 * w_top_mm`).
/// Slices the mesh just beneath the shoulder so eccentric/helical thread crests and roots are
/// measured accurately. Returns `None` when the shoulder is open/non-annular, has a genuinely wide
/// top surface, or is already fully closed by existing walls.
#[allow(clippy::too_many_arguments)]
pub fn solve_annulus_wall_closure_loops(
    verts: &[[f64; 3]],
    faces: &[[u32; 3]],
    z_shoulder_mm: f64,
    r_out_shoulder_mm: f64,
    current_wall_loops: usize,
    w_outer_wall_mm: f64,
    w_inner_wall_mm: f64,
    layer_height_mm: f64,
    w_top_mm: f64,
) -> Option<AnnulusWallClosureAdvice> {
    if current_wall_loops < 6
        || !z_shoulder_mm.is_finite()
        || !r_out_shoulder_mm.is_finite()
        || r_out_shoulder_mm <= 2.0
        || w_outer_wall_mm <= 0.05
        || w_inner_wall_mm <= 0.05
        || layer_height_mm <= 0.02
        || w_top_mm <= 0.05
    {
        return None;
    }

    let z_probe = z_shoulder_mm - 0.5 * layer_height_mm;
    let mut pts: Vec<[f64; 2]> = Vec::new();
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &[i0, i1, i2] in faces {
        let (Some(&p0), Some(&p1), Some(&p2)) = (
            verts.get(i0 as usize),
            verts.get(i1 as usize),
            verts.get(i2 as usize),
        ) else {
            continue;
        };
        let vs = [p0, p1, p2];
        for (a, b) in [(0, 1), (1, 2), (2, 0)] {
            let za = vs[a][2];
            let zb = vs[b][2];
            if (za <= z_probe && zb > z_probe) || (zb <= z_probe && za > z_probe) {
                let t = (z_probe - za) / (zb - za);
                let x = vs[a][0] + t * (vs[b][0] - vs[a][0]);
                let y = vs[a][1] + t * (vs[b][1] - vs[a][1]);
                if x.is_finite() && y.is_finite() {
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                    pts.push([x, y]);
                }
            }
        }
    }
    if pts.len() < 16 {
        return None;
    }
    // Use outer bounding-box center so a single-start thread helix does not bias the bore center.
    let cx = 0.5 * (min_x + max_x);
    let cy = 0.5 * (min_y + max_y);

    const N_SECTORS: usize = 24;
    let mut sec_r_in = [f64::INFINITY; N_SECTORS];
    let mut sec_seen = [false; N_SECTORS];
    for &[x, y] in &pts {
        let dx = x - cx;
        let dy = y - cy;
        let r = dx.hypot(dy);
        if !r.is_finite() || r <= 0.05 {
            continue;
        }
        let ang = dy.atan2(dx).rem_euclid(std::f64::consts::TAU);
        let idx = (((ang / std::f64::consts::TAU) * (N_SECTORS as f64)).floor() as usize)
            .min(N_SECTORS - 1);
        sec_seen[idx] = true;
        if r < sec_r_in[idx] {
            sec_r_in[idx] = r;
        }
    }
    let seen_cnt = sec_seen.iter().filter(|&&b| b).count();
    if seen_cnt < N_SECTORS - 2 {
        return None;
    }

    let mut r_in_min = f64::INFINITY;
    let mut r_in_max = 0.0_f64;
    for i in 0..N_SECTORS {
        if sec_seen[i] {
            r_in_min = r_in_min.min(sec_r_in[i]);
            r_in_max = r_in_max.max(sec_r_in[i]);
        }
    }
    if !r_in_min.is_finite()
        || r_in_min <= 0.5
        || r_in_max >= r_out_shoulder_mm - 0.5
        || (r_in_max - r_in_min) > 0.25 * r_out_shoulder_mm
    {
        return None;
    }

    let bore_spread = (r_in_max - r_in_min).max(0.0);
    let w_wall_max = r_out_shoulder_mm - r_in_min;
    let w_wall_min = r_out_shoulder_mm - r_in_max;
    let s_iw = line_spacing_mm(w_inner_wall_mm, layer_height_mm);
    if s_iw <= 0.05 {
        return None;
    }
    let t_cur = w_outer_wall_mm + ((current_wall_loops.saturating_sub(1)) as f64) * s_iw;
    let leftover_max = (w_wall_max - 2.0 * t_cur).max(0.0);
    let leftover_min = (w_wall_min - 2.0 * t_cur).max(0.0);

    if leftover_max <= 0.05
        || leftover_max > 3.0 * w_top_mm + 1e-9
        || leftover_min > 1.2 * w_top_mm + 1e-9
    {
        return None;
    }

    let half_span = 0.5 * w_wall_max;
    let n_exact = if half_span <= w_outer_wall_mm {
        1
    } else {
        (((half_span - w_outer_wall_mm) / s_iw).ceil() as usize).saturating_add(1)
    };
    let thread_margin = usize::from(bore_spread > 0.15);
    let n_rec = (n_exact + thread_margin)
        .max(current_wall_loops + 1)
        .min(current_wall_loops + 4);

    Some(AnnulusWallClosureAdvice {
        shoulder_z_mm: round_n(z_shoulder_mm, 2),
        r_in_min_mm: round_n(r_in_min, 3),
        r_in_max_mm: round_n(r_in_max, 3),
        r_out_mm: round_n(r_out_shoulder_mm, 3),
        bore_radial_spread_mm: round_n(bore_spread, 3),
        w_wall_min_mm: round_n(w_wall_min, 3),
        w_wall_max_mm: round_n(w_wall_max, 3),
        current_wall_loops,
        effective_inner_wall_width_mm: round_n(w_inner_wall_mm, 3),
        effective_outer_wall_width_mm: round_n(w_outer_wall_mm, 3),
        effective_layer_height_mm: round_n(layer_height_mm, 3),
        leftover_sliver_mm: round_n(leftover_max, 3),
        recommended_wall_loops: n_rec,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn solve_top_surface_pattern_budget(
    is_annulus: bool,
    outer_circularity: f64,
    radial_runout_delta_r: f64,
    outer_radius_mm: f64,
    inner_radius_mm: f64,
    eligible_area_ratio: f64,
    w_top_mm: f64,
    w_outer_wall_mm: f64,
    w_inner_wall_mm: f64,
    wall_loops: usize,
    layer_height_mm: f64,
    top_shell_thickness_mm: f64,
    infill_density: f64,
    infill_line_width_mm: f64,
    ironing_enabled: bool,
    ironing_type: &str,
    is_mechanical_datum_or_load_face: bool,
    inner_circularity: Option<f64>,
    inner_radial_runout_delta_r: Option<f64>,
    concentricity_eccentricity: f64,
    w_span_override_mm: Option<f64>,
    l_cell_override_mm: Option<f64>,
) -> Result<TopSurfacePatternBudgetReport, String> {
    let c_out = require_finite("outer_circularity", outer_circularity)?;
    if !(c_out > 0.0 && c_out <= 1.0 + 1e-6) {
        return Err(format!("outer_circularity={c_out} 越出 (0, 1]"));
    }
    let c_out = c_out.min(1.0);
    let delta_r = require_finite("radial_runout_delta_r", radial_runout_delta_r)?;
    let r_out = require_finite("outer_radius_mm", outer_radius_mm)?;
    let r_in = require_finite("inner_radius_mm", inner_radius_mm)?;
    if delta_r < 0.0 || r_out <= 0.0 || r_in < 0.0 {
        return Err("radial_runout / radius 参数非法".into());
    }
    if is_annulus {
        if r_in <= 0.0 || r_in >= r_out {
            return Err(format!(
                "is_annulus=True 要求 0 < inner_radius_mm ({r_in}) < outer_radius_mm ({r_out})"
            ));
        }
    } else if r_in > 0.0 {
        return Err(format!(
            "is_annulus=False 时 inner_radius_mm 必须为 0.0, 收到 {r_in}"
        ));
    }
    let elig_ratio = require_finite("eligible_area_ratio", eligible_area_ratio)?;
    if !(0.0..=1.0).contains(&elig_ratio) {
        return Err(format!("eligible_area_ratio={elig_ratio} 越出 [0, 1]"));
    }
    let w_top = require_finite("w_top_mm", w_top_mm)?;
    let w_ow = require_finite("w_outer_wall_mm", w_outer_wall_mm)?;
    let w_iw = require_finite("w_inner_wall_mm", w_inner_wall_mm)?;
    let lh = require_finite("layer_height_mm", layer_height_mm)?;
    let top_thick = require_finite("top_shell_thickness_mm", top_shell_thickness_mm)?;
    let rho = require_finite("infill_density", infill_density)?;
    let w_inf = require_finite("infill_line_width_mm", infill_line_width_mm)?;
    let e_conc = require_finite("concentricity_eccentricity", concentricity_eccentricity)?;
    if w_top <= 0.0 || w_ow <= 0.0 || w_iw <= 0.0 || lh <= 0.0 || w_inf <= 0.0 || wall_loops < 1 {
        return Err("线宽/层高/墙圈参数非法".into());
    }
    if top_thick < 0.0 || !(rho > 0.0 && rho <= 1.0) || e_conc < 0.0 {
        return Err("顶壳厚/填充率/偏心率参数非法".into());
    }

    let c_in = match inner_circularity {
        Some(v) => require_finite("inner_circularity", v)?.min(1.0),
        None => c_out,
    };
    let delta_r_in = match inner_radial_runout_delta_r {
        Some(v) => require_finite("inner_radial_runout_delta_r", v)?,
        None => delta_r,
    };

    let ir_norm = ironing_type.trim().to_ascii_lowercase();
    if !VALID_IRONING_TYPES.contains(&ir_norm.as_str()) {
        return Err(format!("ironing_type={ironing_type:?} 非合法枚举"));
    }

    let s_iw = line_spacing_mm(w_iw, lh);
    let t_shell_sub = w_ow + ((wall_loops - 1) as f64) * s_iw;
    let (w_ring, w_core, default_w_span) = if is_annulus {
        let wr = r_out - r_in;
        (
            wr,
            (wr - 2.0 * w_top).max(0.0),
            (wr - 2.0 * t_shell_sub).max(0.0),
        )
    } else {
        (
            0.0,
            2.0 * (r_out - w_top).max(0.0),
            2.0 * (r_out - t_shell_sub).max(0.0),
        )
    };

    let w_span = match w_span_override_mm {
        Some(v) => require_finite("w_span_override_mm", v)?,
        None => default_w_span,
    };
    let l_cell = match l_cell_override_mm {
        Some(v) => require_finite("l_cell_override_mm", v)?,
        None => w_inf / rho,
    };

    // Node T0
    let mut t0_reasons = Vec::new();
    if ironing_enabled || ir_norm != "no ironing" {
        t0_reasons.push(format!(
            "T0-IRONING: 熨烫已开启 (ironing_enabled={ironing_enabled}, ironing_type={ir_norm:?}), 强锁 monotonic"
        ));
    }
    if is_mechanical_datum_or_load_face {
        t0_reasons.push("T0-DATUM: 机械配合基准面/承力平面, 强锁 monotonic".into());
    }

    let is_sparse = rho < 1.0 - 1e-9;
    let wide_sparse_core = is_sparse && (w_span > 2.0 * l_cell + 1e-9);
    if is_annulus {
        if wide_sparse_core {
            t0_reasons.push(format!(
                "T0-SPARSE-ANNULUS: 宽环跨稀疏芯 (w_span={w_span:.2} mm > 2*l_cell={:.2} mm, infill_density={rho:.2} < 1.0), 强锁 monotonic 保双向板弯刚度",
                2.0 * l_cell
            ));
        }
        if elig_ratio < TSP_MIN_ELIGIBLE_AREA_RATIO - 1e-9 {
            t0_reasons.push(format!(
                "T0-AREA-RATIO: 合格窄圆环面积占比 {elig_ratio:.4} < {TSP_MIN_ELIGIBLE_AREA_RATIO:.2}, 禁止零星圆环带偏整件图案"
            ));
        }
    } else {
        if is_sparse
            && top_thick < TSP_MIN_SOLID_DISC_TOP_SHELL_MM - 1e-9
            && (w_span > 2.0 * w_top + 1e-9 || wide_sparse_core)
        {
            t0_reasons.push(format!(
                "T0-THIN-DISC-SHELL: 薄顶壳圆盘跨稀疏芯 (top_shell={top_thick:.2} mm < 1.0 mm, w_span={w_span:.2} mm, infill_density={rho:.2}), 强锁 monotonic"
            ));
        } else if wide_sparse_core
            && (w_span_override_mm.is_some() || r_out > TSP_MAX_SPARSE_DISC_RADIUS_MM + 1e-9)
        {
            t0_reasons.push(format!(
                "T0-LARGE-SPARSE-DISC: 大跨度稀疏芯圆盘 (R_out={r_out:.2} mm, w_span={w_span:.2} mm > 2*l_cell={:.2} mm, infill_density={rho:.2}), 强锁 monotonic",
                2.0 * l_cell
            ));
        }
        if elig_ratio < TSP_MIN_ELIGIBLE_AREA_RATIO - 1e-9 {
            t0_reasons.push(format!(
                "T0-AREA-RATIO: 合格圆盘面积占比 {elig_ratio:.4} < {TSP_MIN_ELIGIBLE_AREA_RATIO:.2}, 强锁 monotonic"
            ));
        }
    }

    if !t0_reasons.is_empty() {
        let rat = format!("T0 硬功能拦截触发: {}", t0_reasons.join("; "));
        return Ok(TopSurfacePatternBudgetReport {
            region_class: REGION_CLASS_M1.into(),
            recommended_pattern: BASELINE_TOP_SURFACE_PATTERN.into(),
            allowed_patterns: vec![BASELINE_TOP_SURFACE_PATTERN.into()],
            sub_top_surface_pattern: BASELINE_TOP_SURFACE_PATTERN.into(),
            is_annulus,
            c_out: round_n(c_out, 4),
            delta_r_out: round_n(delta_r, 4),
            w_ring_mm: round_n(w_ring, 4),
            w_ch_mm: round_n(w_core, 4),
            w_span_mm: round_n(w_span, 4),
            l_cell_mm: round_n(l_cell, 4),
            eligible_area_ratio: round_n(elig_ratio, 4),
            chi_zipper: 0.0,
            hoop_strength_gain_est: 1.0,
            zero_zipper_turn_voids: false,
            t0_locked: true,
            t0_lock_reasons: t0_reasons,
            rationale: rat,
            provisional_pending_s7_physical: true,
        });
    }

    let outer_circle_ok =
        c_out >= TSP_MIN_CIRCULARITY - 1e-9 && delta_r <= TSP_MAX_RADIAL_RUNOUT_DELTA_R + 1e-9;
    let inner_circle_ok = c_in >= TSP_MIN_CIRCULARITY - 1e-9
        && delta_r_in <= TSP_MAX_RADIAL_RUNOUT_DELTA_R + 1e-9
        && e_conc <= TSP_MAX_CONCENTRICITY_ECCENTRICITY + 1e-9;

    let wall_consumed_slit =
        !wide_sparse_core && w_span <= TSP_WALL_CONSUMED_SLIT_FACTOR * w_top + 1e-9;
    if is_annulus
        && outer_circle_ok
        && inner_circle_ok
        && (w_core <= TSP_MAX_NARROW_RING_CORE_WIDTH_FACTOR * w_top + 1e-9 || wall_consumed_slit)
        && elig_ratio >= TSP_MIN_ELIGIBLE_AREA_RATIO - 1e-9
    {
        let chi_zip = if w_core > 1e-6 {
            round_n(w_top / w_core, 4)
        } else {
            0.0
        };
        let hoop_gain = round_n(1.0 / TSP_HOOP_SIDE_WELD_EFFICIENCY, 4);
        let rat = if w_core <= TSP_MAX_NARROW_RING_CORE_WIDTH_FACTOR * w_top + 1e-9 {
            format!(
                "R1 窄同心圆环 (C_out={c_out:.4}, delta_R={delta_r:.4}, w_core={w_core:.2} mm): 推荐 concentric"
            )
        } else {
            format!(
                "R1 墙圈收窄圆环 (C_out={c_out:.4}, delta_R={delta_r:.4}, w_ring={w_ring:.2} mm, wall_loops={wall_loops}, w_span={w_span:.2} mm <= {:.2} mm): 推荐 concentric 消除斜线锯齿",
                TSP_WALL_CONSUMED_SLIT_FACTOR * w_top
            )
        };
        return Ok(TopSurfacePatternBudgetReport {
            region_class: REGION_CLASS_R1.into(),
            recommended_pattern: "concentric".into(),
            allowed_patterns: vec![BASELINE_TOP_SURFACE_PATTERN.into(), "concentric".into()],
            sub_top_surface_pattern: BASELINE_TOP_SURFACE_PATTERN.into(),
            is_annulus: true,
            c_out: round_n(c_out, 4),
            delta_r_out: round_n(delta_r, 4),
            w_ring_mm: round_n(w_ring, 4),
            w_ch_mm: round_n(w_core, 4),
            w_span_mm: round_n(w_span, 4),
            l_cell_mm: round_n(l_cell, 4),
            eligible_area_ratio: round_n(elig_ratio, 4),
            chi_zipper: chi_zip,
            hoop_strength_gain_est: hoop_gain,
            zero_zipper_turn_voids: true,
            t0_locked: false,
            t0_lock_reasons: Vec::new(),
            rationale: rat,
            provisional_pending_s7_physical: true,
        });
    }

    if !is_annulus && outer_circle_ok && top_thick >= TSP_MIN_SOLID_DISC_TOP_SHELL_MM - 1e-9 {
        return Ok(TopSurfacePatternBudgetReport {
            region_class: REGION_CLASS_D1.into(),
            recommended_pattern: "archimedeanchords".into(),
            allowed_patterns: vec![
                BASELINE_TOP_SURFACE_PATTERN.into(),
                "archimedeanchords".into(),
            ],
            sub_top_surface_pattern: BASELINE_TOP_SURFACE_PATTERN.into(),
            is_annulus: false,
            c_out: round_n(c_out, 4),
            delta_r_out: round_n(delta_r, 4),
            w_ring_mm: 0.0,
            w_ch_mm: round_n(w_core, 4),
            w_span_mm: round_n(w_span, 4),
            l_cell_mm: round_n(l_cell, 4),
            eligible_area_ratio: round_n(elig_ratio, 4),
            chi_zipper: 0.0,
            hoop_strength_gain_est: 1.0,
            zero_zipper_turn_voids: false,
            t0_locked: false,
            t0_lock_reasons: Vec::new(),
            rationale: format!(
                "D1 实心厚顶圆盘 (C_out={c_out:.4}, delta_R={delta_r:.4}, top_shell={top_thick:.2} mm): 允许 archimedeanchords"
            ),
            provisional_pending_s7_physical: true,
        });
    }

    Ok(TopSurfacePatternBudgetReport {
        region_class: REGION_CLASS_M1.into(),
        recommended_pattern: BASELINE_TOP_SURFACE_PATTERN.into(),
        allowed_patterns: vec![BASELINE_TOP_SURFACE_PATTERN.into()],
        sub_top_surface_pattern: BASELINE_TOP_SURFACE_PATTERN.into(),
        is_annulus,
        c_out: round_n(c_out, 4),
        delta_r_out: round_n(delta_r, 4),
        w_ring_mm: round_n(w_ring, 4),
        w_ch_mm: round_n(w_core, 4),
        w_span_mm: round_n(w_span, 4),
        l_cell_mm: round_n(l_cell, 4),
        eligible_area_ratio: round_n(elig_ratio, 4),
        chi_zipper: 0.0,
        hoop_strength_gain_est: 1.0,
        zero_zipper_turn_voids: false,
        t0_locked: false,
        t0_lock_reasons: Vec::new(),
        rationale: "M1 锁定 monotonic".into(),
        provisional_pending_s7_physical: true,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn solve_top_surface_pattern_for_mesh(
    verts: &[[f64; 3]],
    faces: &[[u32; 3]],
    z_tol_mm: f64,
    w_top_mm: f64,
    min_region_area_mm2: f64,
    w_outer_wall_mm: f64,
    w_inner_wall_mm: f64,
    wall_loops: usize,
    layer_height_mm: f64,
    top_shell_thickness_mm: f64,
    infill_density: f64,
    infill_line_width_mm: f64,
    ironing_enabled: bool,
) -> Result<TopSurfacePatternBudgetReport, String> {
    let topo =
        analyze_top_surface_regions_core(verts, faces, z_tol_mm, w_top_mm, min_region_area_mm2)?;
    let Some(pr) = topo.regions.first() else {
        return Ok(TopSurfacePatternBudgetReport {
            region_class: REGION_CLASS_M1.into(),
            recommended_pattern: BASELINE_TOP_SURFACE_PATTERN.into(),
            allowed_patterns: vec![BASELINE_TOP_SURFACE_PATTERN.into()],
            sub_top_surface_pattern: BASELINE_TOP_SURFACE_PATTERN.into(),
            is_annulus: false,
            c_out: 0.0,
            delta_r_out: 1.0,
            w_ring_mm: 0.0,
            w_ch_mm: 0.0,
            w_span_mm: 0.0,
            l_cell_mm: round_n(infill_line_width_mm / infill_density, 4),
            eligible_area_ratio: 0.0,
            chi_zipper: 0.0,
            hoop_strength_gain_est: 1.0,
            zero_zipper_turn_voids: false,
            t0_locked: false,
            t0_lock_reasons: Vec::new(),
            rationale: "M1 锁定 monotonic: 未检出有效朝上水平顶面平台".into(),
            provisional_pending_s7_physical: true,
        });
    };

    // Compute effective shell thickness so axisymmetric annuli whose remaining channel after
    // `wall_loops` collapses to a narrow slit (`w_span <= 2.5 * w_top_mm`) count as narrow rings
    // rather than falsely failing `w_core <= 8 * w_top_mm` by a fraction of a millimeter.
    let s_iw_eff = line_spacing_mm(w_inner_wall_mm, layer_height_mm);
    let t_shell_sub_eff = w_outer_wall_mm + ((wall_loops.saturating_sub(1)) as f64) * s_iw_eff;
    let total_top_area_eff: f64 = topo.regions.iter().map(|r| r.area_mm2).sum();
    let is_wall_consumed_or_narrow_ring = |r: &crate::geometry::mesh_topology::TopSurfaceRegion| {
        r.is_eligible_narrow_ring
            || (r.is_annulus
                && (r.annulus_width_mm - 2.0 * t_shell_sub_eff).max(0.0)
                    <= TSP_WALL_CONSUMED_SLIT_FACTOR * w_top_mm + 1e-9)
    };
    let eff_narrow_ring_ratio = if total_top_area_eff > 1e-9 {
        let elig_area: f64 = topo
            .regions
            .iter()
            .filter(|r| is_wall_consumed_or_narrow_ring(r))
            .map(|r| r.area_mm2)
            .sum();
        (elig_area / total_top_area_eff).clamp(0.0, 1.0)
    } else {
        topo.eligible_narrow_ring_area_ratio
    };

    // R1+D1 composite axisymmetric cup/tailcap
    let r1_regions: Vec<_> = topo
        .regions
        .iter()
        .filter(|r| is_wall_consumed_or_narrow_ring(r))
        .collect();
    let d1_regions: Vec<_> = topo.regions.iter().filter(|r| r.is_solid_disc).collect();
    let combined_ratio = (eff_narrow_ring_ratio + topo.solid_disc_area_ratio).min(1.0);
    if !r1_regions.is_empty()
        && !d1_regions.is_empty()
        && combined_ratio >= TSP_MIN_ELIGIBLE_AREA_RATIO - 1e-9
    {
        let rep_r1 = r1_regions
            .iter()
            .max_by(|a, b| a.area_mm2.total_cmp(&b.area_mm2))
            .unwrap();
        let max_d1_r = d1_regions
            .iter()
            .map(|r| r.outer_radius_mm)
            .fold(0.0_f64, f64::max);
        let r1_budget = solve_top_surface_pattern_budget(
            true,
            rep_r1.outer_circularity,
            rep_r1.radial_runout_delta_r,
            rep_r1.outer_radius_mm,
            rep_r1.inner_radius_mm,
            combined_ratio,
            w_top_mm,
            w_outer_wall_mm,
            w_inner_wall_mm,
            wall_loops,
            layer_height_mm,
            top_shell_thickness_mm,
            infill_density,
            infill_line_width_mm,
            ironing_enabled,
            "no ironing",
            false,
            Some(rep_r1.inner_circularity),
            Some(rep_r1.inner_radial_runout_delta_r),
            rep_r1.concentricity_eccentricity,
            None,
            None,
        )?;
        let is_sparse_core = infill_density < 1.0 - 1e-9;
        let d1_backing_ok = top_shell_thickness_mm >= TSP_MIN_SOLID_DISC_TOP_SHELL_MM - 1e-9
            && (!is_sparse_core || max_d1_r <= TSP_MAX_COMPOSITE_DISC_RADIUS_MM + 1e-9);
        if r1_budget.region_class == REGION_CLASS_R1 && d1_backing_ok {
            return Ok(TopSurfacePatternBudgetReport {
                region_class: REGION_CLASS_R1_D1.into(),
                recommended_pattern: "concentric".into(),
                allowed_patterns: vec![
                    BASELINE_TOP_SURFACE_PATTERN.into(),
                    "concentric".into(),
                    "archimedeanchords".into(),
                ],
                sub_top_surface_pattern: BASELINE_TOP_SURFACE_PATTERN.into(),
                is_annulus: true,
                c_out: r1_budget.c_out,
                delta_r_out: r1_budget.delta_r_out,
                w_ring_mm: r1_budget.w_ring_mm,
                w_ch_mm: r1_budget.w_ch_mm,
                w_span_mm: r1_budget.w_span_mm,
                l_cell_mm: r1_budget.l_cell_mm,
                eligible_area_ratio: round_n(combined_ratio, 4),
                chi_zipper: r1_budget.chi_zipper,
                hoop_strength_gain_est: r1_budget.hoop_strength_gain_est,
                zero_zipper_turn_voids: true,
                t0_locked: false,
                t0_lock_reasons: Vec::new(),
                rationale: format!(
                    "R1+D1 复合轴对称件 (combined={combined_ratio:.3} >= 0.70, max_D1_R={max_d1_r:.2} mm): 推荐 concentric"
                ),
                provisional_pending_s7_physical: true,
            });
        }
    }

    // Split C-collar / slotted narrow curved ring (e.g., pinch C-collar with 12-o'clock split slot)
    let split_ring_regions: Vec<_> = topo
        .regions
        .iter()
        .filter(|r| r.is_eligible_split_ring)
        .collect();
    let split_combined_ratio =
        (topo.eligible_narrow_ring_area_ratio + topo.eligible_split_ring_area_ratio).min(1.0);
    if !split_ring_regions.is_empty()
        && !ironing_enabled
        && split_combined_ratio >= TSP_MIN_ELIGIBLE_AREA_RATIO - 1e-9
    {
        let rep_sr = split_ring_regions
            .iter()
            .max_by(|a, b| a.area_mm2.total_cmp(&b.area_mm2))
            .unwrap();
        let s_iw = line_spacing_mm(w_inner_wall_mm, layer_height_mm);
        let t_shell_sub = w_outer_wall_mm + ((wall_loops.saturating_sub(1)) as f64) * s_iw;
        let w_ring = rep_sr.annulus_width_mm;
        let w_core = rep_sr.w_core_mm;
        let w_span = (w_ring - 2.0 * t_shell_sub).max(0.0);
        let l_cell = infill_line_width_mm / infill_density.max(1e-3);
        let is_sparse = infill_density < 1.0 - 1e-9;
        let wide_sparse_core = is_sparse && (w_span > 2.0 * l_cell + 1e-9);
        if !wide_sparse_core {
            let chi_zip = if w_core > 1e-6 {
                round_n(w_top_mm / w_core, 4)
            } else {
                0.0
            };
            return Ok(TopSurfacePatternBudgetReport {
                region_class: REGION_CLASS_R1_SPLIT.into(),
                recommended_pattern: "concentric".into(),
                allowed_patterns: vec![BASELINE_TOP_SURFACE_PATTERN.into(), "concentric".into()],
                sub_top_surface_pattern: BASELINE_TOP_SURFACE_PATTERN.into(),
                is_annulus: true,
                c_out: rep_sr.outer_circularity,
                delta_r_out: rep_sr.radial_runout_delta_r,
                w_ring_mm: round_n(w_ring, 4),
                w_ch_mm: round_n(w_core, 4),
                w_span_mm: round_n(w_span, 4),
                l_cell_mm: round_n(l_cell, 4),
                eligible_area_ratio: round_n(split_combined_ratio, 4),
                chi_zipper: chi_zip,
                hoop_strength_gain_est: round_n(1.0 / TSP_HOOP_SIDE_WELD_EFFICIENCY, 4),
                zero_zipper_turn_voids: true,
                t0_locked: false,
                t0_lock_reasons: Vec::new(),
                rationale: format!(
                    "R1_SPLIT 开口窄弧环/抱箍顶面 (w_strip={w_ring:.2} mm, curved={:.2}, fill={:.2}, ratio={split_combined_ratio:.3}): 推荐 concentric + 禁用单墙顶面",
                    rep_sr.curved_perimeter_ratio, rep_sr.bbox_fill_ratio
                ),
                provisional_pending_s7_physical: true,
            });
        }
    }

    let elig_ratio = if pr.is_annulus {
        eff_narrow_ring_ratio
    } else if pr.is_solid_disc {
        topo.solid_disc_area_ratio
    } else {
        eff_narrow_ring_ratio
    };

    solve_top_surface_pattern_budget(
        pr.is_annulus,
        pr.outer_circularity,
        pr.radial_runout_delta_r,
        pr.outer_radius_mm,
        if pr.is_annulus {
            pr.inner_radius_mm
        } else {
            0.0
        },
        elig_ratio,
        w_top_mm,
        w_outer_wall_mm,
        w_inner_wall_mm,
        wall_loops,
        layer_height_mm,
        top_shell_thickness_mm,
        infill_density,
        infill_line_width_mm,
        ironing_enabled,
        "no ironing",
        false,
        if pr.is_annulus {
            Some(pr.inner_circularity)
        } else {
            None
        },
        if pr.is_annulus {
            Some(pr.inner_radial_runout_delta_r)
        } else {
            None
        },
        if pr.is_annulus {
            pr.concentricity_eccentricity
        } else {
            0.0
        },
        None,
        None,
    )
}

pub fn audit_top_surface_pattern_carriers(
    ctx: &ThreeMFArchiveContext,
    allow_armor_matte_hilbert: bool,
    z_tol_mm: f64,
    min_region_area_mm2: f64,
) -> TopSurfacePatternCarrierAuditReport {
    audit_top_surface_pattern_carriers_with_opts(
        ctx,
        allow_armor_matte_hilbert,
        z_tol_mm,
        min_region_area_mm2,
        false,
    )
}

pub fn audit_top_surface_pattern_carriers_with_opts(
    ctx: &ThreeMFArchiveContext,
    allow_armor_matte_hilbert: bool,
    z_tol_mm: f64,
    min_region_area_mm2: f64,
    require_concentric_on_narrow_ring: bool,
) -> TopSurfacePatternCarrierAuditReport {
    let mut failures = Vec::new();
    let mut warnings = Vec::new();
    let mut object_patterns_by_id = BTreeMap::new();
    let mut object_names_by_id = BTreeMap::new();
    let mut lcr_hits = Vec::new();
    let mut part_hits = Vec::new();
    let mut ironing_scopes = BTreeSet::new();
    let mut ironing_global_active = false;
    let mut ironing_active_obj_ids = BTreeSet::new();

    for pe in &ctx.snap_parse_errors {
        failures.push(format!("TSP-RT-02b: {pe}"));
    }

    let global_pat = cfg_val_str(ctx.project_settings.get("top_surface_pattern"));
    if FORBIDDEN_BASELINE_PATTERNS.contains(&global_pat.as_str()) {
        failures.push(format!(
            "TSP-01: project_settings.config top_surface_pattern={global_pat:?} 严禁冒充基线 'monotonic'"
        ));
    } else if global_pat != BASELINE_TOP_SURFACE_PATTERN {
        failures.push(format!(
            "TSP-01: project_settings.config top_surface_pattern={global_pat:?} != 'monotonic' (全局基线必须锁定 monotonic, 非矩形窄环/圆盘仅允许对象级按资格路由)"
        ));
    }
    let ps_iron = cfg_val_str(ctx.project_settings.get("ironing_type")).to_ascii_lowercase();
    if !ps_iron.is_empty() && ps_iron != "no ironing" {
        ironing_global_active = true;
        ironing_scopes.insert(format!("project_settings:{ps_iron}"));
    }

    let mut proc_pat: Option<String> = None;
    if let Some(ref proc_cfg) = ctx.process_settings {
        if !proc_cfg.contains_key("top_surface_pattern") {
            failures.push(
                "TSP-RT-02b: Metadata/process_settings_1.config 缺失 top_surface_pattern 键 (双载体删键脱节)".into(),
            );
        } else {
            let pp = cfg_val_str(proc_cfg.get("top_surface_pattern"));
            if FORBIDDEN_BASELINE_PATTERNS.contains(&pp.as_str()) {
                failures.push(format!(
                    "TSP-RT-02b: process_settings_1.config top_surface_pattern={pp:?} 严禁冒充基线 'monotonic'"
                ));
            } else if pp != BASELINE_TOP_SURFACE_PATTERN {
                failures.push(format!(
                    "TSP-RT-02b: process_settings_1.config top_surface_pattern={pp:?} != 'monotonic'"
                ));
            } else if !global_pat.is_empty() && pp != global_pat {
                failures.push(format!(
                    "TSP-RT-02b: process_settings_1.config ({pp:?}) 与 project_settings.config ({global_pat:?}) 双载体脱节"
                ));
            }
            proc_pat = Some(pp);
        }
        let pi = cfg_val_str(proc_cfg.get("ironing_type")).to_ascii_lowercase();
        if !pi.is_empty() && pi != "no ironing" {
            ironing_global_active = true;
            ironing_scopes.insert(format!("process_settings_1:{pi}"));
        }
    }

    for &dup_id in &ctx.model_settings.duplicate_object_ids {
        failures.push(format!(
            "TSP-RT-04b: model_settings.config 含重复 <object id={dup_id}> 节点"
        ));
    }

    for (&oid, obj) in &ctx.model_settings.objects {
        object_names_by_id.insert(oid, obj.name.clone());
        if let Some(tp) = obj.own_meta.get("top_surface_pattern") {
            object_patterns_by_id.insert(oid, tp.trim().to_string());
        }
        if let Some(oi) = obj.own_meta.get("ironing_type") {
            let oil = oi.trim().to_ascii_lowercase();
            if !oil.is_empty() && oil != "no ironing" {
                ironing_active_obj_ids.insert(oid);
                ironing_scopes.insert(format!("object:{oid}:{oil}"));
            }
        }
        for part in &obj.parts {
            if let Some(ptp) = part.meta.get("top_surface_pattern") {
                let hit = format!("object:{oid}/part:{}={}", part.part_id, ptp.trim());
                part_hits.push(hit.clone());
                failures.push(format!(
                    "TSP-RT-02b: 严禁在 <part> 级走私 top_surface_pattern ({hit})"
                ));
            }
            if let Some(pi) = part.meta.get("ironing_type") {
                let pil = pi.trim().to_ascii_lowercase();
                if !pil.is_empty() && pil != "no ironing" {
                    ironing_active_obj_ids.insert(oid);
                    ironing_scopes.insert(format!("object:{oid}/part:{}:{pil}", part.part_id));
                }
            }
        }
    }

    // LCR checks
    let lcr_dup_ids = ctx.lcr_duplicate_object_ids.clone();
    if !lcr_dup_ids.is_empty() {
        failures.push(format!(
            "TSP-RT-04a: layer_config_ranges.xml 含重复 <object id> {lcr_dup_ids:?} (致 Bambu Studio CLI SIGSEGV rc=-11, Stage-1 静态强制拦截)"
        ));
    }
    for (&lcr_idx, ranges) in &ctx.layer_config_ranges {
        for rng in ranges {
            if let Some(oval) = rng.options.get("top_surface_pattern") {
                let hit = format!("object:{lcr_idx}[{},{}]={oval}", rng.min_z, rng.max_z);
                lcr_hits.push(hit.clone());
                failures.push(format!(
                    "TSP-RT-02a: 严禁在 layer_config_ranges.xml 写入 top_surface_pattern ({hit}; Bambu Studio 02.09 静默忽略高度范围顶面图案)"
                ));
            }
            if let Some(oval) = rng.options.get("ironing_type") {
                let ol = oval.trim().to_ascii_lowercase();
                if !ol.is_empty() && ol != "no ironing" {
                    if let Some(&real_oid) = ctx.model_settings.ms_idx_to_oid.get(&lcr_idx) {
                        ironing_active_obj_ids.insert(real_oid);
                        ironing_scopes.insert(format!("lcr:idx_{lcr_idx}->object_{real_oid}:{ol}"));
                    } else {
                        ironing_active_obj_ids.insert(lcr_idx as i64);
                        ironing_scopes.insert(format!("lcr:object_{lcr_idx}:{ol}"));
                    }
                }
            }
        }
    }

    // Exhaustively evaluate top-surface topology budgets for EVERY object in the 3MF across all plates
    // (never skip objects that omitted an explicit top_surface_pattern override).
    let mut resolved_budgets = BTreeMap::new();
    let mut eval_obj_ids: Vec<i64> = ctx.object_world_meshes.keys().copied().collect();
    for &oid in object_patterns_by_id.keys() {
        if !eval_obj_ids.contains(&oid) {
            eval_obj_ids.push(oid);
        }
    }
    eval_obj_ids.sort_unstable();

    let base_w_top = parse_cfg_float_val(ctx.project_settings.get("top_surface_line_width"), 0.45);
    let base_w_ow = parse_cfg_float_val(ctx.project_settings.get("outer_wall_line_width"), 0.45);
    let base_w_iw = parse_cfg_float_val(ctx.project_settings.get("inner_wall_line_width"), 0.50);
    let base_walls = parse_cfg_float_val(ctx.project_settings.get("wall_loops"), 3.0)
        .round()
        .max(1.0) as usize;
    let base_lh = parse_cfg_float_val(ctx.project_settings.get("layer_height"), 0.20);
    let base_tl = parse_cfg_float_val(ctx.project_settings.get("top_shell_layers"), 5.0)
        .round()
        .max(0.0) as usize;
    let base_tt = parse_cfg_float_val(ctx.project_settings.get("top_shell_thickness"), 0.0);
    let base_rho = parse_cfg_density_val(ctx.project_settings.get("sparse_infill_density"), 0.20);
    let base_w_inf =
        parse_cfg_float_val(ctx.project_settings.get("sparse_infill_line_width"), 0.45);

    if !eval_obj_ids.is_empty() {
        let computed: Vec<(i64, TopSurfacePatternBudgetReport)> = eval_obj_ids
            .par_iter()
            .filter_map(|&oid| {
                let mesh = ctx.object_world_meshes.get(&oid)?;
                let ometa = ctx.model_settings.objects.get(&oid).map(|o| &o.own_meta);
                let get_f = |k: &str, d: f64| {
                    ometa
                        .and_then(|m| m.get(k))
                        .map(|s| parse_cfg_float_str(s, d))
                        .unwrap_or(d)
                };
                let w_top = get_f("top_surface_line_width", base_w_top);
                let w_ow = get_f("outer_wall_line_width", base_w_ow);
                let w_iw = get_f("inner_wall_line_width", base_w_iw);
                let n_wall = get_f("wall_loops", base_walls as f64).round().max(1.0) as usize;
                let lh = get_f("layer_height", base_lh);
                let rho = ometa
                    .and_then(|m| m.get("sparse_infill_density"))
                    .map(|s| parse_cfg_density_str(s, base_rho))
                    .unwrap_or(base_rho);
                let w_inf = get_f("sparse_infill_line_width", base_w_inf);

                let has_o_tl = ometa.is_some_and(|m| m.contains_key("top_shell_layers"));
                let has_o_tt = ometa.is_some_and(|m| m.contains_key("top_shell_thickness"));
                let o_layers = get_f("top_shell_layers", base_tl as f64).round().max(0.0) as usize;
                let eff_top_thick = if has_o_tl && !has_o_tt {
                    (o_layers as f64) * lh
                } else {
                    let o_thick = get_f("top_shell_thickness", base_tt);
                    if o_layers == 0 {
                        0.0
                    } else {
                        ((o_layers as f64) * lh).max(o_thick)
                    }
                };
                let eff_iron = ironing_global_active || ironing_active_obj_ids.contains(&oid);
                solve_top_surface_pattern_for_mesh(
                    &mesh.verts,
                    &mesh.tris,
                    z_tol_mm,
                    w_top,
                    min_region_area_mm2,
                    w_ow,
                    w_iw,
                    n_wall,
                    lh,
                    eff_top_thick,
                    rho,
                    w_inf,
                    eff_iron,
                )
                .ok()
                .map(|b| (oid, b))
            })
            .collect();
        for (oid, b) in computed {
            resolved_budgets.insert(oid, b);
        }
    }

    let scopes_vec: Vec<String> = ironing_scopes.into_iter().collect();
    for (&oid, tp) in &object_patterns_by_id {
        let oname = object_names_by_id
            .get(&oid)
            .cloned()
            .unwrap_or_else(|| format!("object_{oid}"));
        if FORBIDDEN_BASELINE_PATTERNS.contains(&tp.as_str()) {
            failures.push(format!(
                "TSP-01: object_id={oid} ({oname:?}) top_surface_pattern={tp:?} 严禁冒充基线 'monotonic'"
            ));
            continue;
        }
        if !VALID_SURFACE_PATTERNS.contains(&tp.as_str()) {
            failures.push(format!(
                "TSP-01: object_id={oid} ({oname:?}) top_surface_pattern={tp:?} 非合法枚举"
            ));
            continue;
        }
        if tp == BASELINE_TOP_SURFACE_PATTERN {
            continue;
        }
        if ironing_global_active || ironing_active_obj_ids.contains(&oid) {
            failures.push(format!(
                "TSP-RT-03b: object_id={oid} ({oname:?}) 在熨烫开启作用域 ({scopes_vec:?}) 下严禁使用 top_surface_pattern={tp:?}, T0 强制锁定 'monotonic'"
            ));
            continue;
        }
        let is_armor_hilbert = allow_armor_matte_hilbert
            && tp == "hilbertcurve"
            && ctx
                .model_settings
                .objects
                .get(&oid)
                .and_then(|o| o.own_meta.get("fuzzy_skin"))
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("contour"));
        if is_armor_hilbert {
            continue;
        }

        let Some(budget) = resolved_budgets.get(&oid) else {
            failures.push(format!(
                "TSP-RT-04b: object_id={oid} ({oname:?}) 缺少按 object_id 索引的网格拓扑预算, fail-closed 拒绝非 monotonic 图案 {tp:?}"
            ));
            continue;
        };
        if !budget.allowed_patterns.iter().any(|p| p == tp) {
            failures.push(format!(
                "TSP-01: object_id={oid} ({oname:?}) top_surface_pattern={tp:?} 未获拓扑资格放行 (region_class={}, allowed={:?}, C_out={:.4}, delta_R={:.4}, w_ch={:.2} mm, eligible_ratio={:.4}, reason={})",
                budget.region_class,
                budget.allowed_patterns,
                budget.c_out,
                budget.delta_r_out,
                budget.w_ch_mm,
                budget.eligible_area_ratio,
                budget.rationale
            ));
        }
    }

    if require_concentric_on_narrow_ring {
        let global_tow = cfg_val_str(ctx.project_settings.get("top_one_wall_type"));
        let global_one_wall_first =
            cfg_val_str(ctx.project_settings.get("only_one_wall_first_layer"));
        for (&oid, budget) in &resolved_budgets {
            if budget.recommended_pattern != "concentric" || budget.t0_locked {
                continue;
            }
            let oname = object_names_by_id
                .get(&oid)
                .cloned()
                .unwrap_or_else(|| format!("object_{oid}"));
            let plate_id = ctx
                .model_settings
                .object_to_plate
                .get(&oid)
                .copied()
                .unwrap_or(0);
            let ometa = ctx.model_settings.objects.get(&oid).map(|o| &o.own_meta);
            let effective_pat = object_patterns_by_id
                .get(&oid)
                .map(String::as_str)
                .unwrap_or(global_pat.as_str());
            let is_armor_hilbert = allow_armor_matte_hilbert
                && effective_pat == "hilbertcurve"
                && ometa
                    .and_then(|m| m.get("fuzzy_skin"))
                    .is_some_and(|s| s.trim().eq_ignore_ascii_case("contour"));
            if is_armor_hilbert {
                continue;
            }
            if effective_pat != "concentric" {
                failures.push(format!(
                    "TSP-03: plate={plate_id} object_id={oid} ({oname:?}) 顶面为窄圆环/开口C环 (region_class={}, W_ring={:.2} mm), 但顶面图案仍为 {effective_pat:?} (窄弧面直线折返易产生锯齿与微缝, 请在对象级设置 top_surface_pattern='concentric')",
                    budget.region_class, budget.w_ring_mm
                ));
            }
            // TSP-04: Top/bottom wall-loop parity on multi-wall solid rings / split C-collars
            let n_wall = ometa
                .and_then(|m| m.get("wall_loops"))
                .map(|s| parse_cfg_float_str(s, base_walls as f64).round().max(1.0) as usize)
                .unwrap_or(base_walls);
            let w_iw = ometa
                .and_then(|m| m.get("inner_wall_line_width"))
                .map(|s| parse_cfg_float_str(s, base_w_iw))
                .unwrap_or(base_w_iw);
            let eff_one_wall_first = ometa
                .and_then(|m| m.get("only_one_wall_first_layer"))
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|| global_one_wall_first.clone());
            let eff_tow = ometa
                .and_then(|m| m.get("top_one_wall_type"))
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|| global_tow.clone());
            let bottom_full_walls = eff_one_wall_first == "0" || eff_one_wall_first.is_empty();
            let walls_fill_ring =
                budget.w_ring_mm > 0.0 && (2.0 * (n_wall as f64) * w_iw) >= budget.w_ring_mm - 1e-6;
            if matches!(
                budget.region_class.as_str(),
                REGION_CLASS_R1 | REGION_CLASS_R1_SPLIT
            ) && n_wall >= 6
                && bottom_full_walls
                && walls_fill_ring
                && eff_tow == "topmost"
            {
                failures.push(format!(
                    "TSP-04: plate={plate_id} object_id={oid} ({oname:?}) 顶/底面墙圈策略失配: 底面按 wall_loops={n_wall} 打满同心连续墙 (only_one_wall_first_layer=0), 但顶面被 top_one_wall_type='topmost' 强制削为单墙! 开口C环/多墙同心环请在对象级同时设置 top_surface_pattern='concentric' 与 top_one_wall_type='not apply'"
                ));
            }

            // TSP-05: Near-closure crescent sliver advisory on multi-wall annular shoulders (e.g.
            // eccentric/helical threaded collars where LCR narrows wall widths).
            if n_wall >= 6
                && budget.is_annulus
                && let Some(mesh) = ctx.object_world_meshes.get(&oid)
                && let Ok(topo) = analyze_top_surface_regions_core(
                    &mesh.verts,
                    &mesh.tris,
                    z_tol_mm,
                    base_w_top,
                    min_region_area_mm2,
                )
            {
                let z_min_obj = mesh
                    .verts
                    .iter()
                    .map(|v| v[2])
                    .fold(f64::INFINITY, f64::min);
                let lcr_ranges_for_obj =
                    ctx.model_settings
                        .ms_idx_to_oid
                        .iter()
                        .find_map(|(&idx, &mapped_oid)| {
                            (mapped_oid == oid)
                                .then(|| ctx.layer_config_ranges.get(&idx))
                                .flatten()
                        });
                let obj_w_ow = ometa
                    .and_then(|m| m.get("outer_wall_line_width"))
                    .map(|s| parse_cfg_float_str(s, base_w_ow))
                    .unwrap_or(base_w_ow);
                let obj_lh = ometa
                    .and_then(|m| m.get("layer_height"))
                    .map(|s| parse_cfg_float_str(s, base_lh))
                    .unwrap_or(base_lh);
                let obj_w_top = ometa
                    .and_then(|m| m.get("top_surface_line_width"))
                    .map(|s| parse_cfg_float_str(s, base_w_top))
                    .unwrap_or(base_w_top);

                let mut best_adv: Option<AnnulusWallClosureAdvice> = None;
                for reg in topo.regions.iter().filter(|r| r.is_annulus) {
                    let z_local = (reg.z_mm - z_min_obj).max(0.0);
                    let mut eff_ow = obj_w_ow;
                    let mut eff_iw = w_iw;
                    let mut eff_lh = obj_lh;
                    if let Some(ranges) = lcr_ranges_for_obj {
                        for rng in ranges {
                            if z_local >= rng.min_z - 1e-4 && z_local <= rng.max_z + 1e-4 {
                                if let Some(v) = rng.options.get("outer_wall_line_width") {
                                    eff_ow = parse_cfg_float_str(v, eff_ow);
                                }
                                if let Some(v) = rng.options.get("inner_wall_line_width") {
                                    eff_iw = parse_cfg_float_str(v, eff_iw);
                                }
                                if let Some(v) = rng.options.get("layer_height") {
                                    eff_lh = parse_cfg_float_str(v, eff_lh);
                                }
                            }
                        }
                    }
                    if let Some(adv) = solve_annulus_wall_closure_loops(
                        &mesh.verts,
                        &mesh.tris,
                        reg.z_mm,
                        reg.outer_radius_mm,
                        n_wall,
                        eff_ow,
                        eff_iw,
                        eff_lh,
                        obj_w_top,
                    ) {
                        let replace = best_adv
                            .as_ref()
                            .is_none_or(|b| adv.recommended_wall_loops > b.recommended_wall_loops);
                        if replace {
                            best_adv = Some(adv);
                        }
                    }
                }
                if let Some(adv) = best_adv {
                    warnings.push(format!(
                        "TSP-05: plate={plate_id} object_id={oid} ({oname:?}) Z={:.2}mm 同心环肩存在临界合拢窄缝 (最厚壁={:.2}mm, 孔径波动={:.2}mm, 当前 wall_loops={n_wall} @ 内墙宽 {:.2}mm/层高 {:.2}mm 仍余 {:.2}mm 弯月细缝) — 建议将对象级 wall_loops 提至 {} 以彻底吞没月牙顶面补丁与多余起停",
                        (adv.shoulder_z_mm - z_min_obj).max(0.0),
                        adv.w_wall_max_mm,
                        adv.bore_radial_spread_mm,
                        adv.effective_inner_wall_width_mm,
                        adv.effective_layer_height_mm,
                        adv.leftover_sliver_mm,
                        adv.recommended_wall_loops
                    ));
                }
            }
        }
    }

    let passed = failures.is_empty();
    TopSurfacePatternCarrierAuditReport {
        passed,
        failures,
        warnings,
        global_top_surface_pattern: global_pat,
        process_top_surface_pattern: proc_pat,
        object_patterns_by_id,
        object_names_by_id,
        object_budgets_by_id: resolved_budgets,
        lcr_top_surface_pattern_hits: lcr_hits,
        lcr_duplicate_object_ids: lcr_dup_ids,
        part_smuggling_hits: part_hits,
        ironing_active_scopes: scopes_vec,
        provisional_pending_s7_physical: true,
    }
}

// ---------------------------------------------------------------------------
// BSP: Bottom Surface Pattern Decision Tree & Carrier Audit
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BottomSurfacePatternBudgetReport {
    pub region_class: String,
    pub recommended_pattern: String,
    pub allowed_patterns: Vec<String>,
    pub is_annulus: bool,
    pub c_out: f64,
    pub delta_r_out: f64,
    pub w_ring_mm: f64,
    pub w_ch_mm: f64,
    pub eligible_area_ratio: f64,
    pub overhang_bottom_area_ratio: f64,
    pub max_overhang_bottom_span_mm: f64,
    pub hoop_strength_gain_est: f64,
    pub zero_first_layer_peel_turns: bool,
    pub b0_locked: bool,
    pub b0_lock_reasons: Vec<String>,
    pub rationale: String,
    pub provisional_pending_s7_physical: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BottomSurfacePatternCarrierAuditReport {
    pub passed: bool,
    pub failures: Vec<String>,
    pub warnings: Vec<String>,
    pub global_bottom_surface_pattern: String,
    pub process_bottom_surface_pattern: String,
    pub object_patterns_by_id: BTreeMap<i64, String>,
    pub object_names_by_id: BTreeMap<i64, String>,
    pub object_budgets_by_id: BTreeMap<i64, BottomSurfacePatternBudgetReport>,
    pub lcr_bottom_surface_pattern_hits: Vec<String>,
    pub part_smuggling_hits: Vec<String>,
    pub provisional_pending_s7_physical: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn solve_bottom_surface_pattern_budget(
    is_annulus: bool,
    outer_circularity: f64,
    radial_runout_delta_r: f64,
    outer_radius_mm: f64,
    inner_radius_mm: f64,
    eligible_area_ratio: f64,
    overhang_bottom_area_ratio: f64,
    max_overhang_bottom_span_mm: f64,
    w_first_mm: f64,
    initial_layer_flow_ratio: f64,
    bed_type: &str,
    is_precision_flat_datum: bool,
    inner_circularity: Option<f64>,
    inner_radial_runout_delta_r: Option<f64>,
    concentricity_eccentricity: f64,
) -> Result<BottomSurfacePatternBudgetReport, String> {
    let c_out = require_finite("outer_circularity", outer_circularity)?;
    let delta_r = require_finite("radial_runout_delta_r", radial_runout_delta_r)?;
    let r_out = require_finite("outer_radius_mm", outer_radius_mm)?;
    let r_in = require_finite("inner_radius_mm", inner_radius_mm)?;
    let elig_ratio = require_finite("eligible_area_ratio", eligible_area_ratio)?;
    let oh_ratio = require_finite("overhang_bottom_area_ratio", overhang_bottom_area_ratio)?;
    let oh_span = require_finite("max_overhang_bottom_span_mm", max_overhang_bottom_span_mm)?;
    let w_first = require_finite("w_first_mm", w_first_mm)?;
    let k_first = require_finite("initial_layer_flow_ratio", initial_layer_flow_ratio)?;
    let e_conc = require_finite("concentricity_eccentricity", concentricity_eccentricity)?;

    let (c_in, delta_r_in, w_ring, w_core) = if is_annulus {
        if r_in <= 0.0 || r_in >= r_out {
            return Err("环形底面要求 0 < inner_radius < outer_radius".into());
        }
        let wr = r_out - r_in;
        (
            inner_circularity.unwrap_or(c_out),
            inner_radial_runout_delta_r.unwrap_or(delta_r),
            wr,
            (wr - 2.0 * w_first).max(0.0),
        )
    } else {
        (0.0, 0.0, 0.0, 2.0 * (r_out - w_first).max(0.0))
    };

    let mut b0_reasons = Vec::new();
    if oh_ratio > BSP_MAX_OVERHANG_BOTTOM_AREA_RATIO + 1e-9
        || oh_span > BSP_MAX_OVERHANG_BOTTOM_SPAN_FACTOR * w_first + 1e-9
    {
        b0_reasons.push(format!(
            "B0-OVERHANG-BOTTOM: 存在显著悬空朝下底面 (overhang_ratio={oh_ratio:.4} > {BSP_MAX_OVERHANG_BOTTOM_AREA_RATIO:.2} 或 max_span={oh_span:.2} mm > {:.2} mm)",
            BSP_MAX_OVERHANG_BOTTOM_SPAN_FACTOR * w_first
        ));
    }
    if is_precision_flat_datum {
        b0_reasons.push("B0-PRECISION-DATUM: 精密贴平基准底面强锁 monotonic".into());
    }
    if elig_ratio < BSP_MIN_ELIGIBLE_AREA_RATIO - 1e-9 {
        b0_reasons.push(format!(
            "B0-AREA-RATIO: 合格贴床轴对称底面占比 {elig_ratio:.4} < {BSP_MIN_ELIGIBLE_AREA_RATIO:.2}, 强锁 monotonic"
        ));
    }

    if !b0_reasons.is_empty() {
        let rat = format!("B0 底面硬功能拦截触发: {}", b0_reasons.join("; "));
        return Ok(BottomSurfacePatternBudgetReport {
            region_class: REGION_CLASS_B_M1.into(),
            recommended_pattern: BASELINE_BOTTOM_SURFACE_PATTERN.into(),
            allowed_patterns: vec![BASELINE_BOTTOM_SURFACE_PATTERN.into()],
            is_annulus,
            c_out: round_n(c_out, 4),
            delta_r_out: round_n(delta_r, 4),
            w_ring_mm: round_n(w_ring, 4),
            w_ch_mm: round_n(w_core, 4),
            eligible_area_ratio: round_n(elig_ratio, 4),
            overhang_bottom_area_ratio: round_n(oh_ratio, 4),
            max_overhang_bottom_span_mm: round_n(oh_span, 4),
            hoop_strength_gain_est: 1.0,
            zero_first_layer_peel_turns: false,
            b0_locked: true,
            b0_lock_reasons: b0_reasons,
            rationale: rat,
            provisional_pending_s7_physical: true,
        });
    }

    let outer_ok =
        c_out >= BSP_MIN_CIRCULARITY - 1e-9 && delta_r <= BSP_MAX_RADIAL_RUNOUT_DELTA_R + 1e-9;
    let inner_ok = c_in >= BSP_MIN_CIRCULARITY - 1e-9
        && delta_r_in <= BSP_MAX_RADIAL_RUNOUT_DELTA_R + 1e-9
        && e_conc <= BSP_MAX_CONCENTRICITY_ECCENTRICITY + 1e-9;

    if is_annulus
        && outer_ok
        && inner_ok
        && w_core <= BSP_MAX_NARROW_RING_CORE_WIDTH_FACTOR * w_first + 1e-9
    {
        let hoop_gain = round_n(1.0 / TSP_HOOP_SIDE_WELD_EFFICIENCY, 4);
        return Ok(BottomSurfacePatternBudgetReport {
            region_class: REGION_CLASS_B_R1.into(),
            recommended_pattern: "concentric".into(),
            allowed_patterns: vec![BASELINE_BOTTOM_SURFACE_PATTERN.into(), "concentric".into()],
            is_annulus: true,
            c_out: round_n(c_out, 4),
            delta_r_out: round_n(delta_r, 4),
            w_ring_mm: round_n(w_ring, 4),
            w_ch_mm: round_n(w_core, 4),
            eligible_area_ratio: round_n(elig_ratio, 4),
            overhang_bottom_area_ratio: round_n(oh_ratio, 4),
            max_overhang_bottom_span_mm: round_n(oh_span, 4),
            hoop_strength_gain_est: hoop_gain,
            zero_first_layer_peel_turns: true,
            b0_locked: false,
            b0_lock_reasons: Vec::new(),
            rationale: format!(
                "B-R1 贴床窄同心圆环 (C_out={c_out:.4}, w_core={w_core:.2} mm): 推荐 concentric"
            ),
            provisional_pending_s7_physical: true,
        });
    }

    if !is_annulus
        && outer_ok
        && r_out <= BSP_MAX_SOLID_DISC_RADIUS_MM + 1e-9
        && k_first <= BSP_MAX_FIRST_LAYER_FLOW_FOR_DISC_SPIRAL + 1e-9
        && !is_textured_bed(bed_type)
    {
        return Ok(BottomSurfacePatternBudgetReport {
            region_class: REGION_CLASS_B_D1.into(),
            recommended_pattern: BASELINE_BOTTOM_SURFACE_PATTERN.into(),
            allowed_patterns: vec![
                BASELINE_BOTTOM_SURFACE_PATTERN.into(),
                "archimedeanchords".into(),
            ],
            is_annulus: false,
            c_out: round_n(c_out, 4),
            delta_r_out: round_n(delta_r, 4),
            w_ring_mm: 0.0,
            w_ch_mm: round_n(w_core, 4),
            eligible_area_ratio: round_n(elig_ratio, 4),
            overhang_bottom_area_ratio: round_n(oh_ratio, 4),
            max_overhang_bottom_span_mm: round_n(oh_span, 4),
            hoop_strength_gain_est: 1.0,
            zero_first_layer_peel_turns: false,
            b0_locked: false,
            b0_lock_reasons: Vec::new(),
            rationale: "B-D1 工程/光板紧凑实心圆盘: 允许 archimedeanchords, 严禁 concentric".into(),
            provisional_pending_s7_physical: true,
        });
    }

    Ok(BottomSurfacePatternBudgetReport {
        region_class: REGION_CLASS_B_M1.into(),
        recommended_pattern: BASELINE_BOTTOM_SURFACE_PATTERN.into(),
        allowed_patterns: vec![BASELINE_BOTTOM_SURFACE_PATTERN.into()],
        is_annulus,
        c_out: round_n(c_out, 4),
        delta_r_out: round_n(delta_r, 4),
        w_ring_mm: round_n(w_ring, 4),
        w_ch_mm: round_n(w_core, 4),
        eligible_area_ratio: round_n(elig_ratio, 4),
        overhang_bottom_area_ratio: round_n(oh_ratio, 4),
        max_overhang_bottom_span_mm: round_n(oh_span, 4),
        hoop_strength_gain_est: 1.0,
        zero_first_layer_peel_turns: false,
        b0_locked: false,
        b0_lock_reasons: Vec::new(),
        rationale: "B-M1 锁定 monotonic".into(),
        provisional_pending_s7_physical: true,
    })
}

pub fn audit_bottom_surface_pattern_carriers(
    ctx: &ThreeMFArchiveContext,
    z_tol_mm: f64,
    min_region_area_mm2: f64,
) -> BottomSurfacePatternCarrierAuditReport {
    audit_bottom_surface_pattern_carriers_with_opts(ctx, z_tol_mm, min_region_area_mm2, false)
}

pub fn audit_bottom_surface_pattern_carriers_with_opts(
    ctx: &ThreeMFArchiveContext,
    z_tol_mm: f64,
    min_region_area_mm2: f64,
    require_concentric_on_narrow_annulus: bool,
) -> BottomSurfacePatternCarrierAuditReport {
    let mut failures = Vec::new();
    let warnings = Vec::new();
    let mut object_patterns_by_id = BTreeMap::new();
    let mut object_names_by_id = BTreeMap::new();
    let mut lcr_hits = Vec::new();
    let mut part_hits = Vec::new();

    for pe in &ctx.snap_parse_errors {
        failures.push(format!("BSP-02: {pe}"));
    }

    let global_pat = cfg_val_str(ctx.project_settings.get("bottom_surface_pattern"));
    if global_pat != BASELINE_BOTTOM_SURFACE_PATTERN {
        failures.push(format!(
            "BSP-01: 全局 project_settings.config bottom_surface_pattern={global_pat:?} 必须锁定基线 'monotonic' (严禁全局退化或全局切同心圆; 合规窄底环请用 <object> 级覆写)"
        ));
    }

    let mut proc_pat = String::new();
    if let Some(ref proc_cfg) = ctx.process_settings {
        if !proc_cfg.contains_key("bottom_surface_pattern") {
            failures.push(
                "BSP-02: Metadata/process_settings_1.config 缺失 bottom_surface_pattern 键 (双载体删键脱节)".into(),
            );
        } else {
            proc_pat = cfg_val_str(proc_cfg.get("bottom_surface_pattern"));
            if proc_pat != global_pat {
                failures.push(format!(
                    "BSP-02: 双载体失步 (project_settings bottom_surface_pattern={global_pat:?} != process_settings_1 bottom_surface_pattern={proc_pat:?})"
                ));
            }
        }
    }

    for (&oid, obj) in &ctx.model_settings.objects {
        object_names_by_id.insert(oid, obj.name.clone());
        if let Some(bp) = obj.own_meta.get("bottom_surface_pattern") {
            object_patterns_by_id.insert(oid, bp.trim().to_string());
        }
        for part in &obj.parts {
            if let Some(pbp) = part.meta.get("bottom_surface_pattern") {
                let hit = format!("object:{oid}/part:{}={}", part.part_id, pbp.trim());
                part_hits.push(hit.clone());
                failures.push(format!(
                    "BSP-02: 严禁在 <part> 级走私 bottom_surface_pattern ({hit})"
                ));
            }
        }
    }

    for &dup in &ctx.lcr_duplicate_object_ids {
        failures.push(format!(
            "BSP-02: layer_config_ranges.xml 含重复 <object id={dup}> (会触发 Bambu Studio CLI SIGSEGV)"
        ));
    }
    for (&lcr_idx, ranges) in &ctx.layer_config_ranges {
        for rng in ranges {
            if let Some(oval) = rng.options.get("bottom_surface_pattern") {
                let hit = format!("object:{lcr_idx}[{},{}]={oval}", rng.min_z, rng.max_z);
                lcr_hits.push(hit.clone());
                failures.push(format!(
                    "BSP-02: 严禁在 layer_config_ranges.xml 写入 bottom_surface_pattern ({hit})"
                ));
            }
        }
    }

    let mut resolved_budgets = BTreeMap::new();
    let eval_obj_ids: Vec<i64> = if require_concentric_on_narrow_annulus {
        let mut ids: Vec<i64> = ctx.object_world_meshes.keys().copied().collect();
        for &oid in object_patterns_by_id.keys() {
            if !ids.contains(&oid) {
                ids.push(oid);
            }
        }
        ids.sort_unstable();
        ids
    } else {
        object_patterns_by_id.keys().copied().collect()
    };
    if !eval_obj_ids.is_empty() {
        let base_wf =
            parse_cfg_float_val(ctx.project_settings.get("initial_layer_line_width"), 0.50);
        let base_kf =
            parse_cfg_float_val(ctx.project_settings.get("initial_layer_flow_ratio"), 1.034);
        let bed_type_raw = cfg_val_str(ctx.project_settings.get("curr_bed_type"));
        let bed_type = if bed_type_raw.is_empty() {
            "Engineering Plate"
        } else {
            bed_type_raw.as_str()
        };

        let obj_ids: Vec<i64> = eval_obj_ids;
        let computed_budgets: Vec<(i64, BottomSurfacePatternBudgetReport)> = obj_ids
            .par_iter()
            .filter_map(|&oid| {
                let mesh = ctx.object_world_meshes.get(&oid)?;
                let ometa = ctx.model_settings.objects.get(&oid).map(|o| &o.own_meta);
                let wf = ometa
                    .and_then(|m| m.get("initial_layer_line_width"))
                    .map(|s| parse_cfg_float_str(s, base_wf))
                    .unwrap_or(base_wf);
                let kf = ometa
                    .and_then(|m| m.get("initial_layer_flow_ratio"))
                    .map(|s| parse_cfg_float_str(s, base_kf))
                    .unwrap_or(base_kf);
                let topo = analyze_bottom_surface_regions_core(
                    &mesh.verts,
                    &mesh.tris,
                    z_tol_mm,
                    wf,
                    min_region_area_mm2,
                )
                .ok()?;
                let budget = if let Some(pr) = topo.bed_regions.first() {
                    let bed_split_ratio = (topo.bed_eligible_narrow_ring_area_ratio
                        + topo.bed_eligible_split_ring_area_ratio)
                        .min(1.0);
                    let oh_locked = topo.overhang_bottom_area_ratio
                        > BSP_MAX_OVERHANG_BOTTOM_AREA_RATIO + 1e-9
                        || topo.max_overhang_bottom_span_mm
                            > BSP_MAX_OVERHANG_BOTTOM_SPAN_FACTOR * wf + 1e-9;
                    if !pr.is_eligible_narrow_ring
                        && !oh_locked
                        && topo.bed_eligible_split_ring_area_ratio > 0.0
                        && bed_split_ratio >= BSP_MIN_ELIGIBLE_AREA_RATIO - 1e-9
                    {
                        let rep_sr = topo
                            .bed_regions
                            .iter()
                            .filter(|r| r.is_eligible_split_ring)
                            .max_by(|a, b| a.area_mm2.total_cmp(&b.area_mm2))
                            .unwrap_or(pr);
                        Ok(BottomSurfacePatternBudgetReport {
                            region_class: REGION_CLASS_B_R1_SPLIT.into(),
                            recommended_pattern: "concentric".into(),
                            allowed_patterns: vec![
                                BASELINE_BOTTOM_SURFACE_PATTERN.into(),
                                "concentric".into(),
                            ],
                            is_annulus: true,
                            c_out: rep_sr.outer_circularity,
                            delta_r_out: rep_sr.radial_runout_delta_r,
                            w_ring_mm: rep_sr.annulus_width_mm,
                            w_ch_mm: rep_sr.w_core_mm,
                            eligible_area_ratio: round_n(bed_split_ratio, 4),
                            overhang_bottom_area_ratio: topo.overhang_bottom_area_ratio,
                            max_overhang_bottom_span_mm: topo.max_overhang_bottom_span_mm,
                            hoop_strength_gain_est: round_n(
                                1.0 / TSP_HOOP_SIDE_WELD_EFFICIENCY,
                                4,
                            ),
                            zero_first_layer_peel_turns: true,
                            b0_locked: false,
                            b0_lock_reasons: Vec::new(),
                            rationale: format!(
                                "B-R1_SPLIT 贴床开口窄弧环 (w_strip={:.2} mm, curved={:.2}, ratio={bed_split_ratio:.3}): 推荐 concentric",
                                rep_sr.annulus_width_mm, rep_sr.curved_perimeter_ratio
                            ),
                            provisional_pending_s7_physical: true,
                        })
                    } else {
                        let elig_ratio = if pr.is_annulus {
                            topo.bed_eligible_narrow_ring_area_ratio
                        } else if pr.is_solid_disc {
                            topo.bed_solid_disc_area_ratio
                        } else {
                            topo.bed_eligible_narrow_ring_area_ratio
                        };
                        solve_bottom_surface_pattern_budget(
                            pr.is_annulus,
                            pr.outer_circularity,
                            pr.radial_runout_delta_r,
                            pr.outer_radius_mm,
                            if pr.is_annulus {
                                pr.inner_radius_mm
                            } else {
                                0.0
                            },
                            elig_ratio,
                            topo.overhang_bottom_area_ratio,
                            topo.max_overhang_bottom_span_mm,
                            wf,
                            kf,
                            bed_type,
                            false,
                            if pr.is_annulus {
                                Some(pr.inner_circularity)
                            } else {
                                None
                            },
                            if pr.is_annulus {
                                Some(pr.inner_radial_runout_delta_r)
                            } else {
                                None
                            },
                            if pr.is_annulus {
                                pr.concentricity_eccentricity
                            } else {
                                0.0
                            },
                        )
                    }
                } else {
                    Ok(BottomSurfacePatternBudgetReport {
                        region_class: REGION_CLASS_B_M1.into(),
                        recommended_pattern: BASELINE_BOTTOM_SURFACE_PATTERN.into(),
                        allowed_patterns: vec![BASELINE_BOTTOM_SURFACE_PATTERN.into()],
                        is_annulus: false,
                        c_out: 0.0,
                        delta_r_out: 1.0,
                        w_ring_mm: 0.0,
                        w_ch_mm: 0.0,
                        eligible_area_ratio: 0.0,
                        overhang_bottom_area_ratio: topo.overhang_bottom_area_ratio,
                        max_overhang_bottom_span_mm: topo.max_overhang_bottom_span_mm,
                        hoop_strength_gain_est: 1.0,
                        zero_first_layer_peel_turns: false,
                        b0_locked: false,
                        b0_lock_reasons: Vec::new(),
                        rationale: "B-M1 锁定 monotonic: 未检出有效贴床底面平台".into(),
                        provisional_pending_s7_physical: true,
                    })
                };
                budget.ok().map(|b| (oid, b))
            })
            .collect();
        for (oid, b) in computed_budgets {
            resolved_budgets.insert(oid, b);
        }
    }

    for (&oid, bp) in &object_patterns_by_id {
        let oname = object_names_by_id
            .get(&oid)
            .cloned()
            .unwrap_or_else(|| format!("object_{oid}"));
        if FORBIDDEN_BASELINE_PATTERNS.contains(&bp.as_str()) {
            failures.push(format!(
                "BSP-01: object_id={oid} ({oname:?}) bottom_surface_pattern={bp:?} 严禁冒充基线 'monotonic'"
            ));
            continue;
        }
        if !VALID_SURFACE_PATTERNS.contains(&bp.as_str()) {
            failures.push(format!(
                "BSP-01: object_id={oid} ({oname:?}) bottom_surface_pattern={bp:?} 非合法枚举"
            ));
            continue;
        }
        if bp == BASELINE_BOTTOM_SURFACE_PATTERN {
            continue;
        }
        let Some(budget) = resolved_budgets.get(&oid) else {
            failures.push(format!(
                "BSP-02: object_id={oid} ({oname:?}) 缺少按 object_id 索引的底面网格预算, fail-closed 拒绝 {bp:?}"
            ));
            continue;
        };
        if !budget.allowed_patterns.iter().any(|p| p == bp) {
            failures.push(format!(
                "BSP-01: object_id={oid} ({oname:?}) bottom_surface_pattern={bp:?} 未获底面拓扑资格放行 (region_class={}, allowed={:?}, overhang_ratio={:.4}, overhang_span={:.2} mm, reason={})",
                budget.region_class,
                budget.allowed_patterns,
                budget.overhang_bottom_area_ratio,
                budget.max_overhang_bottom_span_mm,
                budget.rationale
            ));
        }
    }

    if require_concentric_on_narrow_annulus {
        for (&oid, budget) in &resolved_budgets {
            if budget.recommended_pattern == "concentric" && budget.is_annulus && !budget.b0_locked
            {
                let effective_pat = object_patterns_by_id
                    .get(&oid)
                    .map(String::as_str)
                    .unwrap_or(global_pat.as_str());
                if effective_pat != "concentric" {
                    let oname = object_names_by_id
                        .get(&oid)
                        .cloned()
                        .unwrap_or_else(|| format!("object_{oid}"));
                    failures.push(format!(
                        "BSP-03: object_id={oid} ({oname:?}) 为贴床窄圆环 (region_class={}, W_ring={:.2} mm), 但底面图案仍为 {effective_pat:?} (窄环直线折返易在 U 弯与内外壁交界留缝, 请在对象级设置 bottom_surface_pattern='concentric')",
                        budget.region_class, budget.w_ring_mm
                    ));
                }
            }
        }
    }

    let passed = failures.is_empty();
    BottomSurfacePatternCarrierAuditReport {
        passed,
        failures,
        warnings,
        global_bottom_surface_pattern: global_pat,
        process_bottom_surface_pattern: proc_pat,
        object_patterns_by_id,
        object_names_by_id,
        object_budgets_by_id: resolved_budgets,
        lcr_bottom_surface_pattern_hits: lcr_hits,
        part_smuggling_hits: part_hits,
        provisional_pending_s7_physical: true,
    }
}

// ---------------------------------------------------------------------------
// IRN: Top Surface Ironing Scenario Decision Tree & Carrier Audit
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IroningDecisionReport {
    pub scenario: String,
    pub ironing_allowed: bool,
    pub recommended_ironing_type: String,
    pub recommended_ironing_pattern: String,
    pub recommended_ironing_flow_pct: f64,
    pub recommended_ironing_speed_mm_s: f64,
    pub recommended_ironing_spacing_mm: f64,
    pub recommended_ironing_inset_mm: f64,
    pub required_top_surface_pattern: String,
    pub max_top_solid_infill_flow_ratio: f64,
    pub estimated_thermal_passes: f64,
    pub i0_blocked: bool,
    pub i0_block_reasons: Vec<String>,
    pub rationale: String,
    pub provisional_pending_s7_physical: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IroningCarrierAuditReport {
    pub passed: bool,
    pub failures: Vec<String>,
    pub warnings: Vec<String>,
    pub ironing_active_scopes: Vec<String>,
    pub global_ironing_type: String,
    pub process_ironing_type: String,
    pub provisional_pending_s7_physical: bool,
    #[serde(default)]
    pub audited_object_ids: BTreeSet<i64>,
}

pub fn calc_ironing_groove_fill_flow_pct(
    layer_height_mm: f64,
    top_line_width_mm: f64,
    ironing_spacing_mm: f64,
    material_id: &str,
) -> Result<f64, String> {
    let lh = require_finite("layer_height_mm", layer_height_mm)?;
    let wt = require_finite("top_line_width_mm", top_line_width_mm)?;
    let sp = require_finite("ironing_spacing_mm", ironing_spacing_mm)?;
    if !(lh > 0.04 && lh <= 0.40) || !(wt > 0.20 && wt <= 1.00) || !(sp > 0.05 && sp <= 0.40) {
        return Err("熨烫微沟槽方程参数越界".into());
    }
    let a_groove = IRN_GROOVE_AREA_COEFF * lh * lh;
    let raw_pct = ((a_groove / (wt * lh)) + 0.065) * 100.0 * (0.15 / sp).powf(0.25);
    let (lo, hi) = if is_fiber_material(material_id) {
        IRN_FLOW_RANGE_CF_EXEMPT_PCT
    } else if material_id.to_ascii_lowercase().contains("petg") {
        IRN_FLOW_RANGE_PETG_PCT
    } else {
        IRN_FLOW_RANGE_NEAT_PCT
    };
    Ok(round_n(raw_pct.clamp(lo, hi), 1))
}

#[allow(clippy::too_many_arguments)]
pub fn solve_ironing_decision_budget(
    scenario: &str,
    material_id: &str,
    top_area_mm2: f64,
    min_feature_width_mm: f64,
    r1_narrow_ring_area_ratio: f64,
    top_shell_thickness_mm: f64,
    infill_density: f64,
    layer_height_mm: f64,
    top_line_width_mm: f64,
    ironing_spacing_mm: f64,
    fuzzy_skin_enabled: bool,
    top_surface_pattern: &str,
    multi_step_all_qualify: bool,
    allow_fiber_exemption: bool,
) -> Result<IroningDecisionReport, String> {
    let sc = scenario.trim().to_ascii_lowercase();
    if !IRN_VALID_SCENARIOS.contains(&sc.as_str()) {
        return Err(format!("scenario={scenario:?} 非法"));
    }
    let area = require_finite("top_area_mm2", top_area_mm2)?;
    let w_feat = require_finite("min_feature_width_mm", min_feature_width_mm)?;
    let r1_ratio = require_finite("r1_narrow_ring_area_ratio", r1_narrow_ring_area_ratio)?;
    let top_thick = require_finite("top_shell_thickness_mm", top_shell_thickness_mm)?;
    let rho = require_finite("infill_density", infill_density)?;
    let n_pass = round_n(IRN_NOZZLE_FLAT_DIAMETER_MM / ironing_spacing_mm, 2);
    let flow_pct = calc_ironing_groove_fill_flow_pct(
        layer_height_mm,
        top_line_width_mm,
        ironing_spacing_mm,
        material_id,
    )?;
    let speed = 35.0;
    let inset = 0.21;

    if sc == "none" {
        return Ok(IroningDecisionReport {
            scenario: sc,
            ironing_allowed: false,
            recommended_ironing_type: "no ironing".into(),
            recommended_ironing_pattern: "zig-zag".into(),
            recommended_ironing_flow_pct: flow_pct,
            recommended_ironing_speed_mm_s: speed,
            recommended_ironing_spacing_mm: round_n(ironing_spacing_mm, 3),
            recommended_ironing_inset_mm: inset,
            required_top_surface_pattern: BASELINE_TOP_SURFACE_PATTERN.into(),
            max_top_solid_infill_flow_ratio: IRN_MAX_TOP_SOLID_FLOW_RATIO,
            estimated_thermal_passes: n_pass,
            i0_blocked: false,
            i0_block_reasons: Vec::new(),
            rationale: "I1 默认关熨烫 (scenario='none')".into(),
            provisional_pending_s7_physical: true,
        });
    }

    let mut i0_reasons = Vec::new();
    if is_fiber_material(material_id) && !allow_fiber_exemption {
        i0_reasons.push(format!(
            "I0-FIBER-FILLED: 短纤复合料 ({material_id:?}) 默认严禁熨烫"
        ));
    }
    let min_req_area = if sc == "cosmetic_flat" {
        IRN_MIN_COSMETIC_FLAT_AREA_MM2
    } else {
        IRN_MIN_AREA_MM2
    };
    if w_feat < IRN_MIN_FEATURE_WIDTH_MM - 1e-9
        || r1_ratio >= IRN_MAX_R1_AREA_RATIO - 1e-9
        || area < min_req_area - 1e-9
    {
        i0_reasons.push(format!(
            "I0-NARROW-THERMAL: 窄特征/小顶面过热烤塌拦截 (w_feat={w_feat:.2} mm, A={area:.1} mm², R1_ratio={r1_ratio:.3})"
        ));
    }
    if top_thick < IRN_MIN_TOP_SHELL_THICKNESS_MM - 1e-9
        && rho < IRN_HIGH_INFILL_BYPASS_DENSITY - 1e-9
    {
        i0_reasons.push(format!(
            "I0-THIN-SHELL-PILLOWING: 薄顶壳二次重熔塌陷拦截 (top_shell={top_thick:.2} mm < 1.20 mm 且 infill={rho:.2} < 0.40)"
        ));
    }
    if fuzzy_skin_enabled
        || top_surface_pattern
            .trim()
            .eq_ignore_ascii_case("hilbertcurve")
    {
        i0_reasons.push(format!(
            "I0-TEXTURE-CONFLICT: 表面肌理冲突 (fuzzy_skin={fuzzy_skin_enabled}, top_surface_pattern={top_surface_pattern:?})"
        ));
    }

    if !i0_reasons.is_empty() {
        let rat = format!("I0 熨烫物理硬禁止触发: {}", i0_reasons.join("; "));
        return Ok(IroningDecisionReport {
            scenario: sc,
            ironing_allowed: false,
            recommended_ironing_type: "no ironing".into(),
            recommended_ironing_pattern: "zig-zag".into(),
            recommended_ironing_flow_pct: flow_pct,
            recommended_ironing_speed_mm_s: speed,
            recommended_ironing_spacing_mm: round_n(ironing_spacing_mm, 3),
            recommended_ironing_inset_mm: inset,
            required_top_surface_pattern: BASELINE_TOP_SURFACE_PATTERN.into(),
            max_top_solid_infill_flow_ratio: IRN_MAX_TOP_SOLID_FLOW_RATIO,
            estimated_thermal_passes: n_pass,
            i0_blocked: true,
            i0_block_reasons: i0_reasons,
            rationale: rat,
            provisional_pending_s7_physical: true,
        });
    }

    let scope = if multi_step_all_qualify {
        "all top surfaces"
    } else {
        "topmost surface only"
    };
    Ok(IroningDecisionReport {
        scenario: sc.clone(),
        ironing_allowed: true,
        recommended_ironing_type: scope.into(),
        recommended_ironing_pattern: "zig-zag".into(),
        recommended_ironing_flow_pct: flow_pct,
        recommended_ironing_speed_mm_s: speed,
        recommended_ironing_spacing_mm: round_n(ironing_spacing_mm, 3),
        recommended_ironing_inset_mm: inset,
        required_top_surface_pattern: BASELINE_TOP_SURFACE_PATTERN.into(),
        max_top_solid_infill_flow_ratio: IRN_MAX_TOP_SOLID_FLOW_RATIO,
        estimated_thermal_passes: n_pass,
        i0_blocked: false,
        i0_block_reasons: Vec::new(),
        rationale: format!("I1/I2 放行熨烫 (scenario={sc:?}, scope={scope:?})"),
        provisional_pending_s7_physical: true,
    })
}

pub fn audit_ironing_carriers(
    ctx: &ThreeMFArchiveContext,
    z_tol_mm: f64,
    min_region_area_mm2: f64,
    scenario: &str,
) -> IroningCarrierAuditReport {
    let mut failures = Vec::new();
    let warnings = Vec::new();
    let mut active_scopes = Vec::new();
    let mut active_obj_ids = BTreeSet::new();
    let mut audited_object_ids = BTreeSet::new();
    let mut local_overrides: Vec<(String, String, String)> = Vec::new();

    for pe in &ctx.snap_parse_errors {
        failures.push(format!("IRN-04: {pe}"));
    }

    let raw_gi = cfg_val_str(ctx.project_settings.get("ironing_type"));
    let global_iron = if raw_gi.is_empty() {
        "no ironing".to_string()
    } else {
        raw_gi.to_ascii_lowercase()
    };
    if !VALID_IRONING_TYPES.contains(&global_iron.as_str()) {
        failures.push(format!(
            "IRN-02: 全局 ironing_type={global_iron:?} 非合法枚举"
        ));
    }
    if !global_iron.is_empty() && global_iron != "no ironing" {
        active_scopes.push(format!("global:{global_iron}"));
    }

    let global_ip = cfg_val_str(ctx.project_settings.get("ironing_pattern")).to_ascii_lowercase();
    if !global_ip.is_empty() && !VALID_IRONING_PATTERNS.contains(&global_ip.as_str()) {
        failures.push(format!(
            "IRN-02: ironing_pattern={global_ip:?} 非 Bambu 0/0 合法枚举 {VALID_IRONING_PATTERNS:?}"
        ));
    }

    let mut proc_iron = String::new();
    if let Some(ref proc_cfg) = ctx.process_settings {
        if !proc_cfg.contains_key("ironing_type") {
            failures.push(
                "IRN-04: Metadata/process_settings_1.config 缺失 ironing_type 键 (双载体删键脱节)"
                    .into(),
            );
        } else {
            proc_iron = cfg_val_str(proc_cfg.get("ironing_type")).to_ascii_lowercase();
            if proc_iron != global_iron {
                failures.push(format!(
                    "IRN-04: 双载体失步 (project_settings ironing_type={global_iron:?} != process_settings_1 {proc_iron:?})"
                ));
            }
        }
    }

    const LOCAL_IRN_KEYS: &[&str] = &[
        "ironing_speed",
        "ironing_spacing",
        "ironing_inset",
        "ironing_flow",
        "ironing_pattern",
    ];
    for (&oid, obj) in &ctx.model_settings.objects {
        if !obj.is_modifier_only {
            audited_object_ids.insert(oid);
        }
        if let Some(oi) = obj.own_meta.get("ironing_type") {
            let oil = oi.trim().to_ascii_lowercase();
            if !oil.is_empty() && oil != "no ironing" {
                active_obj_ids.insert(oid);
                active_scopes.push(format!("object:{oid}:{oil}"));
            }
        }
        for &lk in LOCAL_IRN_KEYS {
            if let Some(v) = obj.own_meta.get(lk)
                && !v.trim().is_empty()
            {
                local_overrides.push((format!("object:{oid}"), lk.into(), v.trim().into()));
            }
        }
        for part in &obj.parts {
            if let Some(pi) = part.meta.get("ironing_type") {
                let pil = pi.trim().to_ascii_lowercase();
                if !pil.is_empty() && pil != "no ironing" {
                    active_obj_ids.insert(oid);
                    active_scopes.push(format!("object:{oid}/part:{}:{pil}", part.part_id));
                }
            }
            for &lk in LOCAL_IRN_KEYS {
                if let Some(v) = part.meta.get(lk)
                    && !v.trim().is_empty()
                {
                    local_overrides.push((
                        format!("object:{oid}/part:{}", part.part_id),
                        lk.into(),
                        v.trim().into(),
                    ));
                }
            }
        }
    }

    for &dup in &ctx.lcr_duplicate_object_ids {
        failures.push(format!(
            "IRN-04: layer_config_ranges.xml 含重复 <object id={dup}> (会触发 Bambu Studio CLI SIGSEGV)"
        ));
    }
    for (&lcr_idx, ranges) in &ctx.layer_config_ranges {
        for rng in ranges {
            if let Some(oval) = rng.options.get("ironing_type") {
                let ol = oval.trim().to_ascii_lowercase();
                if !ol.is_empty() && ol != "no ironing" {
                    if let Some(&real_oid) = ctx.model_settings.ms_idx_to_oid.get(&lcr_idx) {
                        active_obj_ids.insert(real_oid);
                    }
                    active_scopes.push(format!("lcr:{lcr_idx}:{ol}"));
                }
            }
            for &lk in LOCAL_IRN_KEYS {
                if let Some(v) = rng.options.get(lk)
                    && !v.trim().is_empty()
                {
                    local_overrides.push((format!("lcr:{lcr_idx}"), lk.into(), v.trim().into()));
                }
            }
        }
    }

    if !active_scopes.is_empty() {
        if !global_iron.is_empty() && global_iron != "no ironing" {
            active_obj_ids.extend(ctx.model_settings.objects.keys().copied());
        }

        let base_top_pat =
            cfg_val_str(ctx.project_settings.get("top_surface_pattern")).to_ascii_lowercase();
        let base_top_pat = if base_top_pat.is_empty() {
            "monotonic".to_string()
        } else {
            base_top_pat
        };
        let base_top_flow =
            parse_cfg_float_val(ctx.project_settings.get("top_solid_infill_flow_ratio"), 1.0);
        let base_ir_flow = parse_cfg_float_val(ctx.project_settings.get("ironing_flow"), 12.0);
        let base_ir_spd = parse_cfg_float_val(ctx.project_settings.get("ironing_speed"), 35.0);
        let base_ir_sp = parse_cfg_float_val(ctx.project_settings.get("ironing_spacing"), 0.15);
        let base_ir_ins = parse_cfg_float_val(ctx.project_settings.get("ironing_inset"), 0.21);
        let base_lh = parse_cfg_float_val(ctx.project_settings.get("layer_height"), 0.20);
        let base_wt = parse_cfg_float_val(ctx.project_settings.get("top_surface_line_width"), 0.42);
        let base_tl = parse_cfg_float_val(ctx.project_settings.get("top_shell_layers"), 5.0)
            .round()
            .max(0.0) as usize;
        let base_tt = parse_cfg_float_val(ctx.project_settings.get("top_shell_thickness"), 0.0);
        let base_rho =
            parse_cfg_density_val(ctx.project_settings.get("sparse_infill_density"), 0.20);
        let fil_types: Vec<String> = match ctx.project_settings.get("filament_type") {
            Some(Value::Array(arr)) => arr.iter().map(|v| cfg_val_str(Some(v))).collect(),
            Some(v) => vec![cfg_val_str(Some(v))],
            None => Vec::new(),
        };

        if !(IRN_SPEED_RANGE_MM_S.0..=IRN_SPEED_RANGE_MM_S.1).contains(&base_ir_spd) {
            failures.push(format!(
                "IRN-02: ironing_speed={base_ir_spd:.1} mm/s 越出热滞留安全窗 {IRN_SPEED_RANGE_MM_S:?}"
            ));
        }
        if !(IRN_SPACING_RANGE_MM.0..=IRN_SPACING_RANGE_MM.1).contains(&base_ir_sp) {
            failures.push(format!(
                "IRN-02: ironing_spacing={base_ir_sp:.3} mm 越出安全窗 {IRN_SPACING_RANGE_MM:?}"
            ));
        }
        if !(IRN_INSET_RANGE_MM.0..=IRN_INSET_RANGE_MM.1).contains(&base_ir_ins) {
            failures.push(format!(
                "IRN-02: ironing_inset={base_ir_ins:.3} mm 越出安全窗 {IRN_INSET_RANGE_MM:?}"
            ));
        }
        if !(IRN_FLOW_RANGE_NEAT_PCT.0..=IRN_FLOW_RANGE_NEAT_PCT.1).contains(&base_ir_flow) {
            failures.push(format!(
                "IRN-02: ironing_flow={base_ir_flow:.1}% 越出微沟槽填补窗 {IRN_FLOW_RANGE_NEAT_PCT:?}%"
            ));
        }

        for (lscope, lkey, lval) in &local_overrides {
            if lkey == "ironing_pattern" {
                let low = lval.to_ascii_lowercase();
                if !VALID_IRONING_PATTERNS.contains(&low.as_str()) {
                    failures.push(format!(
                        "IRN-02: {lscope} {lkey}={lval:?} 非合法枚举 {VALID_IRONING_PATTERNS:?}"
                    ));
                }
                continue;
            }
            let fv_l = parse_cfg_float_str(lval, -1.0);
            match lkey.as_str() {
                "ironing_speed"
                    if !(IRN_SPEED_RANGE_MM_S.0..=IRN_SPEED_RANGE_MM_S.1).contains(&fv_l) =>
                {
                    failures.push(format!(
                        "IRN-02: {lscope} ironing_speed={lval:?} 越出安全窗 {IRN_SPEED_RANGE_MM_S:?}"
                    ));
                }
                "ironing_spacing"
                    if !(IRN_SPACING_RANGE_MM.0..=IRN_SPACING_RANGE_MM.1).contains(&fv_l) =>
                {
                    failures.push(format!(
                        "IRN-02: {lscope} ironing_spacing={lval:?} 越出安全窗 {IRN_SPACING_RANGE_MM:?}"
                    ));
                }
                "ironing_inset"
                    if !(IRN_INSET_RANGE_MM.0..=IRN_INSET_RANGE_MM.1).contains(&fv_l) =>
                {
                    failures.push(format!(
                        "IRN-02: {lscope} ironing_inset={lval:?} 越出安全窗 {IRN_INSET_RANGE_MM:?}"
                    ));
                }
                "ironing_flow"
                    if !(IRN_FLOW_RANGE_NEAT_PCT.0..=IRN_FLOW_RANGE_NEAT_PCT.1).contains(&fv_l) =>
                {
                    failures.push(format!(
                        "IRN-02: {lscope} ironing_flow={lval:?} 越出安全窗 {IRN_FLOW_RANGE_NEAT_PCT:?}%"
                    ));
                }
                _ => {}
            }
        }

        let per_obj_failures: Vec<Vec<String>> = active_obj_ids
            .par_iter()
            .map(|&oid| {
                let mut local_failures = Vec::new();
                let obj = ctx.model_settings.objects.get(&oid);
                let oname = obj
                    .map(|o| o.name.clone())
                    .unwrap_or_else(|| format!("object_{oid}"));
                let ometa = obj.map(|o| &o.own_meta);
                let eff_pat = ometa
                    .and_then(|m| m.get("top_surface_pattern"))
                    .map(|s| s.trim().to_ascii_lowercase())
                    .unwrap_or_else(|| base_top_pat.clone());
                if eff_pat != BASELINE_TOP_SURFACE_PATTERN {
                    local_failures.push(format!(
                        "IRN-01: object_id={oid} ({oname:?}) 开启熨烫时严禁使用 top_surface_pattern={eff_pat:?}, 必须锁 'monotonic'"
                    ));
                }
                let global_fuzzy =
                    cfg_val_str(ctx.project_settings.get("fuzzy_skin")).to_ascii_lowercase();
                let eff_fuzzy = ometa
                    .and_then(|m| m.get("fuzzy_skin"))
                    .map(|s| s.trim().to_ascii_lowercase())
                    .unwrap_or(global_fuzzy);
                if !eff_fuzzy.is_empty() && eff_fuzzy != "none" {
                    local_failures.push(format!(
                        "IRN-01: object_id={oid} ({oname:?}) 开启熨烫与 fuzzy_skin={eff_fuzzy:?} 冲突"
                    ));
                }

                let eff_tf = ometa
                    .and_then(|m| m.get("top_solid_infill_flow_ratio"))
                    .map(|s| parse_cfg_float_str(s.split(',').next().unwrap_or(s), base_top_flow))
                    .unwrap_or(base_top_flow);
                if eff_tf > IRN_MAX_TOP_SOLID_FLOW_RATIO + 1e-6 {
                    local_failures.push(format!(
                        "IRN-02: object_id={oid} ({oname:?}) 开启熨烫时 top_solid_infill_flow_ratio={eff_tf:.3} > 1.00 (防先过挤鼓包再被熨烫铲料)"
                    ));
                }

                let ext_idx = ometa
                    .and_then(|m| m.get("extruder"))
                    .map(|s| parse_cfg_float_str(s, 1.0).round().max(1.0) as usize)
                    .unwrap_or(1)
                    - 1;
                let mat_str = fil_types
                    .get(ext_idx)
                    .or_else(|| fil_types.first())
                    .map(|s| s.as_str())
                    .unwrap_or("PETG");
                let lh = ometa
                    .and_then(|m| m.get("layer_height"))
                    .map(|s| parse_cfg_float_str(s, base_lh))
                    .unwrap_or(base_lh);
                let wt = ometa
                    .and_then(|m| m.get("top_surface_line_width"))
                    .map(|s| parse_cfg_float_str(s, base_wt))
                    .unwrap_or(base_wt);
                let rho = ometa
                    .and_then(|m| m.get("sparse_infill_density"))
                    .map(|s| parse_cfg_density_str(s, base_rho))
                    .unwrap_or(base_rho);
                let o_tl = ometa
                    .and_then(|m| m.get("top_shell_layers"))
                    .map(|s| parse_cfg_float_str(s, base_tl as f64).round().max(0.0) as usize)
                    .unwrap_or(base_tl);
                let o_tt = ometa
                    .and_then(|m| m.get("top_shell_thickness"))
                    .map(|s| parse_cfg_float_str(s, base_tt))
                    .unwrap_or(base_tt);
                let eff_tt = if o_tl == 0 {
                    0.0
                } else {
                    ((o_tl as f64) * lh).max(o_tt)
                };
                let eff_sp = ometa
                    .and_then(|m| m.get("ironing_spacing"))
                    .map(|s| parse_cfg_float_str(s, base_ir_sp))
                    .unwrap_or(base_ir_sp);

                if let Some(mesh) = ctx.object_world_meshes.get(&oid)
                    && let Ok(topo) = analyze_top_surface_regions_core(
                        &mesh.verts,
                        &mesh.tris,
                        z_tol_mm,
                        wt,
                        min_region_area_mm2,
                    )
                {
                    let (top_area, min_w, multi_ok) = if topo.regions.is_empty() {
                        (0.0, 0.0, false)
                    } else {
                        let top_z = topo
                            .regions
                            .iter()
                            .map(|r| r.z_mm)
                            .fold(f64::NEG_INFINITY, f64::max);
                        let topmost: Vec<_> = topo
                            .regions
                            .iter()
                            .filter(|r| (r.z_mm - top_z).abs() <= z_tol_mm + 1e-6)
                            .collect();
                        let ta: f64 = topmost.iter().map(|r| r.area_mm2).sum();
                        let mw = topmost
                            .iter()
                            .map(|r| r.characteristic_width_mm)
                            .fold(f64::INFINITY, f64::min);
                        let mo = topo.regions.len() > 1
                            && topo
                                .regions
                                .iter()
                                .all(|r| r.characteristic_width_mm >= IRN_MIN_FEATURE_WIDTH_MM);
                        (ta, if mw.is_finite() { mw } else { 0.0 }, mo)
                    };
                    if let Ok(dec) = solve_ironing_decision_budget(
                        scenario,
                        mat_str,
                        top_area,
                        min_w,
                        topo.eligible_narrow_ring_area_ratio,
                        eff_tt,
                        rho,
                        lh,
                        wt,
                        eff_sp,
                        !eff_fuzzy.is_empty() && eff_fuzzy != "none",
                        &eff_pat,
                        multi_ok,
                        false,
                    ) && (dec.i0_blocked || !dec.ironing_allowed)
                    {
                        let reasons = if dec.i0_block_reasons.is_empty() {
                            dec.rationale
                        } else {
                            dec.i0_block_reasons.join("; ")
                        };
                        local_failures.push(format!(
                            "IRN-03: object_id={oid} ({oname:?}) 触发熨烫场景/I0 禁止 (scenario={scenario:?}): {reasons}"
                        ));
                    }
                }
                local_failures
            })
            .collect();
        for lf in per_obj_failures {
            failures.extend(lf);
        }
    }

    let passed = failures.is_empty();
    IroningCarrierAuditReport {
        passed,
        failures,
        warnings,
        ironing_active_scopes: active_scopes,
        global_ironing_type: global_iron,
        process_ironing_type: proc_iron,
        provisional_pending_s7_physical: true,
        audited_object_ids,
    }
}

#[cfg(test)]
mod split_ring_surface_tests {
    use super::*;

    fn make_split_c_ring_top_mesh(
        r_in: f64,
        r_out: f64,
        z_top: f64,
        n_seg: usize,
    ) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
        // 350° split C-ring (10° slit at 12 o'clock) flat top face at z = z_top
        let a0 = 5.0_f64.to_radians();
        let a1 = 355.0_f64.to_radians();
        let mut verts = Vec::new();
        let mut tris = Vec::new();
        for i in 0..=n_seg {
            let a = a0 + (a1 - a0) * (i as f64 / n_seg as f64);
            verts.push([r_in * a.cos(), r_in * a.sin(), z_top]);
            verts.push([r_out * a.cos(), r_out * a.sin(), z_top]);
        }
        for i in 0..n_seg {
            let i0 = (2 * i) as u32;
            let o0 = (2 * i + 1) as u32;
            let i1 = (2 * (i + 1)) as u32;
            let o1 = (2 * (i + 1) + 1) as u32;
            // Upward normal (+Z)
            tris.push([i0, o0, o1]);
            tris.push([i0, o1, i1]);
        }
        (verts, tris)
    }

    fn make_rect_frame_top_mesh(
        size: f64,
        wall: f64,
        z_top: f64,
    ) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
        // Open U-shaped thin rectangular frame (hole_count == 0, straight walls)
        let h = size * 0.5;
        let hi = h - wall;
        // Build 3 straight strips (left, bottom, right) forming a thin U-frame
        let rects = [(-h, -h, -hi, h), (-hi, -h, hi, -hi), (hi, -h, h, h)];
        let mut verts = Vec::new();
        let mut tris = Vec::new();
        for (x0, y0, x1, y1) in rects {
            let b = verts.len() as u32;
            verts.push([x0, y0, z_top]);
            verts.push([x1, y0, z_top]);
            verts.push([x1, y1, z_top]);
            verts.push([x0, y1, z_top]);
            tris.push([b, b + 1, b + 2]);
            tris.push([b, b + 2, b + 3]);
        }
        (verts, tris)
    }

    #[test]
    fn split_c_ring_classifies_as_r1_split_and_recommends_concentric() {
        let (verts, tris) = make_split_c_ring_top_mesh(37.2, 40.3, 10.2, 90);
        let rep = solve_top_surface_pattern_for_mesh(
            &verts, &tris, 0.05, 0.42, 20.0, 0.45, 0.50, 12, 0.20, 1.2, 0.15, 0.45, false,
        )
        .expect("split C-ring budget");
        assert_eq!(rep.region_class, REGION_CLASS_R1_SPLIT);
        assert_eq!(rep.recommended_pattern, "concentric");
        assert!(rep.allowed_patterns.iter().any(|p| p == "concentric"));
    }

    #[test]
    fn straight_rectangular_frame_stays_m1_monotonic() {
        let (verts, tris) = make_rect_frame_top_mesh(60.0, 2.5, 10.0);
        let rep = solve_top_surface_pattern_for_mesh(
            &verts, &tris, 0.05, 0.42, 20.0, 0.45, 0.50, 6, 0.20, 1.2, 0.15, 0.45, false,
        )
        .expect("rect frame budget");
        assert_eq!(rep.region_class, REGION_CLASS_M1);
        assert_eq!(rep.recommended_pattern, "monotonic");
    }

    fn make_closed_annulus_top_mesh(
        r_in: f64,
        r_out: f64,
        z_top: f64,
        n_seg: usize,
    ) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
        let mut verts = Vec::with_capacity(n_seg * 2);
        let mut tris = Vec::with_capacity(n_seg * 2);
        for i in 0..n_seg {
            let a = (2.0 * std::f64::consts::PI) * (i as f64 / n_seg as f64);
            verts.push([r_in * a.cos(), r_in * a.sin(), z_top]);
            verts.push([r_out * a.cos(), r_out * a.sin(), z_top]);
        }
        for i in 0..n_seg {
            let nxt = (i + 1) % n_seg;
            let i0 = (2 * i) as u32;
            let o0 = (2 * i + 1) as u32;
            let i1 = (2 * nxt) as u32;
            let o1 = (2 * nxt + 1) as u32;
            tris.push([i0, o0, o1]);
            tris.push([i0, o1, i1]);
        }
        (verts, tris)
    }

    #[test]
    fn wall_consumed_annulus_classifies_as_r1_and_recommends_concentric() {
        // Mirrors trigger_dial_nut shoulder (r_in=8.45, r_out=12.72, w_ring=4.27, w_core=3.43 > 8*0.42)
        // with wall_loops=10 collapsing remaining Top surface channel to a narrow slit.
        let (verts, tris) = make_closed_annulus_top_mesh(8.45, 12.72, 10.65, 128);
        let rep = solve_top_surface_pattern_for_mesh(
            &verts, &tris, 0.05, 0.42, 20.0, 0.45, 0.50, 10, 0.20, 1.2, 0.15, 0.45, false,
        )
        .expect("wall-consumed annulus budget");
        assert_eq!(rep.region_class, REGION_CLASS_R1);
        assert_eq!(rep.recommended_pattern, "concentric");
        assert!(rep.allowed_patterns.iter().any(|p| p == "concentric"));
    }

    #[test]
    fn wide_annulus_with_normal_walls_stays_m1_monotonic() {
        let (verts, tris) = make_closed_annulus_top_mesh(8.0, 20.0, 10.0, 128);
        let rep = solve_top_surface_pattern_for_mesh(
            &verts, &tris, 0.05, 0.42, 20.0, 0.45, 0.50, 4, 0.20, 1.2, 0.15, 0.45, false,
        )
        .expect("wide annulus budget");
        assert_eq!(rep.region_class, REGION_CLASS_M1);
        assert_eq!(rep.recommended_pattern, "monotonic");
    }

    #[test]
    fn annulus_wall_closure_detects_two_start_thread_crescent_and_stops_when_closed() {
        let n_seg = 128usize;
        let mut verts = Vec::with_capacity(n_seg * 4);
        let mut tris = Vec::with_capacity(n_seg * 4);
        for &z in &[10.0_f64, 10.65_f64] {
            for i in 0..n_seg {
                let a = (2.0 * std::f64::consts::PI) * (i as f64 / n_seg as f64);
                let r_in = 5.75 + 0.30 * (2.0 * a).cos();
                verts.push([r_in * a.cos(), r_in * a.sin(), z]);
                verts.push([12.72 * a.cos(), 12.72 * a.sin(), z]);
            }
        }
        let top_off = (n_seg * 2) as u32;
        for i in 0..n_seg {
            let nxt = (i + 1) % n_seg;
            let bi0 = (2 * i) as u32;
            let bo0 = (2 * i + 1) as u32;
            let bi1 = (2 * nxt) as u32;
            let bo1 = (2 * nxt + 1) as u32;
            let ti0 = top_off + bi0;
            let to0 = top_off + bo0;
            let ti1 = top_off + bi1;
            let to1 = top_off + bo1;
            tris.push([bi0, ti1, ti0]);
            tris.push([bi0, bi1, ti1]);
            tris.push([bo0, to0, to1]);
            tris.push([bo0, to1, bo1]);
        }

        let adv = solve_annulus_wall_closure_loops(
            &verts, &tris, 10.65, 12.72, 10, 0.38, 0.36, 0.12, 0.42,
        )
        .expect("should detect near-closure crescent sliver");
        assert!(adv.bore_radial_spread_mm >= 0.55);
        assert!(adv.leftover_sliver_mm >= 0.40);
        assert_eq!(adv.recommended_wall_loops, 12);

        assert!(
            solve_annulus_wall_closure_loops(
                &verts, &tris, 10.65, 12.72, 12, 0.38, 0.36, 0.12, 0.42,
            )
            .is_none()
        );
    }
}
