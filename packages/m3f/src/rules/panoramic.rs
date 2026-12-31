//! Panoramic 3MF v2 static audit pillars:
//! - `BYOBJ-01..02`: by-object print sequence gantry/head collision & order
//! - `PLW-01`: pillowing sparse-infill cell span vs top-shell thickness budget
//! - `MMU-01..03`: multi-material polymer compatibility, flush matrix, prime tower slenderness
//! - `SUP-01..03`: enabled support same-material vs dissimilar interface Z-gap & layers
//! - `ARC-01..02`: Arachne thin-wall physical window & vertical shell thickness
//! - `TML-01`: smooth timelapse oozing guard for high-stickiness materials
//! - `STR-03b`: infill combination & infill anchor max
//! - `SMF-01`: seam gap & small-area infill flow compensation
//! - `VFA-01`: CoreXY 2GT stepper resonance advisory band
//! - `EFC-01`: bottom-chamfer/small-hole driven elephant-foot compensation tree
//! - `WRP-05`: draft shield advisory for high-shrink materials in non-sealed enclosure
//! - `SCARF-CF-01`: CF full inheritance chain scarf start clearance >= 24 um
//! - `OHC-05`: 30..60 deg overhang face cooling speed coupling (`overhang_2_4_speed <= 25`)
//! - `AST-07`: high-stickiness `retraction_minimum_travel` & `retract_lift_above`

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::archive::context::ThreeMFArchiveContext;
use crate::geometry::geom_common::{cross3, norm3, sub3};
use crate::physics::airflow::{
    FIRST_X_LAYER_AUX_FAN_MAX_PCT, LEFT_AUX_OUTLET_SAFE_CLEARANCE_MM,
    classify_airflow_polymer_family, is_high_temp_chamber_material, is_low_tg_cooling_material,
};
use crate::physics::materials::{MetalStickiness, classify_material_metal_stickiness};
use crate::physics::round_n;
use crate::rules::fix_actions::{FixAction, build_fix_actions};
use crate::rules::stock_catalog::{as_list_exact, value_to_trimmed_string};

pub const MMU_MAX_SAFE_NOZZLE_TEMP_SPREAD_C: f64 = 40.0;
pub const MMU_MIN_FLUSH_INCOMPATIBLE_MM3: f64 = 500.0;
pub const MMU_MIN_FLUSH_SAME_FAMILY_MM3: f64 = 150.0;
pub const MMU_MAX_PRIME_TOWER_SLENDERNESS: f64 = 5.0;
pub const MMU_MIN_PRIME_TOWER_WIDTH_MM: f64 = 20.0;

pub const SUP_SAME_MAT_Z_RATIO_WINDOW: (f64, f64) = (0.75, 1.35);
pub const SUP_MIN_INTERFACE_TOP_LAYERS: f64 = 2.0;
pub const SUP_MAX_INTERFACE_SPACING_MM: f64 = 0.25;

pub const ARC_MIN_BEAD_WIDTH_CF_PCT: f64 = 65.0;
pub const ARC_MIN_BEAD_WIDTH_NEAT_PCT: f64 = 60.0;
pub const ARC_MIN_FEATURE_SIZE_RANGE_PCT: (f64, f64) = (10.0, 50.0);
pub const ARC_WALL_TRANSITION_ANGLE_RANGE_DEG: (f64, f64) = (10.0, 60.0);

pub const COREXY_2GT_VFA_BAND_MM_S: (f64, f64) = (45.0, 55.0);
pub const PA_K_WINDOW_RIGID: (f64, f64) = (0.008, 0.060);
pub const PA_K_WINDOW_ELASTOMER: (f64, f64) = (0.040, 0.160);
pub const HULL_LINE_LAYER_TIME_JUMP_RATIO: f64 = 3.0;

fn infill_cell_span_factor(pat: &str) -> f64 {
    match pat {
        "rectilinear" | "alignedrectilinear" | "grid" => 1.00,
        "triangles" | "gyroid" => 1.15,
        "crosshatch" => 1.20,
        "honeycomb" => 1.25,
        "3dhoneycomb" => 1.30,
        "cubic" => 1.35,
        "adaptivecubic" | "supportcubic" => 1.45,
        "lightning" => 2.50,
        _ => 1.20,
    }
}

fn is_incompatible_polymer_pair(a: &str, b: &str) -> bool {
    let (x, y) = if a <= b { (a, b) } else { (b, a) };
    matches!(
        (x, y),
        ("PETG", "PLA")
            | ("ABS", "PLA")
            | ("ASA", "PLA")
            | ("PA", "PLA")
            | ("ABS", "PETG")
            | ("ASA", "PETG")
            | ("PA", "PETG")
            | ("ABS", "TPU")
            | ("PA", "TPU")
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PillowingBudget {
    pub infill_pattern: String,
    pub infill_density_pct: f64,
    pub infill_line_width_mm: f64,
    pub layer_height_mm: f64,
    pub effective_cell_span_mm: f64,
    pub min_top_shell_layers: usize,
    pub min_top_shell_thickness_mm: f64,
    pub passed: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ElephantFootDecision {
    pub has_cad_bottom_chamfer: bool,
    pub has_small_bottom_hole: bool,
    pub recommended_efc_mm: f64,
    pub allowed_efc_window_mm: (f64, f64),
    pub rationale: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PanoramicStaticReport {
    pub passed: bool,
    pub failures: Vec<String>,
    pub warnings: Vec<String>,
    pub fix_actions: Vec<FixAction>,
    pub pillowing: Option<PillowingBudget>,
    pub elephant_foot_decisions: BTreeMap<i64, ElephantFootDecision>,
    pub checked_gates: Vec<String>,
    #[serde(default)]
    pub audited_object_ids: BTreeSet<i64>,
}

fn parse_f_val(val: Option<&Value>) -> Option<f64> {
    let v = val?;
    match v {
        Value::Null | Value::Bool(_) => None,
        Value::Number(n) => {
            let f = n.as_f64()?;
            if f.is_finite() { Some(f) } else { None }
        }
        Value::Array(arr) => parse_f_val(arr.first()),
        Value::String(s) => parse_f_str(s),
        _ => None,
    }
}

fn parse_f_str(raw: &str) -> Option<f64> {
    let s = raw.trim().trim_end_matches('%').trim();
    if s.is_empty() || s.eq_ignore_ascii_case("nil") {
        return None;
    }
    let fv: f64 = s.parse().ok()?;
    if fv.is_finite() { Some(fv) } else { None }
}

fn norm_polymer_family(raw: &str) -> &'static str {
    let u = raw.trim().to_uppercase();
    if u.contains("TPU") || u.contains("TPE") {
        return "TPU";
    }
    if u.contains("PETG") || u.contains("PCTG") {
        return "PETG";
    }
    if u.contains("PLA") {
        return "PLA";
    }
    if u.contains("ASA") {
        return "ASA";
    }
    if u.contains("ABS") {
        return "ABS";
    }
    if u.contains("PA") || u.contains("NYLON") {
        return "PA";
    }
    if u.contains("PC") {
        return "PC";
    }
    if u.contains("SUPPORT") || u.contains("PVA") || u.contains("BVOH") || u.contains("HIPS") {
        return "SUPPORT";
    }
    "UNKNOWN"
}

fn is_fiber_material(raw: &str) -> bool {
    let u = raw.to_uppercase();
    u.contains("-CF")
        || u.contains("_CF")
        || u.contains(" CF")
        || u.contains("-GF")
        || u.contains("_GF")
}

fn is_truthy_str(s: &str) -> bool {
    let low = s.trim().to_ascii_lowercase();
    low == "1" || low == "true"
}

fn is_truthy_val(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64() == Some(1),
        Some(Value::String(s)) => is_truthy_str(s),
        _ => false,
    }
}

pub fn solve_pillowing_top_shell_budget(
    infill_density_pct: f64,
    infill_pattern: &str,
    infill_line_width_mm: f64,
    layer_height_mm: f64,
    actual_top_shell_layers: Option<usize>,
    actual_top_shell_thickness_mm: Option<f64>,
    material_id: &str,
) -> PillowingBudget {
    let rho = (infill_density_pct / 100.0).clamp(0.01, 1.0);
    let pat = {
        let s = infill_pattern.trim().to_ascii_lowercase();
        if s.is_empty() {
            "gyroid".to_string()
        } else {
            s
        }
    };
    let kappa = infill_cell_span_factor(&pat);
    let w_inf = infill_line_width_mm.max(0.20);
    let h = layer_height_mm.max(0.06);

    let (l_cell, n_min, t_min) = if rho >= 0.99 {
        (0.0, 3usize, round_n((3.0 * h).max(0.60), 3))
    } else {
        let lc = round_n((w_inf / rho) * kappa, 3);
        let stick = classify_material_metal_stickiness(material_id);
        let k_mat = if stick == MetalStickiness::High {
            1.10
        } else {
            1.00
        };
        let t_raw = ((0.60 + 0.12 * (lc - 2.0).max(0.0)) * k_mat).min(1.80);
        let n = ((t_raw / h - 1e-9).ceil() as usize).max(3);
        let tm = round_n((n as f64 * h).max(0.60), 3);
        (lc, n, tm)
    };

    let mut passed = true;
    let mut reasons = Vec::new();
    if let Some(act_l) = actual_top_shell_layers
        && act_l < n_min
    {
        let eff_t = (act_l as f64 * h).max(actual_top_shell_thickness_mm.unwrap_or(0.0));
        if eff_t < t_min - 0.04 {
            passed = false;
            reasons.push(format!(
                "顶壳层数 {act_l} (有效厚 {eff_t:.2} mm) < 胞元跨距 L_cell={l_cell:.2} mm 所需下限 {n_min} 层 / {t_min:.2} mm (易起枕头包/针孔)"
            ));
        }
    }

    let reason = if reasons.is_empty() {
        format!("OK (L_cell={l_cell:.2} mm -> 需 >= {n_min} 层 / {t_min:.2} mm)")
    } else {
        reasons.join("; ")
    };

    PillowingBudget {
        infill_pattern: pat,
        infill_density_pct: round_n(rho * 100.0, 2),
        infill_line_width_mm: w_inf,
        layer_height_mm: h,
        effective_cell_span_mm: l_cell,
        min_top_shell_layers: n_min,
        min_top_shell_thickness_mm: t_min,
        passed,
        reason,
    }
}

pub fn solve_elephant_foot_decision(
    verts: &[[f64; 3]],
    faces: &[[u32; 3]],
    layer_height_mm: f64,
    z_band_mm: f64,
) -> ElephantFootDecision {
    let mut has_chamfer = false;
    let mut has_small_hole = false;

    if !verts.is_empty() && !faces.is_empty() {
        let mut chamfer_area2 = 0.0_f64;
        let mut bed_area2 = 0.0_f64;
        let mut bed_x_min = f64::INFINITY;
        let mut bed_x_max = f64::NEG_INFINITY;
        let mut bed_y_min = f64::INFINITY;
        let mut bed_y_max = f64::NEG_INFINITY;
        let mut any_bed = false;
        let mut vert_low_centroids: Vec<[f64; 2]> = Vec::new();

        for &[i0, i1, i2] in faces {
            let (Some(&a), Some(&b), Some(&c)) = (
                verts.get(i0 as usize),
                verts.get(i1 as usize),
                verts.get(i2 as usize),
            ) else {
                continue;
            };
            let z_min_tri = a[2].min(b[2]).min(c[2]);
            let z_max_tri = a[2].max(b[2]).max(c[2]);
            let cr = cross3(sub3(b, a), sub3(c, a));
            let area2 = norm3(cr);
            if area2 <= 1e-9 {
                continue;
            }
            let nz = cr[2] / area2;
            if z_min_tri <= 0.15 && z_max_tri <= z_band_mm + 0.35 && (-0.86..=-0.45).contains(&nz) {
                chamfer_area2 += area2;
            }
            if z_max_tri <= 0.08 && nz <= -0.95 {
                any_bed = true;
                bed_area2 += area2;
                for p in [a, b, c] {
                    bed_x_min = bed_x_min.min(p[0]);
                    bed_x_max = bed_x_max.max(p[0]);
                    bed_y_min = bed_y_min.min(p[1]);
                    bed_y_max = bed_y_max.max(p[1]);
                }
            }
            if z_min_tri <= 0.12 && nz.abs() <= 0.15 {
                vert_low_centroids.push([(a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0]);
            }
        }
        has_chamfer = 0.5 * chamfer_area2 >= 3.0;

        if any_bed && !vert_low_centroids.is_empty() {
            let bed_area = 0.5 * bed_area2;
            let dx = bed_x_max - bed_x_min;
            let dy = bed_y_max - bed_y_min;
            let bbox_area = (dx * dy).max(1e-6);
            if bed_area < 0.88 * bbox_area && dx.min(dy) >= 8.0 {
                let cx = 0.5 * (bed_x_min + bed_x_max);
                let cy = 0.5 * (bed_y_min + bed_y_max);
                let mut r_est: Vec<f64> = Vec::new();
                for &[vx, vy] in &vert_low_centroids {
                    let dist_edge = (vx - bed_x_min)
                        .abs()
                        .min((bed_x_max - vx).abs())
                        .min((vy - bed_y_min).abs().min((bed_y_max - vy).abs()));
                    if dist_edge > 1.5 {
                        r_est.push((vx - cx).hypot(vy - cy));
                    }
                }
                if r_est.len() >= 8 {
                    r_est.sort_by(f64::total_cmp);
                    let mid = r_est.len() / 2;
                    let med = if r_est.len() % 2 == 1 {
                        r_est[mid]
                    } else {
                        0.5 * (r_est[mid - 1] + r_est[mid])
                    };
                    if med <= 6.0 {
                        has_small_hole = true;
                    }
                }
            }
        }
    }

    if has_chamfer || has_small_hole {
        let mut why = Vec::new();
        if has_chamfer {
            why.push("CAD 底缘已建 45° 倒角");
        }
        if has_small_hole {
            why.push("贴床含小内凹孔");
        }
        return ElephantFootDecision {
            has_cad_bottom_chamfer: has_chamfer,
            has_small_bottom_hole: has_small_hole,
            recommended_efc_mm: 0.0,
            allowed_efc_window_mm: (0.0, 0.0),
            rationale: format!(
                "{}: 必须锁 elefant_foot_compensation=0.0 mm 防双重倒角悬空与第 2 层抽弦",
                why.join("+")
            ),
        };
    }

    let rec = round_n((0.75 * layer_height_mm).clamp(0.10, 0.15), 2);
    ElephantFootDecision {
        has_cad_bottom_chamfer: false,
        has_small_bottom_hole: false,
        recommended_efc_mm: rec,
        allowed_efc_window_mm: (0.0, 0.20),
        rationale: format!(
            "外部 90° 无倒角直底: 允许 elefant_foot_compensation ∈ [0.0, 0.20] mm (推荐 {rec} mm 消除底缘装配过盈)"
        ),
    }
}

fn dedup_preserve(items: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(items.len());
    for s in items {
        if seen.insert(s.clone()) {
            out.push(s);
        }
    }
    out
}

fn merge_ps_with_str_map(
    ps: &BTreeMap<String, Value>,
    base_o: Option<&BTreeMap<String, String>>,
    local: &BTreeMap<String, String>,
) -> BTreeMap<String, Value> {
    let mut merged = ps.clone();
    if let Some(bo) = base_o {
        for (k, v) in bo {
            merged.insert(k.clone(), Value::String(v.clone()));
        }
    }
    for (k, v) in local {
        merged.insert(k.clone(), Value::String(v.clone()));
    }
    merged
}

pub fn audit_panoramic_3mf_static(
    ctx: &ThreeMFArchiveContext,
    enclosure_state: Option<&str>,
    strict_cad_bottom_chamfer_efc: bool,
) -> PanoramicStaticReport {
    let mut failures: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut checked: Vec<String> = Vec::new();
    let mut efc_decisions: BTreeMap<i64, ElephantFootDecision> = BTreeMap::new();

    let ps = &ctx.project_settings;
    let fil_types = as_list_exact(ps.get("filament_type"));
    let fil_names = as_list_exact(ps.get("filament_settings_id"));
    let g_lh = parse_f_val(ps.get("layer_height")).unwrap_or(0.20);

    // Object extruder mapping
    let mut obj_extruder: BTreeMap<i64, usize> = BTreeMap::new();
    for (&oid, om) in &ctx.model_settings.objects {
        let ex = om
            .own_meta
            .get("extruder")
            .and_then(|s| parse_f_str(s))
            .map(|v| v.round() as i64)
            .filter(|&v| v >= 1)
            .unwrap_or(1) as usize;
        obj_extruder.insert(oid, ex);
    }

    let mut plate_objs: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    let mut plate_extruders: BTreeMap<i64, BTreeSet<usize>> = BTreeMap::new();
    for (&pid, pl) in &ctx.model_settings.plates {
        for &(oid, _inst) in &pl.object_instances {
            plate_objs.entry(pid).or_default().push(oid);
            let ex = obj_extruder.get(&oid).copied().unwrap_or(1);
            plate_extruders.entry(pid).or_default().insert(ex);
        }
    }
    if plate_objs.is_empty() && !ctx.model_settings.objects.is_empty() {
        let oids: Vec<i64> = ctx.model_settings.objects.keys().copied().collect();
        let exts: BTreeSet<usize> = oids
            .iter()
            .map(|o| obj_extruder.get(o).copied().unwrap_or(1))
            .collect();
        plate_objs.insert(1, oids);
        plate_extruders.insert(1, exts);
    }

    let mut used_extruders: Vec<usize> = plate_extruders
        .values()
        .flat_map(|s| s.iter().copied())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if used_extruders.is_empty() {
        used_extruders.push(1);
    }

    let n_fil = fil_types
        .len()
        .max(fil_names.len())
        .max(used_extruders.iter().copied().max().unwrap_or(1))
        .max(1);

    let slot_raw_slice = |raw_val: Option<&Value>, slot_1based: usize| -> Vec<String> {
        let lst = as_list_exact(raw_val);
        if lst.is_empty() {
            return Vec::new();
        }
        let stride = if lst.len() >= n_fil && lst.len().is_multiple_of(n_fil) {
            lst.len() / n_fil
        } else {
            1
        };
        let idx0 = slot_1based.saturating_sub(1);
        let start = idx0 * stride;
        if start < lst.len() {
            lst[start..(start + stride).min(lst.len())].to_vec()
        } else {
            lst[..stride.min(lst.len())].to_vec()
        }
    };

    let slot_is_cf = |slot_1based: usize| -> bool {
        let idx0 = slot_1based.saturating_sub(1);
        let t = fil_types.get(idx0).map(String::as_str).unwrap_or("");
        let n = fil_names.get(idx0).map(String::as_str).unwrap_or("");
        is_fiber_material(&format!("{t} {n}"))
    };

    let slot_mat_raw = |slot_1based: usize| -> String {
        let idx0 = slot_1based.saturating_sub(1);
        let t = fil_types.get(idx0).map(String::as_str).unwrap_or("PETG-CF");
        let n = fil_names.get(idx0).map(String::as_str).unwrap_or("");
        format!("{t} {n}").trim().to_string()
    };

    let primary_mat_raw = slot_mat_raw(used_extruders[0]);
    let has_cf_used = used_extruders.iter().any(|&ex| slot_is_cf(ex));
    let has_high_stick_used = used_extruders.iter().any(|&ex| {
        let ft = fil_types
            .get(ex.saturating_sub(1))
            .map(String::as_str)
            .unwrap_or("PETG-CF");
        classify_material_metal_stickiness(ft) == MetalStickiness::High
    });

    // Collect <part> scopes (excluding modifier/negative/support parts)
    let mut part_scopes: Vec<(String, i64, usize, &BTreeMap<String, String>)> = Vec::new();
    for (&oid, om) in &ctx.model_settings.objects {
        let o_ext = obj_extruder.get(&oid).copied().unwrap_or(1);
        for part in &om.parts {
            let st = part.subtype.trim().to_ascii_lowercase();
            if matches!(
                st.as_str(),
                "modifier_part" | "negative_part" | "support_blocker" | "support_enforcer"
            ) {
                continue;
            }
            if !part.meta.is_empty() {
                let eff_pex = part
                    .meta
                    .get("extruder")
                    .and_then(|s| parse_f_str(s))
                    .map(|v| v.round() as i64)
                    .filter(|&v| v >= 1)
                    .map(|v| v as usize)
                    .unwrap_or(o_ext);
                part_scopes.push((
                    format!("object:{oid}/part:{}", part.part_id),
                    oid,
                    eff_pex,
                    &part.meta,
                ));
            }
        }
    }

    // Collect LCR scopes
    type LcrScope<'a> = (String, Option<i64>, usize, &'a BTreeMap<String, String>);
    let mut lcr_scopes: Vec<LcrScope<'_>> = Vec::new();
    for (&bidx, ranges) in &ctx.layer_config_ranges {
        let mapped_oid = ctx.model_settings.ms_idx_to_oid.get(&bidx).copied();
        let base_ext = mapped_oid
            .and_then(|oid| obj_extruder.get(&oid).copied())
            .unwrap_or(used_extruders[0]);
        for rng in ranges {
            if !rng.options.is_empty() {
                let eff_rex = rng
                    .options
                    .get("extruder")
                    .and_then(|s| parse_f_str(s))
                    .map(|v| v.round() as i64)
                    .filter(|&v| v >= 1)
                    .map(|v| v as usize)
                    .unwrap_or(base_ext);
                lcr_scopes.push((
                    format!("LCR object[{bidx}][{},{}]", rng.min_z, rng.max_z),
                    mapped_oid,
                    eff_rex,
                    &rng.options,
                ));
            }
        }
    }

    let name_for = |oid: i64| -> String {
        ctx.model_settings
            .objects
            .get(&oid)
            .map(|o| o.name.clone())
            .unwrap_or_else(|| format!("{oid}"))
    };

    // ------------------------------------------------------------------
    // 1. BYOBJ-01..02
    // ------------------------------------------------------------------
    checked.push("BYOBJ-01..02".to_string());
    let pseq = ps
        .get("print_sequence")
        .map(value_to_trimmed_string)
        .unwrap_or_else(|| "by layer".to_string())
        .to_ascii_lowercase();
    if pseq == "by object" {
        if is_truthy_val(ps.get("enable_prime_tower")) {
            failures.push(
                "BYOBJ-02: print_sequence='by object' 严禁同时开启 enable_prime_tower='1' (擦料塔与逐件龙门净空冲突必撞机)".to_string(),
            );
        }
        let head_r = parse_f_val(ps.get("extruder_clearance_radius")).unwrap_or(45.0);
        let rod_h = parse_f_val(ps.get("extruder_clearance_height_to_rod")).unwrap_or(25.0);
        let lid_h = parse_f_val(ps.get("extruder_clearance_height_to_lid")).unwrap_or(150.0);

        type InstBbox = (usize, [f64; 3], [f64; 3]);
        let mut insts_by_oid: BTreeMap<i64, Vec<InstBbox>> = BTreeMap::new();
        for (inst_idx, oid_i, _oname, mesh) in &ctx.object_instance_meshes {
            if let Some((mn, mx)) = mesh.bbox() {
                insts_by_oid
                    .entry(*oid_i)
                    .or_default()
                    .push((*inst_idx, mn, mx));
            }
        }

        for (&pid, oids) in &plate_objs {
            if let Some(exts) = plate_extruders.get(&pid)
                && exts.len() >= 2
                && oids.len() > 1
            {
                warnings.push(format!(
                    "BYOBJ-02: 盘 {pid} 在 print_sequence='by object' 下含多耗材槽 {:?}, 换料易在件间拖丝碰撞",
                    exts.iter().copied().collect::<Vec<_>>()
                ));
            }
            let mut consumed: BTreeMap<i64, usize> = BTreeMap::new();
            let mut boxes: Vec<(String, f64, f64, f64, f64, f64)> = Vec::new();
            for &oid in oids {
                if let Some(ilist) = insts_by_oid.get(&oid) {
                    let c_i = *consumed.get(&oid).unwrap_or(&0);
                    if c_i < ilist.len() {
                        let (inst_idx, mn, mx) = ilist[c_i];
                        consumed.insert(oid, c_i + 1);
                        let label = if ilist.len() > 1 {
                            format!("{}#{inst_idx}", name_for(oid))
                        } else {
                            name_for(oid)
                        };
                        let height = mx[2] - mn[2];
                        boxes.push((label, mn[0], mx[0], mn[1], mx[1], height));
                    }
                }
            }
            if boxes.len() <= 1 {
                continue;
            }
            for idx_a in 0..boxes.len() {
                let (ref la, ax0, ax1, ay0, ay1, ah) = boxes[idx_a];
                if ah > lid_h + 1e-6 {
                    failures.push(format!(
                        "BYOBJ-02: 盘 {pid} 对象 {la:?} 高度 {ah:.1} mm > 顶盖净高 {lid_h} mm"
                    ));
                }
                if ah > rod_h + 1e-6 && idx_a + 1 < boxes.len() {
                    let lb_next = &boxes[idx_a + 1].0;
                    failures.push(format!(
                        "BYOBJ-02: 盘 {pid} 逐件打印龙门扫撞风险: 先打件 {la:?} (H={ah:.1} mm > 龙门杆高 {rod_h} mm) 之后仍排有后续打印件 {lb_next:?}, 打印后续件底层时 X 龙门杆必扫撞已打高件"
                    ));
                }
                for (lb, bx0, bx1, by0, by1, _bh) in &boxes[idx_a + 1..] {
                    let gap_x = (ax0 - bx1).max(bx0 - ax1).max(0.0);
                    let gap_y = (ay0 - by1).max(by0 - ay1).max(0.0);
                    let gap_xy = gap_x.hypot(gap_y);
                    if gap_xy < head_r - 1e-6 {
                        failures.push(format!(
                            "BYOBJ-01: 盘 {pid} 逐件打印对象 {la:?} 与 {lb:?} 水平净距 {gap_xy:.1} mm < 喷头护罩半径 {head_r} mm (必发生喷头撞件)"
                        ));
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // 2. PLW-01 Pillowing
    // ------------------------------------------------------------------
    checked.push("PLW-01".to_string());
    let rho_pct = parse_f_val(ps.get("sparse_infill_density")).unwrap_or(15.0);
    let inf_pat = ps
        .get("sparse_infill_pattern")
        .map(value_to_trimmed_string)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "gyroid".to_string())
        .to_ascii_lowercase();
    let inf_w = parse_f_val(ps.get("sparse_infill_line_width")).unwrap_or(0.45);
    let tl = parse_f_val(ps.get("top_shell_layers"))
        .map(|v| v.round().max(0.0) as usize)
        .unwrap_or(4);
    let tt = parse_f_val(ps.get("top_shell_thickness")).unwrap_or(0.0);

    let plw_rep = solve_pillowing_top_shell_budget(
        rho_pct,
        &inf_pat,
        inf_w,
        g_lh,
        Some(tl),
        Some(tt),
        &primary_mat_raw,
    );
    if !plw_rep.passed {
        failures.push(format!(
            "PLW-01: 全局顶壳与稀疏填充失配 ({})",
            plw_rep.reason
        ));
    }

    let plw_keys = [
        "sparse_infill_density",
        "sparse_infill_pattern",
        "top_shell_layers",
        "top_shell_thickness",
        "sparse_infill_line_width",
    ];
    let mut local_plw: Vec<(String, usize, &BTreeMap<String, String>)> = Vec::new();
    for (&oid, om) in &ctx.model_settings.objects {
        if plw_keys.iter().any(|k| om.own_meta.contains_key(*k)) {
            local_plw.push((
                format!("object:{oid}({})", name_for(oid)),
                obj_extruder.get(&oid).copied().unwrap_or(1),
                &om.own_meta,
            ));
        }
    }
    for &(ref lbl, _o, ex_p, pm) in &part_scopes {
        if plw_keys.iter().any(|k| pm.contains_key(*k)) {
            local_plw.push((lbl.clone(), ex_p, pm));
        }
    }
    for &(ref lbl, _o, ex_r, rm) in &lcr_scopes {
        if plw_keys.iter().any(|k| rm.contains_key(*k)) {
            local_plw.push((lbl.clone(), ex_r, rm));
        }
    }
    for (lbl, ex_l, lmap) in local_plw {
        let l_rho = lmap
            .get("sparse_infill_density")
            .and_then(|s| parse_f_str(s))
            .unwrap_or(rho_pct);
        let l_pat = lmap
            .get("sparse_infill_pattern")
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_else(|| inf_pat.clone());
        let l_iw = lmap
            .get("sparse_infill_line_width")
            .and_then(|s| parse_f_str(s))
            .unwrap_or(inf_w);
        let l_lh = lmap
            .get("layer_height")
            .and_then(|s| parse_f_str(s))
            .unwrap_or(g_lh);
        let l_tl = lmap
            .get("top_shell_layers")
            .and_then(|s| parse_f_str(s))
            .map(|v| v.round().max(0.0) as usize)
            .unwrap_or(tl);
        let l_tt = lmap
            .get("top_shell_thickness")
            .and_then(|s| parse_f_str(s))
            .unwrap_or(tt);
        let l_rep = solve_pillowing_top_shell_budget(
            l_rho,
            &l_pat,
            l_iw,
            l_lh,
            Some(l_tl),
            Some(l_tt),
            &slot_mat_raw(ex_l),
        );
        if !l_rep.passed {
            failures.push(format!(
                "PLW-01: {lbl} 顶壳与稀疏填充失配 ({})",
                l_rep.reason
            ));
        }
    }

    // ------------------------------------------------------------------
    // 3. MMU-01..03
    // ------------------------------------------------------------------
    checked.push("MMU-01..03".to_string());
    let flush_mult = parse_f_val(ps.get("flush_multiplier"))
        .filter(|&v| v > 0.0)
        .unwrap_or(1.0);
    for (&pid, exts) in &plate_extruders {
        if exts.len() < 2 {
            continue;
        }
        let ext_list: Vec<usize> = exts.iter().copied().collect();
        let fams: Vec<&'static str> = ext_list
            .iter()
            .map(|&e| {
                fil_types
                    .get(e.saturating_sub(1))
                    .map(|s| norm_polymer_family(s))
                    .unwrap_or("UNKNOWN")
            })
            .collect();
        let mut slot_temps: Vec<(usize, f64, &'static str)> = Vec::new();
        for (pos, &e) in ext_list.iter().enumerate() {
            for raw_t in slot_raw_slice(ps.get("nozzle_temperature"), e) {
                if let Some(tv) = parse_f_str(&raw_t)
                    && tv > 0.0
                {
                    slot_temps.push((e, tv, fams[pos]));
                }
            }
        }
        if slot_temps.len() >= 2 {
            let tmin = slot_temps.iter().map(|t| t.1).fold(f64::INFINITY, f64::min);
            let tmax = slot_temps
                .iter()
                .map(|t| t.1)
                .fold(f64::NEG_INFINITY, f64::max);
            if tmax - tmin > MMU_MAX_SAFE_NOZZLE_TEMP_SPREAD_C + 1e-6 {
                failures.push(format!(
                    "MMU-01: 盘 {pid} 多槽喷嘴温差 {tmax}-{tmin}={}°C > {MMU_MAX_SAFE_NOZZLE_TEMP_SPREAD_C}°C (高温换料段极易导致低温料热降解碳化堵头)",
                    tmax - tmin
                ));
            }
        }
        let mut has_incompat = false;
        let sup_if_fil = parse_f_val(ps.get("support_interface_filament"))
            .map(|v| v.round() as i64)
            .unwrap_or(0);
        for i_f in 0..fams.len() {
            for j_f in (i_f + 1)..fams.len() {
                if is_incompatible_polymer_pair(fams[i_f], fams[j_f]) {
                    has_incompat = true;
                    if sup_if_fil != ext_list[i_f] as i64 && sup_if_fil != ext_list[j_f] as i64 {
                        failures.push(format!(
                            "MMU-01: 盘 {pid} 混排化学不兼容高分子 {}+{} (槽 {}/{}) 且未声明为专用支撑界面料, 层间结合力接近 0 且 Prime Tower 易脆裂倒塌",
                            fams[i_f], fams[j_f], ext_list[i_f], ext_list[j_f]
                        ));
                    }
                }
            }
        }

        let fvm_nums: Vec<f64> = as_list_exact(ps.get("flush_volumes_matrix"))
            .iter()
            .filter_map(|s| parse_f_str(s))
            .collect();
        if !fvm_nums.is_empty() {
            let n_side = (fvm_nums.len() as f64).sqrt().round() as usize;
            if n_side * n_side == fvm_nums.len() {
                let min_req = if has_incompat {
                    MMU_MIN_FLUSH_INCOMPATIBLE_MM3
                } else {
                    MMU_MIN_FLUSH_SAME_FAMILY_MM3
                };
                for &ea in &ext_list {
                    for &eb in &ext_list {
                        if ea == eb || ea > n_side || eb > n_side || ea == 0 || eb == 0 {
                            continue;
                        }
                        let raw_m = fvm_nums[(ea - 1) * n_side + (eb - 1)];
                        let fv_eff = raw_m * flush_mult;
                        if fv_eff < min_req - 1e-6 {
                            failures.push(format!(
                                "MMU-02: 盘 {pid} 槽 {ea}->槽 {eb} 实际冲洗量 {fv_eff} mm³ (matrix={raw_m} × mult={flush_mult}) < 下限 {min_req} mm³ (冲洗不足致异质污染脆断/严重混色)"
                            ));
                        }
                    }
                }
            }
        } else if has_incompat {
            failures.push(format!(
                "MMU-02: 盘 {pid} 含不兼容高分子混盘但缺失 flush_volumes_matrix (fail-closed, 异质换料须显式声明 >= {MMU_MIN_FLUSH_INCOMPATIBLE_MM3} mm³ 冲洗矩阵)"
            ));
        }

        if is_truthy_val(ps.get("enable_prime_tower")) {
            let pt_w = parse_f_val(ps.get("prime_tower_width")).unwrap_or(35.0);
            if pt_w < MMU_MIN_PRIME_TOWER_WIDTH_MM - 1e-6 {
                failures.push(format!(
                    "MMU-03: 盘 {pid} prime_tower_width={pt_w} mm < {MMU_MIN_PRIME_TOWER_WIDTH_MM} mm 过窄易倒塌"
                ));
            }
            let plate_h_max = plate_objs
                .get(&pid)
                .map(|oids| {
                    oids.iter()
                        .filter_map(|o| ctx.object_bed_meshes.get(o))
                        .filter_map(|m| m.bbox().map(|(_, mx)| mx[2]))
                        .fold(0.0_f64, f64::max)
                })
                .unwrap_or(0.0);
            if plate_h_max > 0.0
                && (plate_h_max / pt_w.max(1.0)) > MMU_MAX_PRIME_TOWER_SLENDERNESS + 1e-6
            {
                failures.push(format!(
                    "MMU-03: 盘 {pid} 擦料塔高宽比 H/W={plate_h_max:.1}/{pt_w}={:.2} > {MMU_MAX_PRIME_TOWER_SLENDERNESS} (高瘦塔易在中途被撞倒)",
                    plate_h_max / pt_w
                ));
            }
        }
    }

    // ------------------------------------------------------------------
    // 4. SUP-01..03
    // ------------------------------------------------------------------
    checked.push("SUP-01..03".to_string());
    let mut audit_support_scope = |scope_lbl: &str,
                                   eff_map: &BTreeMap<String, Value>,
                                   slot_ex: usize,
                                   eff_lh: f64| {
        let sup_if_fil = parse_f_val(eff_map.get("support_interface_filament"))
            .map(|v| v.round() as i64)
            .unwrap_or(0);
        let mut is_dissimilar_if = false;
        if sup_if_fil >= 1 && ((sup_if_fil - 1) as usize) < fil_types.len() {
            let if_fam = norm_polymer_family(&fil_types[(sup_if_fil - 1) as usize]);
            let base_fam = fil_types
                .get(slot_ex.saturating_sub(1))
                .map(|s| norm_polymer_family(s))
                .unwrap_or("UNKNOWN");
            is_dissimilar_if =
                if_fam == "SUPPORT" || is_incompatible_polymer_pair(if_fam, base_fam);
        }
        if let Some(top_z) = parse_f_val(eff_map.get("support_top_z_distance")) {
            if is_dissimilar_if {
                if top_z > 0.05 + 1e-6 {
                    warnings.push(format!(
                            "SUP-01: {scope_lbl} 专用异质支撑界面料下 support_top_z_distance={top_z} mm 建议设为 0.0 mm 以获镜面支撑底"
                        ));
                }
            } else {
                let lo_z = round_n(SUP_SAME_MAT_Z_RATIO_WINDOW.0 * eff_lh, 3);
                let hi_z = round_n(SUP_SAME_MAT_Z_RATIO_WINDOW.1 * eff_lh, 3);
                if top_z < lo_z - 1e-6 || top_z > hi_z + 1e-6 {
                    failures.push(format!(
                            "SUP-01: {scope_lbl} 同料支撑 support_top_z_distance={top_z} mm 越出安全窗 [{lo_z}, {hi_z}] mm (H={eff_lh} mm; 过小焊死拆不掉, 过大底面塌丝)"
                        ));
                }
            }
        }
        if let Some(if_layers) = parse_f_val(eff_map.get("support_interface_top_layers"))
            && if_layers < SUP_MIN_INTERFACE_TOP_LAYERS - 1e-6
        {
            failures.push(format!(
                    "SUP-02: {scope_lbl} 启用支撑时 support_interface_top_layers={if_layers} < {SUP_MIN_INTERFACE_TOP_LAYERS} (界面过薄易粘连毛糙)"
                ));
        }
        if let Some(if_sp) = parse_f_val(eff_map.get("support_interface_spacing"))
            && if_sp > SUP_MAX_INTERFACE_SPACING_MM + 1e-6
        {
            failures.push(format!(
                    "SUP-02: {scope_lbl} 启用支撑时 support_interface_spacing={if_sp} mm > {SUP_MAX_INTERFACE_SPACING_MM} mm (界面疏漏致下垂)"
                ));
        }
        if is_truthy_val(eff_map.get("independent_support_layer_height")) {
            failures.push(format!(
                    "SUP-03: {scope_lbl} 严禁开启 independent_support_layer_height='1' (支撑与本体 Z 错层极易引发刮撞)"
                ));
        }
    };

    let sup_global = is_truthy_val(ps.get("enable_support"));
    if sup_global {
        audit_support_scope("全局", ps, used_extruders[0], g_lh);
    }
    for (&oid, om) in &ctx.model_settings.objects {
        let o_sup = om
            .own_meta
            .get("enable_support")
            .map(|s| is_truthy_str(s))
            .unwrap_or(sup_global);
        if o_sup
            && (!sup_global
                || om
                    .own_meta
                    .keys()
                    .any(|k| k.starts_with("support_") || k == "independent_support_layer_height"))
        {
            let merged = merge_ps_with_str_map(ps, None, &om.own_meta);
            let o_lh = om
                .own_meta
                .get("layer_height")
                .and_then(|s| parse_f_str(s))
                .unwrap_or(g_lh);
            audit_support_scope(
                &format!("object:{oid}({})", name_for(oid)),
                &merged,
                obj_extruder.get(&oid).copied().unwrap_or(1),
                o_lh,
            );
        }
    }
    for &(ref lbl, oid_p, ex_p, pm) in &part_scopes {
        let base_o = ctx.model_settings.objects.get(&oid_p).map(|o| &o.own_meta);
        let p_sup = pm
            .get("enable_support")
            .map(|s| is_truthy_str(s))
            .or_else(|| {
                base_o
                    .and_then(|bo| bo.get("enable_support"))
                    .map(|s| is_truthy_str(s))
            })
            .unwrap_or(sup_global);
        if p_sup
            && pm.keys().any(|k| {
                k.starts_with("support_")
                    || k == "enable_support"
                    || k == "independent_support_layer_height"
            })
        {
            let merged = merge_ps_with_str_map(ps, base_o, pm);
            let p_lh = pm
                .get("layer_height")
                .and_then(|s| parse_f_str(s))
                .or_else(|| {
                    base_o
                        .and_then(|bo| bo.get("layer_height"))
                        .and_then(|s| parse_f_str(s))
                })
                .unwrap_or(g_lh);
            audit_support_scope(lbl, &merged, ex_p, p_lh);
        }
    }
    for &(ref lbl, oid_r, ex_r, rm) in &lcr_scopes {
        let base_o = oid_r.and_then(|o| ctx.model_settings.objects.get(&o).map(|x| &x.own_meta));
        let r_sup = rm
            .get("enable_support")
            .map(|s| is_truthy_str(s))
            .or_else(|| {
                base_o
                    .and_then(|bo| bo.get("enable_support"))
                    .map(|s| is_truthy_str(s))
            })
            .unwrap_or(sup_global);
        if r_sup
            && rm.keys().any(|k| {
                k.starts_with("support_")
                    || k == "enable_support"
                    || k == "independent_support_layer_height"
            })
        {
            let merged = merge_ps_with_str_map(ps, base_o, rm);
            let r_lh = rm
                .get("layer_height")
                .and_then(|s| parse_f_str(s))
                .or_else(|| {
                    base_o
                        .and_then(|bo| bo.get("layer_height"))
                        .and_then(|s| parse_f_str(s))
                })
                .unwrap_or(g_lh);
            audit_support_scope(lbl, &merged, ex_r, r_lh);
        }
    }

    // ------------------------------------------------------------------
    // 5. ARC-01..02
    // ------------------------------------------------------------------
    checked.push("ARC-01..02".to_string());
    let mut audit_arachne_scope = |scope_lbl: &str,
                                   eff_map: &BTreeMap<String, Value>,
                                   is_cf_scope: bool| {
        let wgen = eff_map
            .get("wall_generator")
            .map(value_to_trimmed_string)
            .unwrap_or_else(|| "classic".to_string())
            .to_ascii_lowercase();
        if wgen == "arachne" {
            if let Some(min_bw) = parse_f_val(eff_map.get("min_bead_width")) {
                let req_bw = if is_cf_scope {
                    ARC_MIN_BEAD_WIDTH_CF_PCT
                } else {
                    ARC_MIN_BEAD_WIDTH_NEAT_PCT
                };
                if min_bw < req_bw - 1e-6 {
                    failures.push(format!(
                        "ARC-01: {scope_lbl} Arachne min_bead_width={min_bw}% < {}下限 {req_bw}%",
                        if is_cf_scope {
                            "CF 纤维防堵"
                        } else {
                            "纯料稳态挤出"
                        }
                    ));
                }
            }
            if let Some(min_fs) = parse_f_val(eff_map.get("min_feature_size"))
                && (min_fs < ARC_MIN_FEATURE_SIZE_RANGE_PCT.0 - 1e-6
                    || min_fs > ARC_MIN_FEATURE_SIZE_RANGE_PCT.1 + 1e-6)
            {
                failures.push(format!(
                    "ARC-01: {scope_lbl} Arachne min_feature_size={min_fs}% 越出安全窗 [{}, {}]%",
                    ARC_MIN_FEATURE_SIZE_RANGE_PCT.0, ARC_MIN_FEATURE_SIZE_RANGE_PCT.1
                ));
            }
            if let Some(wta) = parse_f_val(eff_map.get("wall_transition_angle"))
                && (wta < ARC_WALL_TRANSITION_ANGLE_RANGE_DEG.0 - 1e-6
                    || wta > ARC_WALL_TRANSITION_ANGLE_RANGE_DEG.1 + 1e-6)
            {
                failures.push(format!(
                    "ARC-01: {scope_lbl} Arachne wall_transition_angle={wta}° 越出安全窗 [{}, {}]°",
                    ARC_WALL_TRANSITION_ANGLE_RANGE_DEG.0, ARC_WALL_TRANSITION_ANGLE_RANGE_DEG.1
                ));
            }
        }
        let evst = eff_map
            .get("ensure_vertical_shell_thickness")
            .map(value_to_trimmed_string)
            .unwrap_or_else(|| "ensure_moderate".to_string())
            .to_ascii_lowercase();
        if matches!(evst.as_str(), "0" | "false" | "disabled" | "none") {
            warnings.push(format!(
                    "ARC-02: {scope_lbl} ensure_vertical_shell_thickness 已关闭, 斜面/弧顶特征处可能暴露稀疏填充针孔 (建议开启 ensure_moderate/enabled)"
                ));
        }
    };

    audit_arachne_scope("全局", ps, has_cf_used);
    let arc_keys = [
        "wall_generator",
        "min_bead_width",
        "min_feature_size",
        "wall_transition_angle",
        "ensure_vertical_shell_thickness",
    ];
    for (&oid, om) in &ctx.model_settings.objects {
        if arc_keys.iter().any(|k| om.own_meta.contains_key(*k)) {
            let merged = merge_ps_with_str_map(ps, None, &om.own_meta);
            audit_arachne_scope(
                &format!("object:{oid}({})", name_for(oid)),
                &merged,
                slot_is_cf(obj_extruder.get(&oid).copied().unwrap_or(1)),
            );
        }
    }
    for &(ref lbl, oid_p, ex_p, pm) in &part_scopes {
        if arc_keys.iter().any(|k| pm.contains_key(*k)) {
            let base_o = ctx.model_settings.objects.get(&oid_p).map(|o| &o.own_meta);
            let merged = merge_ps_with_str_map(ps, base_o, pm);
            audit_arachne_scope(lbl, &merged, slot_is_cf(ex_p));
        }
    }
    for &(ref lbl, oid_r, ex_r, rm) in &lcr_scopes {
        if arc_keys.iter().any(|k| rm.contains_key(*k)) {
            let base_o =
                oid_r.and_then(|o| ctx.model_settings.objects.get(&o).map(|x| &x.own_meta));
            let merged = merge_ps_with_str_map(ps, base_o, rm);
            audit_arachne_scope(lbl, &merged, slot_is_cf(ex_r));
        }
    }

    // ------------------------------------------------------------------
    // 6. TML-01 (global + object/part smuggling check)
    // ------------------------------------------------------------------
    checked.push("TML-01".to_string());
    let tl_type = ps
        .get("timelapse_type")
        .map(value_to_trimmed_string)
        .unwrap_or_else(|| "0".to_string())
        .to_ascii_lowercase();
    let prime_on = is_truthy_val(ps.get("enable_prime_tower"));
    if (tl_type == "1" || tl_type == "smooth") && has_high_stick_used && !prime_on {
        failures.push(
            "TML-01: 高粘附耗材且无擦料塔时严禁开启 timelapse_type='smooth' (每层停靠废料槽拍照必诱发流涎挂丝与层间热断层, 请改用 'traditional')".to_string(),
        );
    }
    for (&oid, om) in &ctx.model_settings.objects {
        if let Some(ot) = om.own_meta.get("timelapse_type") {
            let otl = ot.trim().to_ascii_lowercase();
            if (otl == "1" || otl == "smooth") && has_high_stick_used && !prime_on {
                failures.push(format!(
                    "TML-01: object:{oid}({}) 偷开 timelapse_type={ot:?} (高粘附耗材无擦料塔严禁 smooth 延时)",
                    name_for(oid)
                ));
            }
        }
    }
    for &(ref lbl, _o, _e, pm) in &part_scopes {
        if let Some(pt) = pm.get("timelapse_type") {
            let ptl = pt.trim().to_ascii_lowercase();
            if (ptl == "1" || ptl == "smooth") && has_high_stick_used && !prime_on {
                failures.push(format!(
                    "TML-01: {lbl} 偷开 timelapse_type={pt:?} (高粘附耗材无擦料塔严禁 smooth 延时)"
                ));
            }
        }
    }

    // ------------------------------------------------------------------
    // 7. STR-03b
    // ------------------------------------------------------------------
    checked.push("STR-03b".to_string());
    let mut audit_str03b_val = |scope_lbl: &str,
                                ic: Option<&Value>,
                                ia: Option<&Value>,
                                eff_lh: f64| {
        if is_truthy_val(ic) {
            failures.push(format!(
                    "STR-03b: {scope_lbl} 严禁开启 infill_combination='1' (稀疏填充层高翻倍至 {} mm, 易击穿 0.75*D_n/MVS 并引发喷嘴刮撞)",
                    2.0 * eff_lh
                ));
        }
        if let Some(ia_val) = ia
            && !ia_val.is_null()
        {
            let ia_s = value_to_trimmed_string(ia_val);
            if let Some(ia_v) = parse_f_str(&ia_s) {
                if ia_s.ends_with('%') {
                    if ia_v > 400.0 + 1e-6 {
                        failures.push(format!(
                                "STR-03b: {scope_lbl} infill_anchor_max={ia_s:?} > 400% (墙交界锚定过长易叠挤起疤)"
                            ));
                    }
                } else if ia_v > 15.0 + 1e-6 {
                    failures.push(format!(
                            "STR-03b: {scope_lbl} infill_anchor_max={ia_s:?} > 15 mm (墙交界锚定过长易叠挤起疤)"
                        ));
                }
            }
        }
    };

    audit_str03b_val(
        "全局",
        ps.get("infill_combination"),
        ps.get("infill_anchor_max"),
        g_lh,
    );
    let mut audit_str03b_str = |scope_lbl: &str, m: &BTreeMap<String, String>| {
        if m.contains_key("infill_combination") || m.contains_key("infill_anchor_max") {
            let ic = m
                .get("infill_combination")
                .map(|s| Value::String(s.clone()));
            let ia = m.get("infill_anchor_max").map(|s| Value::String(s.clone()));
            let lh = m
                .get("layer_height")
                .and_then(|s| parse_f_str(s))
                .unwrap_or(g_lh);
            audit_str03b_val(scope_lbl, ic.as_ref(), ia.as_ref(), lh);
        }
    };
    for (&oid, om) in &ctx.model_settings.objects {
        audit_str03b_str(&format!("object:{oid}({})", name_for(oid)), &om.own_meta);
    }
    for &(ref lbl, _o, _e, pm) in &part_scopes {
        audit_str03b_str(lbl, pm);
    }
    for &(ref lbl, _o, _e, rm) in &lcr_scopes {
        audit_str03b_str(lbl, rm);
    }

    // ------------------------------------------------------------------
    // 8. SMF-01
    // ------------------------------------------------------------------
    checked.push("SMF-01".to_string());
    if let Some(sg_val) = ps.get("seam_gap")
        && !sg_val.is_null()
    {
        let sg_s = value_to_trimmed_string(sg_val);
        let sg_v = parse_f_str(&sg_s);
        if sg_v.is_none_or(|v| !(0.0 - 1e-6..=20.0 + 1e-6).contains(&v)) {
            failures.push(format!(
                "SMF-01: 全局 seam_gap={sg_s:?} 越出合法安全窗 [0%, 20%]"
            ));
        }
    }
    for (&oid, om) in &ctx.model_settings.objects {
        if let Some(sg_s) = om.own_meta.get("seam_gap") {
            let sg_v = parse_f_str(sg_s);
            if sg_v.is_none_or(|v| !(0.0 - 1e-6..=20.0 + 1e-6).contains(&v)) {
                failures.push(format!(
                    "SMF-01: object:{oid}({}) seam_gap={sg_s:?} 越出合法安全窗 [0%, 20%]",
                    name_for(oid)
                ));
            }
        }
    }
    for &(ref lbl, _o, _e, pm) in &part_scopes {
        if let Some(sg_s) = pm.get("seam_gap") {
            let sg_v = parse_f_str(sg_s);
            if sg_v.is_none_or(|v| !(0.0 - 1e-6..=20.0 + 1e-6).contains(&v)) {
                failures.push(format!(
                    "SMF-01: {lbl} seam_gap={sg_s:?} 越出合法安全窗 [0%, 20%]"
                ));
            }
        }
    }
    for &(ref lbl, _o, _e, rm) in &lcr_scopes {
        if let Some(sg_s) = rm.get("seam_gap") {
            let sg_v = parse_f_str(sg_s);
            if sg_v.is_none_or(|v| !(0.0 - 1e-6..=20.0 + 1e-6).contains(&v)) {
                failures.push(format!(
                    "SMF-01: {lbl} seam_gap={sg_s:?} 越出合法安全窗 [0%, 20%]"
                ));
            }
        }
    }
    let saifc = ps
        .get("small_area_infill_flow_compensation")
        .map(value_to_trimmed_string)
        .unwrap_or_else(|| "0".to_string())
        .to_ascii_lowercase();
    if (saifc == "0" || saifc == "false") && has_high_stick_used {
        warnings.push(
            "SMF-01: 高粘附耗材建议评估 small_area_infill_flow_compensation 以抑制极小折返实心区局部起瘤".to_string(),
        );
    }

    // ------------------------------------------------------------------
    // 9. VFA-01 (global + object + part + LCR per-object exhaustive check)
    // ------------------------------------------------------------------
    checked.push("VFA-01".to_string());
    let ow_nums: Vec<f64> = as_list_exact(ps.get("outer_wall_speed"))
        .iter()
        .filter_map(|s| parse_f_str(s))
        .filter(|&v| v > 0.0)
        .collect();
    if !ow_nums.is_empty() && !has_cf_used {
        let v_ow = ow_nums.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        if (COREXY_2GT_VFA_BAND_MM_S.0..=COREXY_2GT_VFA_BAND_MM_S.1).contains(&v_ow) {
            warnings.push(format!(
                "VFA-01: 非哑光纯料 outer_wall_speed={v_ow} mm/s 落入 CoreXY 2GT 步进谐波敏感带 [{}, {}] mm/s (若光面出现细竖纹建议微调至 <=42 或 >=58 mm/s)",
                COREXY_2GT_VFA_BAND_MM_S.0, COREXY_2GT_VFA_BAND_MM_S.1
            ));
        }
    }
    let mut check_vfa_local = |scope_lbl: &str, ex_slot: usize, m: &BTreeMap<String, String>| {
        if slot_is_cf(ex_slot) {
            return;
        }
        if let Some(raw_v) = m.get("outer_wall_speed") {
            let local_max = raw_v
                .split(',')
                .filter_map(parse_f_str)
                .filter(|&v| v > 0.0)
                .fold(f64::NEG_INFINITY, f64::max);
            if local_max.is_finite()
                && (COREXY_2GT_VFA_BAND_MM_S.0..=COREXY_2GT_VFA_BAND_MM_S.1).contains(&local_max)
            {
                warnings.push(format!(
                    "VFA-01: {scope_lbl} 非哑光纯料 outer_wall_speed={local_max} mm/s 落入 CoreXY 2GT 步进谐波敏感带 [{}, {}] mm/s",
                    COREXY_2GT_VFA_BAND_MM_S.0, COREXY_2GT_VFA_BAND_MM_S.1
                ));
            }
        }
    };
    for (&oid, om) in &ctx.model_settings.objects {
        let ex_o = obj_extruder.get(&oid).copied().unwrap_or(1);
        check_vfa_local(
            &format!("object:{oid}({})", name_for(oid)),
            ex_o,
            &om.own_meta,
        );
    }
    for &(ref lbl, _o, ex_p, pm) in &part_scopes {
        check_vfa_local(lbl, ex_p, pm);
    }
    for &(ref lbl, _o, ex_r, rm) in &lcr_scopes {
        check_vfa_local(lbl, ex_r, rm);
    }

    // ------------------------------------------------------------------
    // 10. EFC-01 (global + object + part exhaustive check)
    // ------------------------------------------------------------------
    checked.push("EFC-01".to_string());
    let g_efc = parse_f_val(ps.get("elefant_foot_compensation")).unwrap_or(0.0);
    let any_efc_pos = g_efc > 1e-6
        || ctx.model_settings.objects.values().any(|om| {
            om.own_meta
                .get("elefant_foot_compensation")
                .and_then(|s| parse_f_str(s))
                .unwrap_or(0.0)
                > 1e-6
                || om.parts.iter().any(|p| {
                    p.meta
                        .get("elefant_foot_compensation")
                        .and_then(|s| parse_f_str(s))
                        .unwrap_or(0.0)
                        > 1e-6
                })
        });
    if any_efc_pos {
        for (&oid, mesh) in &ctx.object_bed_meshes {
            let om_obj = ctx.model_settings.objects.get(&oid);
            let om_e = om_obj.map(|o| &o.own_meta);
            let mut efc_cands: Vec<(String, f64)> = Vec::new();
            let obj_efc = if let Some(s) = om_e.and_then(|m| m.get("elefant_foot_compensation")) {
                parse_f_str(s)
            } else {
                Some(g_efc)
            };
            if let Some(ev) = obj_efc
                && ev > 1e-6
            {
                efc_cands.push((format!("object_id={oid} ({:?})", name_for(oid)), ev));
            }
            if let Some(obj_ref) = om_obj {
                for part in &obj_ref.parts {
                    if let Some(ev) = part
                        .meta
                        .get("elefant_foot_compensation")
                        .and_then(|s| parse_f_str(s))
                        && ev > 1e-6
                    {
                        efc_cands.push((
                            format!(
                                "object_id={oid}/part:{} ({:?})",
                                part.part_id,
                                name_for(oid)
                            ),
                            ev,
                        ));
                    }
                }
            }
            if efc_cands.is_empty() {
                continue;
            }
            let eff_lh = om_e
                .and_then(|m| m.get("layer_height"))
                .and_then(|s| parse_f_str(s))
                .unwrap_or(g_lh);
            let dec = solve_elephant_foot_decision(&mesh.verts, &mesh.tris, eff_lh, 0.80);
            let (lo_e, hi_e) = dec.allowed_efc_window_mm;
            for (scope_lbl, eff_v) in efc_cands {
                if (eff_v < lo_e - 1e-6 || eff_v > hi_e + 1e-6)
                    && (strict_cad_bottom_chamfer_efc || hi_e > 0.0)
                {
                    failures.push(format!(
                        "EFC-01: {scope_lbl} elefant_foot_compensation={eff_v} mm 越出网格决策窗 [{lo_e}, {hi_e}] mm ({})",
                        dec.rationale
                    ));
                }
            }
            efc_decisions.insert(oid, dec);
        }
    }

    // ------------------------------------------------------------------
    // 11. WRP-05
    // ------------------------------------------------------------------
    checked.push("WRP-05".to_string());
    let has_high_shrink = used_extruders.iter().any(|&e| {
        let fam = fil_types
            .get(e.saturating_sub(1))
            .map(|s| norm_polymer_family(s))
            .unwrap_or("UNKNOWN");
        matches!(fam, "ABS" | "ASA" | "PA" | "PC")
    });
    if has_high_shrink
        && let Some(enc) = enclosure_state
        && !enc.is_empty()
        && enc != "enclosed_sealed_warm"
    {
        let ds = ps
            .get("draft_shield")
            .map(value_to_trimmed_string)
            .unwrap_or_else(|| "disabled".to_string())
            .to_ascii_lowercase();
        if matches!(ds.as_str(), "" | "disabled" | "0" | "false") {
            warnings.push(format!(
                "WRP-05: 高收缩材料在非密闭仓态 ({enc}) 下未开启 draft_shield, 建议启用 draft_shield='limited' 或封闭机箱"
            ));
        }
    }

    // ------------------------------------------------------------------
    // 12. SCARF-CF-01 & SCARF-STICKY-02
    // ------------------------------------------------------------------
    checked.push("SCARF-CF-01".to_string());
    checked.push("SCARF-STICKY-02".to_string());
    let seam_type_g = ps
        .get("seam_slope_type")
        .map(value_to_trimmed_string)
        .unwrap_or_else(|| "none".to_string())
        .to_ascii_lowercase();
    let sh_g_base = parse_f_val(ps.get("seam_slope_start_height"));
    let fsh_list = as_list_exact(ps.get("filament_scarf_height"));
    let fst_list = as_list_exact(ps.get("filament_scarf_seam_type"));
    let ov_fil_sc_g = is_truthy_val(ps.get("override_filament_scarf_seam_setting"));

    let slot_is_sticky_non_cf = |ex_1based: usize| -> bool {
        if slot_is_cf(ex_1based) {
            return false;
        }
        let ft = fil_types
            .get(ex_1based.saturating_sub(1))
            .map(String::as_str)
            .unwrap_or("");
        if ft.to_ascii_uppercase().contains("TPU") {
            return false;
        }
        classify_material_metal_stickiness(ft) == MetalStickiness::High
    };
    let slot_scarf_tag = |ex_1based: usize| -> Option<(&'static str, &'static str)> {
        if slot_is_cf(ex_1based) {
            Some(("SCARF-CF-01", "CF 填料"))
        } else if slot_is_sticky_non_cf(ex_1based) {
            Some(("SCARF-STICKY-02", "高粘纯料"))
        } else {
            None
        }
    };
    let has_sticky_non_cf_used = used_extruders.iter().any(|&ex| slot_is_sticky_non_cf(ex));

    let slot_scarf_start_pct =
        |ex_1based: usize, ov_flag: bool, local_sh: Option<f64>| -> Option<f64> {
            if local_sh.is_some() {
                return local_sh;
            }
            if !ov_flag
                && let Some(s) = fsh_list.get(ex_1based.saturating_sub(1))
                && let Some(fv) = parse_f_str(s)
            {
                return Some(fv);
            }
            sh_g_base
        };
    let slot_scarf_enabled = |ex_1based: usize, ov_flag: bool, local_type: Option<&str>| -> bool {
        if let Some(lt) = local_type {
            let l = lt.trim().to_ascii_lowercase();
            return !l.is_empty() && l != "none";
        }
        if !ov_flag && let Some(ft_s) = fst_list.get(ex_1based.saturating_sub(1)) {
            let l = ft_s.trim().to_ascii_lowercase();
            if !l.is_empty() && l != "nil" {
                return l != "none";
            }
        }
        !seam_type_g.is_empty() && seam_type_g != "none"
    };

    if (has_cf_used || has_sticky_non_cf_used) && !seam_type_g.is_empty() && seam_type_g != "none" {
        let tag_g = if has_cf_used {
            "SCARF-CF-01"
        } else {
            "SCARF-STICKY-02"
        };
        let desc_g = if has_cf_used {
            "CF 填料"
        } else {
            "高粘纯料"
        };
        if let Some(sh_v) = sh_g_base {
            let h0_um = g_lh * (sh_v / 100.0) * 1000.0;
            if h0_um < 24.0 - 1e-6 {
                failures.push(format!(
                    "{tag_g}: {desc_g}全局斜接缝起步阶高 seam_slope_start_height={sh_v}% @ H={g_lh}mm 绝对清隙仅 {h0_um:.1} μm < 24 μm 清隙下限 (易二次热熨烫刮毛, 0.20mm 请设 >=15%, 0.12mm 请设 >=20%)"
                ));
            }
        }
        if let Some(ref proc_cfg) = ctx.process_settings
            && let Some(sh_proc) = parse_f_val(proc_cfg.get("seam_slope_start_height"))
        {
            let lh_proc = parse_f_val(proc_cfg.get("layer_height")).unwrap_or(g_lh);
            let h0_um = lh_proc * (sh_proc / 100.0) * 1000.0;
            if h0_um < 24.0 - 1e-6 {
                failures.push(format!(
                    "{tag_g}: process_settings_1.config seam_slope_start_height={sh_proc}% @ H={lh_proc}mm 绝对清隙仅 {h0_um:.1} μm < 24 μm"
                ));
            }
        }
        for &ex in &used_extruders {
            let Some((tag_ex, desc_ex)) = slot_scarf_tag(ex) else {
                continue;
            };
            if let Some(raw_fsh) = fsh_list.get(ex.saturating_sub(1))
                && let Some(sh_f) = parse_f_str(raw_fsh)
            {
                let h0_um_f = g_lh * (sh_f / 100.0) * 1000.0;
                if h0_um_f < 24.0 - 1e-6 {
                    failures.push(format!(
                        "{tag_ex}: 槽 {ex} {desc_ex} filament_scarf_height={sh_f}% @ H={g_lh}mm 绝对清隙仅 {h0_um_f:.1} μm < 24 μm (0.20mm 请设 >=15%, 0.12mm 请设 >=20%)"
                    ));
                }
            }
        }
    }

    for (&oid, om) in &ctx.model_settings.objects {
        let ex_o = obj_extruder.get(&oid).copied().unwrap_or(1);
        let Some((tag_o, _)) = slot_scarf_tag(ex_o) else {
            continue;
        };
        let ov_o = om
            .own_meta
            .get("override_filament_scarf_seam_setting")
            .map(|s| is_truthy_str(s))
            .unwrap_or(ov_fil_sc_g);
        if !slot_scarf_enabled(
            ex_o,
            ov_o,
            om.own_meta.get("seam_slope_type").map(String::as_str),
        ) {
            continue;
        }
        let lh_o = om
            .own_meta
            .get("layer_height")
            .and_then(|s| parse_f_str(s))
            .unwrap_or(g_lh);
        let sh_o = slot_scarf_start_pct(
            ex_o,
            ov_o,
            om.own_meta
                .get("seam_slope_start_height")
                .and_then(|s| parse_f_str(s)),
        );
        if let Some(sh) = sh_o
            && lh_o * (sh / 100.0) * 1000.0 < 24.0 - 1e-6
        {
            failures.push(format!(
                "{tag_o}: 对象 object_id={oid} ({:?}) 继承有效 seam_slope_start_height={sh}% @ H={lh_o}mm 绝对清隙 {:.1} μm < 24 μm",
                name_for(oid),
                lh_o * sh * 10.0
            ));
        }
    }
    for &(ref lbl, oid_p, ex_p, pm) in &part_scopes {
        let Some((tag_p, _)) = slot_scarf_tag(ex_p) else {
            continue;
        };
        let om_b = ctx.model_settings.objects.get(&oid_p).map(|o| &o.own_meta);
        let ov_p = pm
            .get("override_filament_scarf_seam_setting")
            .or_else(|| om_b.and_then(|m| m.get("override_filament_scarf_seam_setting")))
            .map(|s| is_truthy_str(s))
            .unwrap_or(ov_fil_sc_g);
        let st_p = pm
            .get("seam_slope_type")
            .or_else(|| om_b.and_then(|m| m.get("seam_slope_type")))
            .map(String::as_str);
        if !slot_scarf_enabled(ex_p, ov_p, st_p) {
            continue;
        }
        let lh_p = pm
            .get("layer_height")
            .and_then(|s| parse_f_str(s))
            .or_else(|| {
                om_b.and_then(|m| m.get("layer_height"))
                    .and_then(|s| parse_f_str(s))
            })
            .unwrap_or(g_lh);
        let local_sh = pm
            .get("seam_slope_start_height")
            .and_then(|s| parse_f_str(s))
            .or_else(|| {
                om_b.and_then(|m| m.get("seam_slope_start_height"))
                    .and_then(|s| parse_f_str(s))
            });
        if let Some(sh) = slot_scarf_start_pct(ex_p, ov_p, local_sh)
            && lh_p * (sh / 100.0) * 1000.0 < 24.0 - 1e-6
        {
            failures.push(format!(
                "{tag_p}: {lbl} 继承有效 seam_slope_start_height={sh}% @ H={lh_p}mm 绝对清隙 {:.1} μm < 24 μm",
                lh_p * sh * 10.0
            ));
        }
    }
    for &(ref lbl, oid_r, ex_r, rm) in &lcr_scopes {
        let Some((tag_r, _)) = slot_scarf_tag(ex_r) else {
            continue;
        };
        let om_b = oid_r.and_then(|o| ctx.model_settings.objects.get(&o).map(|x| &x.own_meta));
        let ov_r = rm
            .get("override_filament_scarf_seam_setting")
            .or_else(|| om_b.and_then(|m| m.get("override_filament_scarf_seam_setting")))
            .map(|s| is_truthy_str(s))
            .unwrap_or(ov_fil_sc_g);
        let st_r = rm
            .get("seam_slope_type")
            .or_else(|| om_b.and_then(|m| m.get("seam_slope_type")))
            .map(String::as_str);
        if !slot_scarf_enabled(ex_r, ov_r, st_r) {
            continue;
        }
        let lh_r = rm
            .get("layer_height")
            .and_then(|s| parse_f_str(s))
            .or_else(|| {
                om_b.and_then(|m| m.get("layer_height"))
                    .and_then(|s| parse_f_str(s))
            })
            .unwrap_or(g_lh);
        let local_sh = rm
            .get("seam_slope_start_height")
            .and_then(|s| parse_f_str(s))
            .or_else(|| {
                om_b.and_then(|m| m.get("seam_slope_start_height"))
                    .and_then(|s| parse_f_str(s))
            });
        if let Some(sh) = slot_scarf_start_pct(ex_r, ov_r, local_sh)
            && lh_r * (sh / 100.0) * 1000.0 < 24.0 - 1e-6
        {
            failures.push(format!(
                "{tag_r}: {lbl} 继承有效 seam_slope_start_height={sh}% @ H={lh_r}mm 绝对清隙 {:.1} μm < 24 μm",
                lh_r * sh * 10.0
            ));
        }
    }

    // ------------------------------------------------------------------
    // 13. OHC-05
    // ------------------------------------------------------------------
    checked.push("OHC-05".to_string());
    let mut total_mid_ov_area = 0.0_f64;
    let mut obj_mid_ov_area: BTreeMap<i64, f64> = BTreeMap::new();
    for (&oid_ov, mesh) in &ctx.object_bed_meshes {
        let mut a_mid = 0.0_f64;
        for &[i0, i1, i2] in &mesh.tris {
            let (Some(&p0), Some(&p1), Some(&p2)) = (
                mesh.verts.get(i0 as usize),
                mesh.verts.get(i1 as usize),
                mesh.verts.get(i2 as usize),
            ) else {
                continue;
            };
            let cr = cross3(sub3(p1, p0), sub3(p2, p0));
            let ar2 = norm3(cr);
            if ar2 <= 1e-12 {
                continue;
            }
            let nz = cr[2] / ar2;
            let zm = (p0[2] + p1[2] + p2[2]) / 3.0;
            if zm > 0.30 && (-0.866..=-0.50).contains(&nz) {
                a_mid += 0.5 * ar2;
            }
        }
        obj_mid_ov_area.insert(oid_ov, a_mid);
        total_mid_ov_area += a_mid;
    }

    let mut audit_ohc05_vals = |scope_lbl: &str,
                                en_val: Option<&Value>,
                                ov24_val: Option<&Value>,
                                ow_val: Option<&Value>,
                                area_mm2: f64| {
        if area_mm2 < 50.0 {
            return;
        }
        if let Some(ev) = en_val {
            let en_list: Vec<String> = as_list_exact(Some(ev))
                .into_iter()
                .map(|s| s.to_ascii_lowercase())
                .collect();
            if en_list.iter().any(|x| x == "0" || x == "false") {
                failures.push(format!(
                        "OHC-05: {scope_lbl} 含 {area_mm2:.1} mm² 的 30°..60° 悬垂面, 严禁关闭 enable_overhang_speed={ev}"
                    ));
            }
        }
        if let Some(raw_v) = ov24_val {
            let tokens: Vec<String> = as_list_exact(Some(raw_v))
                .into_iter()
                .flat_map(|x| {
                    x.split(',')
                        .map(|t| t.trim().to_string())
                        .filter(|t| !t.is_empty())
                        .collect::<Vec<_>>()
                })
                .collect();
            let ow_src = ow_val.or_else(|| ps.get("outer_wall_speed"));
            let ow_pos: Vec<f64> = as_list_exact(ow_src)
                .into_iter()
                .flat_map(|x| {
                    x.split(',')
                        .map(|t| t.trim().to_string())
                        .filter(|t| !t.is_empty())
                        .collect::<Vec<_>>()
                })
                .filter_map(|t| parse_f_str(&t))
                .filter(|&v| v > 0.0)
                .collect();
            let eff_ow_spd = ow_pos
                .iter()
                .copied()
                .fold(f64::NEG_INFINITY, f64::max)
                .max(0.0);
            let eff_ow_spd = if eff_ow_spd > 0.0 { eff_ow_spd } else { 45.0 };
            let nums: Vec<f64> = tokens
                .iter()
                .filter_map(|t| parse_f_str(t))
                .map(|fv| if fv.abs() <= 1e-9 { eff_ow_spd } else { fv })
                .collect();
            if let Some(mx) = nums.into_iter().reduce(f64::max)
                && mx > 25.0 + 1e-6
            {
                failures.push(format!(
                        "OHC-05: {scope_lbl} 含 {area_mm2:.1} mm² 的 30°..60° 浮雕/倒角悬垂面, 但 overhang_2_4_speed 生效值 {mx} mm/s (raw={raw_v}) > 25 mm/s (请设 <=25 mm/s, 推荐 22..25 mm/s 兼顾 owQ<=2.15x)"
                    ));
            }
        }
    };

    if total_mid_ov_area >= 50.0 {
        audit_ohc05_vals(
            "全局",
            ps.get("enable_overhang_speed"),
            ps.get("overhang_2_4_speed"),
            ps.get("outer_wall_speed"),
            total_mid_ov_area,
        );
        if let Some(ref proc_cfg) = ctx.process_settings {
            audit_ohc05_vals(
                "process_settings_1.config",
                proc_cfg.get("enable_overhang_speed"),
                proc_cfg.get("overhang_2_4_speed"),
                proc_cfg.get("outer_wall_speed"),
                total_mid_ov_area,
            );
        }
        let mut audit_ohc05_str = |lbl: &str, m: &BTreeMap<String, String>, area: f64| {
            let en = m
                .get("enable_overhang_speed")
                .map(|s| Value::String(s.clone()));
            let ov24 = m
                .get("overhang_2_4_speed")
                .map(|s| Value::String(s.clone()));
            let ow = m.get("outer_wall_speed").map(|s| Value::String(s.clone()));
            audit_ohc05_vals(lbl, en.as_ref(), ov24.as_ref(), ow.as_ref(), area);
        };
        for (&oid, om) in &ctx.model_settings.objects {
            audit_ohc05_str(
                &format!("object:{oid}({})", name_for(oid)),
                &om.own_meta,
                obj_mid_ov_area
                    .get(&oid)
                    .copied()
                    .unwrap_or(total_mid_ov_area),
            );
        }
        for &(ref lbl, oid_p, _ep, pm) in &part_scopes {
            audit_ohc05_str(
                lbl,
                pm,
                obj_mid_ov_area
                    .get(&oid_p)
                    .copied()
                    .unwrap_or(total_mid_ov_area),
            );
        }
        for &(ref lbl, oid_r, _er, rm) in &lcr_scopes {
            let area = oid_r
                .and_then(|o| obj_mid_ov_area.get(&o).copied())
                .unwrap_or(total_mid_ov_area);
            audit_ohc05_str(lbl, rm, area);
        }
    }

    // ------------------------------------------------------------------
    // 14. AST-07
    // ------------------------------------------------------------------
    checked.push("AST-07".to_string());
    let mach_rmt = as_list_exact(ps.get("retraction_minimum_travel"));
    let mach_rla = as_list_exact(ps.get("retract_lift_above"));
    for &ex in &used_extruders {
        let ft_ex = fil_types
            .get(ex.saturating_sub(1))
            .map(String::as_str)
            .unwrap_or("PETG-CF");
        if classify_material_metal_stickiness(ft_ex) != MetalStickiness::High {
            continue;
        }
        let fil_rmt_seg = slot_raw_slice(ps.get("filament_retraction_minimum_travel"), ex);
        let fil_rla_seg = slot_raw_slice(ps.get("filament_retract_lift_above"), ex);

        let n_v_rmt = fil_rmt_seg.len().max(mach_rmt.len());
        let mut eff_rmt_vals = Vec::new();
        for vi in 0..n_v_rmt {
            let f_tok = fil_rmt_seg.get(vi).map(|s| s.trim()).unwrap_or("");
            let m_tok = mach_rmt
                .get(vi)
                .or_else(|| mach_rmt.first())
                .map(|s| s.trim())
                .unwrap_or("");
            let chosen = if !f_tok.is_empty() && !f_tok.eq_ignore_ascii_case("nil") {
                f_tok
            } else {
                m_tok
            };
            if let Some(fv) = parse_f_str(chosen) {
                eff_rmt_vals.push(fv);
            }
        }
        if let Some(mn) = eff_rmt_vals.into_iter().reduce(f64::min)
            && mn < 0.80 - 1e-6
        {
            failures.push(format!(
                "AST-07: 槽 {ex} 高粘附耗材 ({ft_ex}) 生效 retraction_minimum_travel={mn} mm < 0.80 mm (低于相邻壁距 ~0.5mm 将高频触发微距回抽+擦嘴+抬升震荡, 易甩出毛刺麻点并喂大热端积料; 请设 0.80 mm 兼顾零未抬升跨外墙与 NOZ-02e)"
            ));
        }

        let n_v_rla = fil_rla_seg.len().max(mach_rla.len());
        let mut eff_rla_vals = Vec::new();
        for vi in 0..n_v_rla {
            let f_tok = fil_rla_seg.get(vi).map(|s| s.trim()).unwrap_or("");
            let m_tok = mach_rla
                .get(vi)
                .or_else(|| mach_rla.first())
                .map(|s| s.trim())
                .unwrap_or("");
            let chosen = if !f_tok.is_empty() && !f_tok.eq_ignore_ascii_case("nil") {
                f_tok
            } else {
                m_tok
            };
            if let Some(fv) = parse_f_str(chosen) {
                eff_rla_vals.push(fv);
            }
        }
        if let Some(mx) = eff_rla_vals.into_iter().reduce(f64::max)
            && mx > 0.60 + 1e-6
        {
            failures.push(format!(
                "AST-07: 槽 {ex} 高粘附耗材 ({ft_ex}) 生效 retract_lift_above={mx} mm > 0.60 mm (首层上方 Z=0.40..1.00 mm 区间禁用 Z-hop 易刮擦首层溢料起种, 请设 <=0.4 mm)"
            ));
        }
    }

    // ------------------------------------------------------------------
    // 15. AIRDUCT-01..04: Adaptive Dual-Mode Airduct & Left-Aux Fan Coherence
    // ------------------------------------------------------------------
    checked.push("AIRDUCT-01".to_string());
    checked.push("AIRDUCT-02".to_string());
    checked.push("AIRDUCT-03".to_string());
    checked.push("AIRDUCT-04".to_string());
    let printer_model_u = ps
        .get("printer_model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_uppercase();
    let printer_sid_u = ps
        .get("printer_settings_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_uppercase();
    let start_gcode_s = ps
        .get("machine_start_gcode")
        .and_then(Value::as_str)
        .unwrap_or("");
    let is_adaptive_airduct = printer_model_u.contains("P2S")
        || printer_sid_u.contains("P2S")
        || printer_model_u.contains("H2D")
        || printer_sid_u.contains("H2D")
        || (start_gcode_s.contains("M145 P0") && start_gcode_s.contains("M145 P1"));

    let vitrif_list = as_list_exact(ps.get("temperature_vitrification"));
    let chamber_temp_list = as_list_exact(ps.get("chamber_temperatures"));
    let first_x_aux_list = as_list_exact(ps.get("first_x_layer_fan_speed"));
    let add_aux_list = as_list_exact(ps.get("additional_cooling_fan_speed"));
    let close_aux_list = as_list_exact(ps.get("close_additional_fan_first_x_layers"));
    let full_aux_list = as_list_exact(ps.get("additional_fan_full_speed_layer"));
    let mut max_used_aux_speed = 0.0_f64;

    for &ex in &used_extruders {
        let idx0 = ex.saturating_sub(1);
        let ft_ex = fil_types.get(idx0).map(String::as_str).unwrap_or("PETG-CF");
        let fam = classify_airflow_polymer_family(ft_ex);
        let fsnap = ctx.filament_settings.get(&ex);

        // AIRDUCT-01: temperature_vitrification controls P2S M145 P0 vs M145 P1 mode switch
        if is_adaptive_airduct
            && let Some(raw_v) = vitrif_list.get(idx0)
            && let Some(v_c) = parse_f_str(raw_v)
        {
            if matches!(fam, "PLA" | "PLA-CF" | "PVA") && v_c > 50.0 + 1e-6 {
                failures.push(format!(
                    "AIRDUCT-01: 槽 {ex} ({ft_ex}) temperature_vitrification={v_c:.0}°C > 50°C, 将导致 P2S/自适应风道误入腔温保持模式 (M145 P1) 无法吸入外部冷风引发热蠕变堵头 (请设为 45°C)"
                ));
            } else if fam == "TPU" && v_c > 50.0 + 1e-6 {
                warnings.push(format!(
                    "AIRDUCT-01: 槽 {ex} ({ft_ex}) temperature_vitrification={v_c:.0}°C > 50°C 将进入腔温保持模式 (M145 P1), 若长时打印出现挤出软化打滑建议降至 <= 40°C"
                ));
            } else if !is_low_tg_cooling_material(fam) && v_c <= 50.0 + 1e-6 {
                failures.push(format!(
                    "AIRDUCT-01: 槽 {ex} ({ft_ex}) temperature_vitrification={v_c:.0}°C <= 50°C, 将导致 P2S/自适应风道误入冷却模式 (M145 P0) 吸入冷风诱发热冲击翘曲 (请设 >= 55°C)"
                ));
            }
            if let Some(fs) = fsnap
                && let Some(fs_v) = fs.get("temperature_vitrification")
                && let Some(fs_num) = parse_f_val(Some(fs_v))
                && (fs_num - v_c).abs() > 0.5
            {
                failures.push(format!(
                    "AIRDUCT-01: 槽 {ex} filament_settings_{ex}.config temperature_vitrification={fs_num:.0}°C 与 project_settings={v_c:.0}°C 双载体分裂"
                ));
            }
        }

        // AIRDUCT-02: chamber_temperatures >= 40 switches P2S to sealed 100%-filter mode without M142 P6 exhaust cooling
        if is_adaptive_airduct
            && let Some(raw_ct) = chamber_temp_list.get(idx0)
            && let Some(ct_c) = parse_f_str(raw_ct)
        {
            if is_high_temp_chamber_material(fam) && ct_c < 40.0 - 1e-6 {
                failures.push(format!(
                    "AIRDUCT-02: 槽 {ex} 高温工程料 ({ft_ex}) chamber_temperatures={ct_c:.0}°C < 40°C, 将导致 P2S 启动宏落入 PETG 分支下发 M142 P6 (30~40°C 自动猛抽外排降温) 诱发翘曲层裂 (请设 50..60°C)"
                ));
            } else if matches!(fam, "PLA" | "PLA-CF" | "PVA" | "TPU") && ct_c >= 40.0 - 1e-6 {
                failures.push(format!(
                    "AIRDUCT-02: 槽 {ex} 低温料 ({ft_ex}) chamber_temperatures={ct_c:.0}°C >= 40°C, 将强锁 P2S 进入腔温保持模式 (M145 P1) 导致热蠕变堵头 (请设 0°C)"
                ));
            } else if matches!(fam, "PETG" | "PETG-CF") && ct_c >= 40.0 - 1e-6 {
                failures.push(format!(
                    "AIRDUCT-02: 槽 {ex} 中温料 ({ft_ex}) chamber_temperatures={ct_c:.0}°C >= 40°C, 将导致 P2S 跳过 M142 P6 自动外排控温使腔温蓄热超过 42°C 软化粘嘴 (请设 0°C)"
                ));
            }
            if let Some(fs) = fsnap
                && let Some(fs_v) = fs.get("chamber_temperatures")
                && let Some(fs_num) = parse_f_val(Some(fs_v))
                && (fs_num - ct_c).abs() > 0.5
            {
                failures.push(format!(
                    "AIRDUCT-02: 槽 {ex} filament_settings_{ex}.config chamber_temperatures={fs_num:.0}°C 与 project_settings={ct_c:.0}°C 双载体分裂"
                ));
            }
        }

        // AIRDUCT-03: first_x_layer_fan_speed feeds P2S M106 P10 (left aux) even under M145 P1
        if let Some(raw_fx) = first_x_aux_list.get(idx0)
            && let Some(fx_pct) = parse_f_str(raw_fx)
        {
            if !is_low_tg_cooling_material(fam) && fx_pct > 1e-6 {
                failures.push(format!(
                    "AIRDUCT-03: 槽 {ex} ({ft_ex}) first_x_layer_fan_speed={fx_pct:.0}% > 0%, P2S 换层宏将在首层向 M106 P10 左辅助风扇直吹冷风引发首层翘边/脱床 (须置 0%)"
                ));
            } else if fx_pct > FIRST_X_LAYER_AUX_FAN_MAX_PCT + 10.0 + 1e-6 {
                failures.push(format!(
                    "AIRDUCT-03: 槽 {ex} ({ft_ex}) first_x_layer_fan_speed={fx_pct:.0}% > 50% (首层辅扇过高易致首层卷边, 推荐 0% 或 <= {FIRST_X_LAYER_AUX_FAN_MAX_PCT:.0}%)"
                ));
            }
            if let Some(fs) = fsnap
                && let Some(fs_v) = fs.get("first_x_layer_fan_speed")
                && let Some(fs_num) = parse_f_val(Some(fs_v))
                && (fs_num - fx_pct).abs() > 0.5
            {
                failures.push(format!(
                    "AIRDUCT-03: 槽 {ex} filament_settings_{ex}.config first_x_layer_fan_speed={fs_num:.0}% 与 project_settings={fx_pct:.0}% 双载体分裂"
                ));
            }
        }

        let aux_spd = add_aux_list
            .get(idx0)
            .and_then(|s| parse_f_str(s))
            .unwrap_or(0.0);
        if aux_spd > max_used_aux_speed {
            max_used_aux_speed = aux_spd;
        }
        if aux_spd > 1e-6
            && let (Some(c_aux), Some(f_aux)) = (
                close_aux_list.get(idx0).and_then(|s| parse_f_str(s)),
                full_aux_list.get(idx0).and_then(|s| parse_f_str(s)),
            )
            && f_aux > 0.0
            && f_aux < c_aux - 1e-6
        {
            failures.push(format!(
                "AIRDUCT-03: 槽 {ex} ({ft_ex}) additional_fan_full_speed_layer={f_aux:.0} < close_additional_fan_first_x_layers={c_aux:.0} (辅扇爬坡层序倒置)"
            ));
        }
    }

    // AIRDUCT-04: Left auxiliary outlet proximity advisory when active aux cooling > 30%
    let is_open_frame_no_aux = printer_model_u.contains("A1")
        || printer_sid_u.contains("A1")
        || printer_model_u.contains("MK4")
        || printer_sid_u.contains("MK4");
    if max_used_aux_speed > 30.0 + 1e-6 && !is_open_frame_no_aux {
        let bed_w_air = {
            let mut max_x = 0.0_f64;
            if let Some(pa) = ps.get("printable_area").and_then(Value::as_array) {
                for pt in pa {
                    if let Some(s) = pt.as_str()
                        && let Some((xs, _)) = s.split_once('x')
                        && let Ok(xv) = xs.trim().parse::<f64>()
                    {
                        max_x = max_x.max(xv);
                    }
                }
            }
            if max_x > 10.0 { max_x } else { 256.0 }
        };
        let plate_ids_air: Vec<i32> = ctx
            .model_settings
            .plates
            .keys()
            .map(|&p| p as i32)
            .collect();
        let centers_air =
            crate::builder::layout::compute_plate_centers(&plate_ids_air, bed_w_air, bed_w_air);
        let mut insts_by_oid_air: BTreeMap<i64, Vec<[f64; 3]>> = BTreeMap::new();
        for (_inst_idx, oid_i, _oname, mesh) in &ctx.object_instance_meshes {
            if let Some((mn, _mx)) = mesh.bbox() {
                insts_by_oid_air.entry(*oid_i).or_default().push(mn);
            }
        }
        for (&pid64, oids) in &plate_objs {
            let pid = pid64 as i32;
            let cx_plate = centers_air
                .get(&pid)
                .map(|c| c.0)
                .unwrap_or(0.5 * bed_w_air);
            let plate_x0 = cx_plate - 0.5 * bed_w_air;
            let mut consumed_air: BTreeMap<i64, usize> = BTreeMap::new();
            for &oid in oids {
                if let Some(mns) = insts_by_oid_air.get(&oid) {
                    let c_i = *consumed_air.get(&oid).unwrap_or(&0);
                    if let Some(&mn) = mns.get(c_i) {
                        consumed_air.insert(oid, c_i + 1);
                        let local_x = mn[0] - plate_x0;
                        if local_x.is_finite()
                            && (-5.0..LEFT_AUX_OUTLET_SAFE_CLEARANCE_MM).contains(&local_x)
                        {
                            warnings.push(format!(
                                "AIRDUCT-04: 盘 {pid} 对象 {:?} 最左边界 X={local_x:.1} mm < {LEFT_AUX_OUTLET_SAFE_CLEARANCE_MM:.0} mm 且辅助风扇={max_used_aux_speed:.0}% > 30%, 如已装左辅助风扇建议右移避开直吹口或限速 <= 30%",
                                name_for(oid)
                            ));
                        }
                    }
                }
            }
        }
    }

    let audited_object_ids: BTreeSet<i64> = ctx
        .model_settings
        .objects
        .iter()
        .filter(|(oid, om)| {
            !om.is_modifier_only
                && ctx
                    .object_bed_meshes
                    .get(oid)
                    .is_some_and(|m| !m.tris.is_empty())
        })
        .map(|(&oid, _)| oid)
        .collect();

    let dedup_fail = dedup_preserve(failures);
    let dedup_warn = dedup_preserve(warnings);
    let fix_actions = build_fix_actions(&dedup_fail, &dedup_warn);
    PanoramicStaticReport {
        passed: dedup_fail.is_empty(),
        failures: dedup_fail,
        warnings: dedup_warn,
        fix_actions,
        pillowing: Some(plw_rep),
        elephant_foot_decisions: efc_decisions,
        checked_gates: checked,
        audited_object_ids,
    }
}
