//! Pillars 10-16 (`WRP`/`TIP`/`MLT`/`LAY`/`DIM`/`PRV`/`SPD`) + `OHC` + Stage-2 (`TSP`/`BSP`/`IRN`/`ILA`/`DLM`)
//! full-stack static + embedded-3MF-mesh audit engine.

use std::collections::{BTreeMap, BTreeSet};

use rayon::prelude::*;
use rustc_hash::FxHashSet;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::archive::context::{
    FASTENERS_CONFIG_ZIP_PATH, PROVENANCE_ZIP_PATH, THREAD_BANDS_CONFIG_ZIP_PATH,
    ThreeMFArchiveContext,
};
use crate::geometry::geom_common::{cross3, norm3, sub3};
use crate::geometry::geom2d::nearest_dist_2d_core;
use crate::geometry::mesh_integrity::{
    IndexedMeshIntegrityReport, analyze_indexed_mesh_integrity_core,
};
use crate::geometry::mesh_topology::analyze_delamination_contour_core;
use crate::geometry::surface_patterns::{
    audit_bottom_surface_pattern_carriers_with_opts, audit_ironing_carriers,
    audit_top_surface_pattern_carriers_with_opts,
};
use crate::physics::ambient::{AmbientEnvironment, solve_ambient_process_adjustments};
use crate::physics::ilf_buildup::solve_anti_stringing_budget;
use crate::physics::interlayer_adhesion::{
    ANNEAL_CREDIT_HARD_LOCK, FAN_COOLING_LAYER_TIME_MIN_OPT_S, InterlayerAdhesionWindowParams,
    get_interlayer_adhesion_spec, is_high_residual_infill, solve_interlayer_adhesion_window,
};
use crate::physics::mechanics_speed::{
    SafeSpeedParams, WarpingMaterialSpec, calc_vlh_squeeze_speed_cap, get_overhang_cooling_spec,
    get_safe_speed_material_spec, get_warping_material_spec, solve_safe_speed_budget,
    solve_tipping_stability_margin, solve_warping_risk_budget,
};
use crate::physics::{OVERHANG_CANTILEVER_50PCT_LIMIT, VLH_THIN_LAYER_MAX_H_NOZZLE_RATIO};
use crate::rules::stock_catalog::{
    FORBIDDEN_DROPPED_BAMBU_KEYS, VALID_OVERHANG_FAN_THRESHOLDS_WITH_100, as_list_csv,
    as_list_str_csv, dual_vals_equal_csv, parse_float_str, parse_float_val, parse_strict_float_str,
    parse_strict_float_val, value_to_trimmed_string,
};

const ILA_FORBIDDEN_SMUGGLE_KEYS: &[&str] = &[
    "close_fan_the_first_x_layers",
    "fan_cooling_layer_time",
    "additional_cooling_fan_speed",
    "fan_min_speed",
    "fan_max_speed",
];

const OHC_FORBIDDEN_LCR_KEYS: &[&str] = &[
    "overhang_fan_threshold",
    "overhang_fan_speed",
    "enable_overhang_bridge_fan",
];

const PLATE_TEMP_PAIRS: &[(&str, &str)] = &[
    ("eng_plate_temp_initial_layer", "eng_plate_temp"),
    ("textured_plate_temp_initial_layer", "textured_plate_temp"),
    ("hot_plate_temp_initial_layer", "hot_plate_temp"),
    ("supertack_plate_temp_initial_layer", "supertack_plate_temp"),
    ("cool_plate_temp_initial_layer", "cool_plate_temp"),
];

const SPD_PROCESS_DUAL_KEYS: &[&str] = &[
    "bridge_speed",
    "overhang_1_4_speed",
    "overhang_2_4_speed",
    "overhang_3_4_speed",
    "overhang_4_4_speed",
    "outer_wall_speed",
    "inner_wall_speed",
    "sparse_infill_speed",
    "internal_solid_infill_speed",
    "gap_infill_speed",
    "top_surface_speed",
    "initial_layer_speed",
    "initial_layer_infill_speed",
    "travel_speed",
    "default_acceleration",
    "outer_wall_acceleration",
    "inner_wall_acceleration",
    "sparse_infill_acceleration",
    "top_surface_acceleration",
    "initial_layer_acceleration",
    "travel_acceleration",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeclaredThreadBand {
    pub object_index: usize,
    pub object_id: i64,
    pub object_name: String,
    pub plate_id: i64,
    pub z_min_mm: f64,
    pub z_max_mm: f64,
    pub pitch_mm: f64,
}

impl DeclaredThreadBand {
    pub fn max_layer_height_mm(&self) -> f64 {
        (self.pitch_mm / 8.0).min(0.16)
    }
}

#[derive(Debug, Clone)]
pub struct SixPillarsStaticOptions<'a> {
    pub plate_centers: &'a BTreeMap<i32, (f64, f64)>,
    pub bed_width_mm: f64,
    pub bed_depth_mm: f64,
    pub enforce_warping_thermal_shock: bool,
    pub min_warping_sf: Option<f64>,
    pub enforce_tipping_stability: bool,
    pub min_tipping_sf: Option<f64>,
    pub max_unbrimmed_slenderness_h_over_d: Option<f64>,
    pub enforce_min_layer_time_cooling: bool,
    pub enforce_plate_layout_safety: bool,
    pub forbid_single_color_prime_tower: bool,
    pub enforce_dimensional_precision: bool,
    pub strict_precision_shrink_window: bool,
    pub enforce_cf_hardened_nozzle: bool,
    pub enforce_provenance_integrity: bool,
    pub enforce_safe_speed_bounds: bool,
    pub forbid_bridge_speedup: bool,
    pub max_spd_outer_wall_speed_mm_s: Option<f64>,
    pub max_spd_outer_wall_accel_mm_s2: Option<f64>,
    pub max_spd_internal_mvs_ratio: Option<f64>,
    pub enforce_overhang_cooling_coupling: bool,
    pub max_overhang_cantilever_for_50pct_fan: Option<f64>,
    pub overhang_cooling_min_area_mm2: f64,
    pub require_detect_overhang_wall: bool,
    pub enforce_top_surface_pattern_tree: bool,
    pub enforce_seamless_bottom_fusion: bool,
    pub enforce_interlayer_adhesion_window: bool,
    pub enforce_delamination_safety: bool,
    pub min_dlm_safety_factor: Option<f64>,
    pub min_ila_as_printed_ratio: Option<f64>,
    pub max_inner_wall_core_temp_drop_c: Option<f64>,
    pub forbid_brim: bool,
    pub ambient: Option<&'a AmbientEnvironment>,
    pub precomputed_mesh_integrity: Option<&'a BTreeMap<i64, IndexedMeshIntegrityReport>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SixPillarsStaticReport {
    pub failures: Vec<String>,
    pub warnings: Vec<String>,
    pub brim_required_object_names: BTreeSet<String>,
    pub brim_required_object_ids: BTreeSet<i64>,
    pub brim_exempt_plate_ids: BTreeSet<i64>,
    pub thread_bands: Vec<DeclaredThreadBand>,
    pub min_warping_sf: Option<f64>,
    pub min_tipping_sf: Option<f64>,
    pub max_extruders_per_plate: usize,
    pub provenance_present: bool,
    pub provenance_sha_valid: bool,
    pub fasteners_sealed: bool,
    pub min_dlm_sf: Option<f64>,
    pub min_ila_ratio: Option<f64>,
    pub top_surface_pattern_passed: bool,
    #[serde(default)]
    pub audited_object_ids: BTreeSet<i64>,
}

fn parse_speed_or_pct(raw: &str, ref_value: Option<f64>) -> (Option<f64>, bool) {
    let s = raw.trim();
    if s.is_empty() {
        return (None, false);
    }
    if let Some(inner) = s.strip_suffix('%') {
        let Some(pv) = parse_strict_float_str(inner.trim()) else {
            return (None, true);
        };
        return match ref_value {
            Some(rv) => (Some(rv * (pv / 100.0)), true),
            None => (Some(pv), true),
        };
    }
    (parse_strict_float_str(s), false)
}

fn expand_accel_value(raw: &str, default_accel: f64) -> Option<f64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(inner) = s.strip_suffix('%') {
        let pv = parse_strict_float_str(inner.trim())?;
        return Some(default_accel * pv / 100.0);
    }
    let fv = parse_strict_float_str(s)?;
    if fv.abs() <= 1e-9 {
        Some(default_accel)
    } else {
        Some(fv)
    }
}

fn resolve_slot_material_spec(
    slot_idx: usize,
    ps: &BTreeMap<String, Value>,
) -> (Option<WarpingMaterialSpec>, String) {
    let f_types = as_list_csv(ps.get("filament_type"));
    let f_names = as_list_csv(ps.get("filament_settings_id"));
    let f_inherits = as_list_csv(ps.get("inherits_group"));
    let ftype = f_types.get(slot_idx).map(|s| s.trim()).unwrap_or("");
    let fname = f_names.get(slot_idx).map(|s| s.trim()).unwrap_or("");
    let finh = f_inherits.get(slot_idx + 1).map(|s| s.trim()).unwrap_or("");
    let cand_label = if !fname.is_empty() {
        fname.to_string()
    } else {
        ftype.to_string()
    };

    let ft_up = ftype.to_uppercase();
    let name_low = format!("{fname} {finh}").to_lowercase();
    if ft_up == "PETG"
        && (name_low.contains("polymaker")
            || name_low.starts_with("poly ")
            || name_low.contains("poly petg"))
    {
        return (get_warping_material_spec("polymaker_petg").ok(), cand_label);
    }
    if ft_up == "PETG-CF" && name_low.contains("bambu") {
        return (get_warping_material_spec("bambu_petg_cf").ok(), cand_label);
    }
    for cand in [ftype, finh, fname] {
        if cand.is_empty() {
            continue;
        }
        if let Ok(spec) = get_warping_material_spec(cand) {
            return (Some(spec), cand_label);
        }
    }
    (None, cand_label)
}

fn is_cf_or_gf_slot(
    slot_idx: usize,
    ps: &BTreeMap<String, Value>,
    spec: Option<&WarpingMaterialSpec>,
) -> bool {
    if spec.is_some_and(|s| s.requires_hardened_nozzle) {
        return true;
    }
    let f_types = as_list_csv(ps.get("filament_type"));
    let f_inherits = as_list_csv(ps.get("inherits_group"));
    let text = format!(
        "{} {}",
        f_types.get(slot_idx).map(String::as_str).unwrap_or(""),
        f_inherits
            .get(slot_idx + 1)
            .map(String::as_str)
            .unwrap_or("")
    )
    .to_uppercase();
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|t| t == "CF" || t == "GF")
}

fn parse_xy_points(raw: Option<&Value>) -> Vec<[f64; 2]> {
    let mut pts = Vec::new();
    for item in as_list_csv(raw) {
        let low = item.to_ascii_lowercase();
        let parts: Vec<&str> = low.split('x').collect();
        if parts.len() == 2
            && let (Some(x), Some(y)) = (
                parse_strict_float_str(parts[0]),
                parse_strict_float_str(parts[1]),
            )
        {
            pts.push([x, y]);
        }
    }
    pts
}

fn split_exclude_polygons(pts: &[[f64; 2]]) -> Vec<Vec<[f64; 2]>> {
    if pts.len() < 3 {
        return Vec::new();
    }
    if pts.len() >= 8 && pts.len().is_multiple_of(4) {
        return pts.chunks(4).map(|c| c.to_vec()).collect();
    }
    vec![pts.to_vec()]
}

fn point_in_polygon_2d(px: f64, py: f64, poly: &[[f64; 2]]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let [xi, yi] = poly[i];
        let [xj, yj] = poly[j];
        if ((yi > py) != (yj > py)) && (px < (xj - xi) * (py - yi) / ((yj - yi) + 1e-18) + xi) {
            inside = !inside;
        }
        j = i;
    }
    inside
}

#[inline]
fn point_to_segment_dist_sq_2d(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let vx = b[0] - a[0];
    let vy = b[1] - a[1];
    let wx = p[0] - a[0];
    let wy = p[1] - a[1];
    let c1 = vx * wx + vy * wy;
    if c1 <= 0.0 {
        return wx * wx + wy * wy;
    }
    let c2 = vx * vx + vy * vy;
    if c2 <= c1 {
        let dx = p[0] - b[0];
        let dy = p[1] - b[1];
        return dx * dx + dy * dy;
    }
    let t = c1 / c2;
    let dx = p[0] - (a[0] + t * vx);
    let dy = p[1] - (a[1] + t * vy);
    dx * dx + dy * dy
}

#[derive(Clone, Copy)]
struct Bvh2dNode {
    bmin: [f64; 2],
    bmax: [f64; 2],
    left: u32,
    right: u32,
    start: u32,
    count: u32,
}

#[derive(Clone, Copy)]
struct Seg2dItem {
    a: [f64; 2],
    b: [f64; 2],
    bmin: [f64; 2],
    bmax: [f64; 2],
    cent: [f64; 2],
}

fn build_seg_bvh_2d(
    items: &mut [Seg2dItem],
    start: usize,
    end: usize,
    nodes: &mut Vec<Bvh2dNode>,
) -> u32 {
    let mut bmin = [f64::INFINITY; 2];
    let mut bmax = [f64::NEG_INFINITY; 2];
    let mut cmin = [f64::INFINITY; 2];
    let mut cmax = [f64::NEG_INFINITY; 2];
    for it in &items[start..end] {
        for k in 0..2 {
            if it.bmin[k] < bmin[k] {
                bmin[k] = it.bmin[k];
            }
            if it.bmax[k] > bmax[k] {
                bmax[k] = it.bmax[k];
            }
            if it.cent[k] < cmin[k] {
                cmin[k] = it.cent[k];
            }
            if it.cent[k] > cmax[k] {
                cmax[k] = it.cent[k];
            }
        }
    }
    let count = end - start;
    let node_idx = nodes.len() as u32;
    nodes.push(Bvh2dNode {
        bmin,
        bmax,
        left: 0,
        right: 0,
        start: start as u32,
        count: 0,
    });
    if count <= 8 {
        nodes[node_idx as usize].count = count as u32;
        return node_idx;
    }
    let ext0 = cmax[0] - cmin[0];
    let ext1 = cmax[1] - cmin[1];
    let axis = usize::from(ext1 > ext0);
    if (cmax[axis] - cmin[axis]) <= 1e-12 {
        nodes[node_idx as usize].count = count as u32;
        return node_idx;
    }
    let mid = start + count / 2;
    items[start..end]
        .select_nth_unstable_by(mid - start, |x, y| x.cent[axis].total_cmp(&y.cent[axis]));
    let left = build_seg_bvh_2d(items, start, mid, nodes);
    let right = build_seg_bvh_2d(items, mid, end, nodes);
    nodes[node_idx as usize].left = left;
    nodes[node_idx as usize].right = right;
    node_idx
}

#[inline]
fn point_aabb_dist_sq_2d(p: [f64; 2], bmin: [f64; 2], bmax: [f64; 2]) -> f64 {
    let dx = (bmin[0] - p[0]).max(0.0).max(p[0] - bmax[0]);
    let dy = (bmin[1] - p[1]).max(0.0).max(p[1] - bmax[1]);
    dx * dx + dy * dy
}

fn min_dist_points_to_segments_2d_bounded(
    pts: &[[f64; 2]],
    segs: &[([f64; 2], [f64; 2])],
    upper_bound: f64,
) -> f64 {
    if pts.is_empty() || segs.is_empty() {
        return upper_bound;
    }
    let mut best_sq = if upper_bound.is_finite() {
        upper_bound * upper_bound
    } else {
        f64::INFINITY
    };
    if segs.len() <= 32 || pts.len() * segs.len() <= 2048 {
        for &p in pts {
            for &(a, b) in segs {
                let dsq = point_to_segment_dist_sq_2d(p, a, b);
                if dsq < best_sq {
                    best_sq = dsq;
                }
            }
        }
        return best_sq.sqrt();
    }

    let mut items: Vec<Seg2dItem> = segs
        .iter()
        .map(|&(a, b)| {
            let bmin = [a[0].min(b[0]), a[1].min(b[1])];
            let bmax = [a[0].max(b[0]), a[1].max(b[1])];
            Seg2dItem {
                a,
                b,
                bmin,
                bmax,
                cent: [0.5 * (bmin[0] + bmax[0]), 0.5 * (bmin[1] + bmax[1])],
            }
        })
        .collect();
    let n_items = items.len();
    let mut nodes: Vec<Bvh2dNode> = Vec::with_capacity(n_items / 2 + 16);
    let root = build_seg_bvh_2d(&mut items, 0, n_items, &mut nodes);

    let mut stack = [(0u32, 0.0_f64); 96];
    for &p in pts {
        let d_root = point_aabb_dist_sq_2d(p, nodes[root as usize].bmin, nodes[root as usize].bmax);
        if d_root >= best_sq {
            continue;
        }
        let mut sp = 0usize;
        stack[sp] = (root, d_root);
        sp += 1;
        while sp > 0 {
            sp -= 1;
            let (nid, d_box) = stack[sp];
            if d_box >= best_sq {
                continue;
            }
            let node = nodes[nid as usize];
            if node.count > 0 {
                let s = node.start as usize;
                let e = s + node.count as usize;
                for it in &items[s..e] {
                    let dsq = point_to_segment_dist_sq_2d(p, it.a, it.b);
                    if dsq < best_sq {
                        best_sq = dsq;
                    }
                }
            } else {
                let l = node.left;
                let r = node.right;
                let dl = point_aabb_dist_sq_2d(p, nodes[l as usize].bmin, nodes[l as usize].bmax);
                let dr = point_aabb_dist_sq_2d(p, nodes[r as usize].bmin, nodes[r as usize].bmax);
                if dl <= dr {
                    if dr < best_sq && sp < stack.len() {
                        stack[sp] = (r, dr);
                        sp += 1;
                    }
                    if dl < best_sq && sp < stack.len() {
                        stack[sp] = (l, dl);
                        sp += 1;
                    }
                } else {
                    if dl < best_sq && sp < stack.len() {
                        stack[sp] = (l, dl);
                        sp += 1;
                    }
                    if dr < best_sq && sp < stack.len() {
                        stack[sp] = (r, dr);
                        sp += 1;
                    }
                }
            }
        }
    }
    best_sq.sqrt()
}

fn min_dist_points_to_segments_2d(pts: &[[f64; 2]], segs: &[([f64; 2], [f64; 2])]) -> f64 {
    min_dist_points_to_segments_2d_bounded(pts, segs, f64::INFINITY)
}

fn min_dist_points_to_polygon(pts: &[[f64; 2]], poly: &[[f64; 2]]) -> f64 {
    if pts.is_empty() || poly.len() < 3 {
        return f64::INFINITY;
    }
    let mut px0 = f64::INFINITY;
    let mut px1 = f64::NEG_INFINITY;
    let mut py0 = f64::INFINITY;
    let mut py1 = f64::NEG_INFINITY;
    for &[x, y] in poly {
        px0 = px0.min(x);
        px1 = px1.max(x);
        py0 = py0.min(y);
        py1 = py1.max(y);
    }
    for &[x, y] in pts {
        if x >= px0 - 1e-6
            && x <= px1 + 1e-6
            && y >= py0 - 1e-6
            && y <= py1 + 1e-6
            && point_in_polygon_2d(x, y, poly)
        {
            return -1.0;
        }
    }
    let n = poly.len();
    let segs: Vec<([f64; 2], [f64; 2])> = (0..n).map(|i| (poly[i], poly[(i + 1) % n])).collect();
    min_dist_points_to_segments_2d(pts, &segs)
}

fn convex_hull_2d(pts: &[[f64; 2]]) -> Vec<[f64; 2]> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut q_set: BTreeSet<(i64, i64)> = BTreeSet::new();
    for &[x, y] in pts {
        q_set.insert(((x * 1e4).round() as i64, (y * 1e4).round() as i64));
    }
    let sorted: Vec<[f64; 2]> = q_set
        .into_iter()
        .map(|(ix, iy)| [ix as f64 / 1e4, iy as f64 / 1e4])
        .collect();
    if sorted.len() < 3 {
        return sorted;
    }
    let cross = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| -> f64 {
        (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
    };
    let mut lower: Vec<[f64; 2]> = Vec::new();
    for &p in &sorted {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 1e-9 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper: Vec<[f64; 2]> = Vec::new();
    for &p in sorted.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 1e-9 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

fn hull_min_width_mm(pts: &[[f64; 2]]) -> f64 {
    let hull = convex_hull_2d(pts);
    let n = hull.len();
    if n < 3 {
        return 0.0;
    }
    let mut min_w = f64::INFINITY;
    for i in 0..n {
        let a = hull[i];
        let b = hull[(i + 1) % n];
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let elen = dx.hypot(dy);
        if elen < 1e-9 {
            continue;
        }
        let nx = -dy / elen;
        let ny = dx / elen;
        let mut pmin = f64::INFINITY;
        let mut pmax = f64::NEG_INFINITY;
        for &[hx, hy] in &hull {
            let proj = hx * nx + hy * ny;
            pmin = pmin.min(proj);
            pmax = pmax.max(proj);
        }
        min_w = min_w.min(pmax - pmin);
    }
    if min_w.is_finite() { min_w } else { 0.0 }
}

fn estimate_outer_corner_radius_mm(bed_pts_xy: &[[f64; 2]]) -> f64 {
    let hull = convex_hull_2d(bed_pts_xy);
    let n = hull.len();
    if n < 3 {
        return 0.0;
    }
    let mut min_r = 25.0_f64;
    for i in 0..n {
        let p_prev = hull[(i + n - 1) % n];
        let p_cur = hull[i];
        let p_next = hull[(i + 1) % n];
        let v1 = [p_cur[0] - p_prev[0], p_cur[1] - p_prev[1]];
        let v2 = [p_next[0] - p_cur[0], p_next[1] - p_cur[1]];
        let l1 = v1[0].hypot(v1[1]);
        let l2 = v2[0].hypot(v2[1]);
        if l1 < 1e-6 || l2 < 1e-6 {
            continue;
        }
        let cos_t = ((v1[0] * v2[0] + v1[1] * v2[1]) / (l1 * l2)).clamp(-1.0, 1.0);
        let turn_rad = cos_t.acos();
        let turn_deg = turn_rad.to_degrees();
        if turn_deg < 1.0 {
            continue;
        }
        if turn_deg >= 50.0 && l1 >= 4.0 && l2 >= 4.0 {
            return 0.0;
        }
        let chord = l1.min(l2);
        let r_est = if turn_deg >= 35.0 {
            chord / (2.0 * (0.5 * turn_rad).tan()).max(1e-6)
        } else {
            chord / (2.0 * (0.5 * turn_rad).sin()).max(1e-6)
        };
        if r_est < min_r {
            min_r = r_est;
        }
    }
    min_r.clamp(0.0, 25.0)
}

type Seg2d = ([f64; 2], [f64; 2]);

fn unique_edges_in_aabb(
    verts_xy: &[[f64; 2]],
    tris: &[[u32; 3]],
    x0: f64,
    x1: f64,
    y0: f64,
    y1: f64,
) -> (Vec<[u32; 3]>, Vec<Seg2d>) {
    let mut t_sub = Vec::new();
    let mut edge_set: FxHashSet<(i64, i64, i64, i64)> = FxHashSet::default();
    for &[i0, i1, i2] in tris {
        let (Some(&p0), Some(&p1), Some(&p2)) = (
            verts_xy.get(i0 as usize),
            verts_xy.get(i1 as usize),
            verts_xy.get(i2 as usize),
        ) else {
            continue;
        };
        let tx0 = p0[0].min(p1[0]).min(p2[0]);
        let tx1 = p0[0].max(p1[0]).max(p2[0]);
        let ty0 = p0[1].min(p1[1]).min(p2[1]);
        let ty1 = p0[1].max(p1[1]).max(p2[1]);
        if tx1 < x0 || tx0 > x1 || ty1 < y0 || ty0 > y1 {
            continue;
        }
        t_sub.push([i0, i1, i2]);
        for (a, b) in [(p0, p1), (p1, p2), (p2, p0)] {
            let ax = (a[0] * 1e4).round() as i64;
            let ay = (a[1] * 1e4).round() as i64;
            let bx = (b[0] * 1e4).round() as i64;
            let by = (b[1] * 1e4).round() as i64;
            if ax == bx && ay == by {
                continue;
            }
            let (s0x, s0y, s1x, s1y) = if (ax, ay) <= (bx, by) {
                (ax, ay, bx, by)
            } else {
                (bx, by, ax, ay)
            };
            let ex0 = (s0x.min(s1x) as f64) / 1e4;
            let ex1 = (s0x.max(s1x) as f64) / 1e4;
            let ey0 = (s0y.min(s1y) as f64) / 1e4;
            let ey1 = (s0y.max(s1y) as f64) / 1e4;
            if ex1 >= x0 && ex0 <= x1 && ey1 >= y0 && ey0 <= y1 {
                edge_set.insert((s0x, s0y, s1x, s1y));
            }
        }
    }
    let mut keys: Vec<(i64, i64, i64, i64)> = edge_set.into_iter().collect();
    keys.sort_unstable();
    let segs = keys
        .into_iter()
        .map(|(a, b, c, d)| {
            (
                [a as f64 / 1e4, b as f64 / 1e4],
                [c as f64 / 1e4, d as f64 / 1e4],
            )
        })
        .collect();
    (t_sub, segs)
}

#[inline]
fn seg_pair_intersects_2d(
    pa: ([f64; 2], [f64; 2]),
    amin: [f64; 2],
    amax: [f64; 2],
    pb: ([f64; 2], [f64; 2]),
    bmin: [f64; 2],
    bmax: [f64; 2],
) -> bool {
    if amax[0] < bmin[0] - 1e-9
        || bmax[0] < amin[0] - 1e-9
        || amax[1] < bmin[1] - 1e-9
        || bmax[1] < amin[1] - 1e-9
    {
        return false;
    }
    let (pa0, pa1) = pa;
    let (pb0, pb1) = pb;
    let rx = pa1[0] - pa0[0];
    let ry = pa1[1] - pa0[1];
    let sx = pb1[0] - pb0[0];
    let sy = pb1[1] - pb0[1];
    let rxs = rx * sy - ry * sx;
    let qmpx = pb0[0] - pa0[0];
    let qmpy = pb0[1] - pa0[1];
    let qmpxr = qmpx * ry - qmpy * rx;
    if rxs.abs() > 1e-12 {
        let qmpxs = qmpx * sy - qmpy * sx;
        let t = qmpxs / rxs;
        let u = qmpxr / rxs;
        (-1e-9..=1.0 + 1e-9).contains(&t) && (-1e-9..=1.0 + 1e-9).contains(&u)
    } else {
        qmpxr.abs() <= 1e-7
    }
}

fn segments_intersect_2d(segs_a: &[([f64; 2], [f64; 2])], segs_b: &[([f64; 2], [f64; 2])]) -> bool {
    if segs_a.is_empty() || segs_b.is_empty() {
        return false;
    }
    if segs_a.len() * segs_b.len() <= 4096 {
        for &(pa0, pa1) in segs_a {
            let amin = [pa0[0].min(pa1[0]), pa0[1].min(pa1[1])];
            let amax = [pa0[0].max(pa1[0]), pa0[1].max(pa1[1])];
            for &(pb0, pb1) in segs_b {
                let bmin = [pb0[0].min(pb1[0]), pb0[1].min(pb1[1])];
                let bmax = [pb0[0].max(pb1[0]), pb0[1].max(pb1[1])];
                if seg_pair_intersects_2d((pa0, pa1), amin, amax, (pb0, pb1), bmin, bmax) {
                    return true;
                }
            }
        }
        return false;
    }

    let mut items: Vec<Seg2dItem> = segs_b
        .iter()
        .map(|&(a, b)| {
            let bmin = [a[0].min(b[0]), a[1].min(b[1])];
            let bmax = [a[0].max(b[0]), a[1].max(b[1])];
            Seg2dItem {
                a,
                b,
                bmin,
                bmax,
                cent: [0.5 * (bmin[0] + bmax[0]), 0.5 * (bmin[1] + bmax[1])],
            }
        })
        .collect();
    let n_items = items.len();
    let mut nodes: Vec<Bvh2dNode> = Vec::with_capacity(n_items / 2 + 16);
    let root = build_seg_bvh_2d(&mut items, 0, n_items, &mut nodes);

    let mut stack = [0u32; 96];
    for &(pa0, pa1) in segs_a {
        let amin = [pa0[0].min(pa1[0]), pa0[1].min(pa1[1])];
        let amax = [pa0[0].max(pa1[0]), pa0[1].max(pa1[1])];
        let rn = &nodes[root as usize];
        if amax[0] < rn.bmin[0] - 1e-9
            || rn.bmax[0] < amin[0] - 1e-9
            || amax[1] < rn.bmin[1] - 1e-9
            || rn.bmax[1] < amin[1] - 1e-9
        {
            continue;
        }
        let mut sp = 1usize;
        stack[0] = root;
        while sp > 0 {
            sp -= 1;
            let node = nodes[stack[sp] as usize];
            if node.count > 0 {
                let s = node.start as usize;
                let e = s + node.count as usize;
                for it in &items[s..e] {
                    if seg_pair_intersects_2d(
                        (pa0, pa1),
                        amin,
                        amax,
                        (it.a, it.b),
                        it.bmin,
                        it.bmax,
                    ) {
                        return true;
                    }
                }
            } else {
                for child in [node.left, node.right] {
                    let cn = &nodes[child as usize];
                    if amax[0] >= cn.bmin[0] - 1e-9
                        && cn.bmax[0] >= amin[0] - 1e-9
                        && amax[1] >= cn.bmin[1] - 1e-9
                        && cn.bmax[1] >= amin[1] - 1e-9
                        && sp < stack.len()
                    {
                        stack[sp] = child;
                        sp += 1;
                    }
                }
            }
        }
    }
    false
}

#[derive(Clone, Copy)]
struct Tri2dItem {
    a: [f64; 2],
    b: [f64; 2],
    c: [f64; 2],
    bmin: [f64; 2],
    bmax: [f64; 2],
    cent: [f64; 2],
}

fn build_tri_bvh_2d(
    items: &mut [Tri2dItem],
    start: usize,
    end: usize,
    nodes: &mut Vec<Bvh2dNode>,
) -> u32 {
    let mut bmin = [f64::INFINITY; 2];
    let mut bmax = [f64::NEG_INFINITY; 2];
    let mut cmin = [f64::INFINITY; 2];
    let mut cmax = [f64::NEG_INFINITY; 2];
    for it in &items[start..end] {
        for k in 0..2 {
            if it.bmin[k] < bmin[k] {
                bmin[k] = it.bmin[k];
            }
            if it.bmax[k] > bmax[k] {
                bmax[k] = it.bmax[k];
            }
            if it.cent[k] < cmin[k] {
                cmin[k] = it.cent[k];
            }
            if it.cent[k] > cmax[k] {
                cmax[k] = it.cent[k];
            }
        }
    }
    let count = end - start;
    let node_idx = nodes.len() as u32;
    nodes.push(Bvh2dNode {
        bmin,
        bmax,
        left: 0,
        right: 0,
        start: start as u32,
        count: 0,
    });
    if count <= 8 {
        nodes[node_idx as usize].count = count as u32;
        return node_idx;
    }
    let ext0 = cmax[0] - cmin[0];
    let ext1 = cmax[1] - cmin[1];
    let axis = usize::from(ext1 > ext0);
    if (cmax[axis] - cmin[axis]) <= 1e-12 {
        nodes[node_idx as usize].count = count as u32;
        return node_idx;
    }
    let mid = start + count / 2;
    items[start..end]
        .select_nth_unstable_by(mid - start, |x, y| x.cent[axis].total_cmp(&y.cent[axis]));
    let left = build_tri_bvh_2d(items, start, mid, nodes);
    let right = build_tri_bvh_2d(items, mid, end, nodes);
    nodes[node_idx as usize].left = left;
    nodes[node_idx as usize].right = right;
    node_idx
}

fn any_point_in_triangles_2d(pts: &[[f64; 2]], verts_xy: &[[f64; 2]], tris: &[[u32; 3]]) -> bool {
    if pts.is_empty() || tris.is_empty() {
        return false;
    }
    let mut px0 = f64::INFINITY;
    let mut px1 = f64::NEG_INFINITY;
    let mut py0 = f64::INFINITY;
    let mut py1 = f64::NEG_INFINITY;
    for &[x, y] in pts {
        px0 = px0.min(x);
        px1 = px1.max(x);
        py0 = py0.min(y);
        py1 = py1.max(y);
    }
    let mut kept: Vec<Tri2dItem> = Vec::new();
    for &[i0, i1, i2] in tris {
        let (Some(&a), Some(&b), Some(&c)) = (
            verts_xy.get(i0 as usize),
            verts_xy.get(i1 as usize),
            verts_xy.get(i2 as usize),
        ) else {
            continue;
        };
        let area2 = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if area2.abs() <= 1e-8 {
            continue;
        }
        let tx0 = a[0].min(b[0]).min(c[0]);
        let tx1 = a[0].max(b[0]).max(c[0]);
        let ty0 = a[1].min(b[1]).min(c[1]);
        let ty1 = a[1].max(b[1]).max(c[1]);
        if tx1 < px0 - 1e-6 || tx0 > px1 + 1e-6 || ty1 < py0 - 1e-6 || ty0 > py1 + 1e-6 {
            continue;
        }
        kept.push(Tri2dItem {
            a,
            b,
            c,
            bmin: [tx0, ty0],
            bmax: [tx1, ty1],
            cent: [0.5 * (tx0 + tx1), 0.5 * (ty0 + ty1)],
        });
    }
    if kept.is_empty() {
        return false;
    }
    if pts.len() * kept.len() <= 4096 {
        for &p in pts {
            for it in &kept {
                if p[0] < it.bmin[0] - 1e-7
                    || p[0] > it.bmax[0] + 1e-7
                    || p[1] < it.bmin[1] - 1e-7
                    || p[1] > it.bmax[1] + 1e-7
                {
                    continue;
                }
                let d0 =
                    (it.b[0] - it.a[0]) * (p[1] - it.a[1]) - (it.b[1] - it.a[1]) * (p[0] - it.a[0]);
                let d1 =
                    (it.c[0] - it.b[0]) * (p[1] - it.b[1]) - (it.c[1] - it.b[1]) * (p[0] - it.b[0]);
                let d2 =
                    (it.a[0] - it.c[0]) * (p[1] - it.c[1]) - (it.a[1] - it.c[1]) * (p[0] - it.c[0]);
                let has_neg = d0 < -1e-7 || d1 < -1e-7 || d2 < -1e-7;
                let has_pos = d0 > 1e-7 || d1 > 1e-7 || d2 > 1e-7;
                if !(has_neg && has_pos) {
                    return true;
                }
            }
        }
        return false;
    }

    let n_kept = kept.len();
    let mut nodes: Vec<Bvh2dNode> = Vec::with_capacity(n_kept / 2 + 16);
    let root = build_tri_bvh_2d(&mut kept, 0, n_kept, &mut nodes);
    let mut stack = [0u32; 96];
    for &p in pts {
        let rn = &nodes[root as usize];
        if p[0] < rn.bmin[0] - 1e-7
            || p[0] > rn.bmax[0] + 1e-7
            || p[1] < rn.bmin[1] - 1e-7
            || p[1] > rn.bmax[1] + 1e-7
        {
            continue;
        }
        let mut sp = 1usize;
        stack[0] = root;
        while sp > 0 {
            sp -= 1;
            let node = nodes[stack[sp] as usize];
            if node.count > 0 {
                let s = node.start as usize;
                let e = s + node.count as usize;
                for it in &kept[s..e] {
                    if p[0] < it.bmin[0] - 1e-7
                        || p[0] > it.bmax[0] + 1e-7
                        || p[1] < it.bmin[1] - 1e-7
                        || p[1] > it.bmax[1] + 1e-7
                    {
                        continue;
                    }
                    let d0 = (it.b[0] - it.a[0]) * (p[1] - it.a[1])
                        - (it.b[1] - it.a[1]) * (p[0] - it.a[0]);
                    let d1 = (it.c[0] - it.b[0]) * (p[1] - it.b[1])
                        - (it.c[1] - it.b[1]) * (p[0] - it.b[0]);
                    let d2 = (it.a[0] - it.c[0]) * (p[1] - it.c[1])
                        - (it.a[1] - it.c[1]) * (p[0] - it.c[0]);
                    let has_neg = d0 < -1e-7 || d1 < -1e-7 || d2 < -1e-7;
                    let has_pos = d0 > 1e-7 || d1 > 1e-7 || d2 > 1e-7;
                    if !(has_neg && has_pos) {
                        return true;
                    }
                }
            } else {
                for child in [node.left, node.right] {
                    let cn = &nodes[child as usize];
                    if p[0] >= cn.bmin[0] - 1e-7
                        && p[0] <= cn.bmax[0] + 1e-7
                        && p[1] >= cn.bmin[1] - 1e-7
                        && p[1] <= cn.bmax[1] + 1e-7
                        && sp < stack.len()
                    {
                        stack[sp] = child;
                        sp += 1;
                    }
                }
            }
        }
    }
    false
}

fn unique_quant_pts(segs: &[([f64; 2], [f64; 2])], fallback: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut set: FxHashSet<(i64, i64)> = FxHashSet::default();
    if !segs.is_empty() {
        for &(a, b) in segs {
            set.insert(((a[0] * 1e4).round() as i64, (a[1] * 1e4).round() as i64));
            set.insert(((b[0] * 1e4).round() as i64, (b[1] * 1e4).round() as i64));
        }
    } else {
        for &[x, y] in fallback {
            set.insert(((x * 1e4).round() as i64, (y * 1e4).round() as i64));
        }
    }
    let mut keys: Vec<(i64, i64)> = set.into_iter().collect();
    keys.sort_unstable();
    keys.into_iter()
        .map(|(x, y)| [x as f64 / 1e4, y as f64 / 1e4])
        .collect()
}

fn exact_2d_mesh_clearance_mm(
    verts_a: &[[f64; 3]],
    tris_a: &[[u32; 3]],
    verts_b: &[[f64; 3]],
    tris_b: &[[u32; 3]],
    search_margin_mm: f64,
) -> f64 {
    if verts_a.is_empty() || verts_b.is_empty() {
        return f64::INFINITY;
    }
    let ax: Vec<[f64; 2]> = verts_a.iter().map(|v| [v[0], v[1]]).collect();
    let bx: Vec<[f64; 2]> = verts_b.iter().map(|v| [v[0], v[1]]).collect();
    let (mut a_x0, mut a_x1, mut a_y0, mut a_y1) = (
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
    );
    for &[x, y] in &ax {
        a_x0 = a_x0.min(x);
        a_x1 = a_x1.max(x);
        a_y0 = a_y0.min(y);
        a_y1 = a_y1.max(y);
    }
    let (mut b_x0, mut b_x1, mut b_y0, mut b_y1) = (
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
    );
    for &[x, y] in &bx {
        b_x0 = b_x0.min(x);
        b_x1 = b_x1.max(x);
        b_y0 = b_y0.min(y);
        b_y1 = b_y1.max(y);
    }
    let aabb_gap = (a_x0 - b_x1)
        .max(b_x0 - a_x1)
        .max(a_y0 - b_y1)
        .max(b_y0 - a_y1);
    let margin = search_margin_mm.max(2.5);
    let mut ov_x0 = a_x0.max(b_x0) - margin;
    let mut ov_x1 = a_x1.min(b_x1) + margin;
    let mut ov_y0 = a_y0.max(b_y0) - margin;
    let mut ov_y1 = a_y1.min(b_y1) + margin;
    if ov_x0 > ov_x1 {
        let mid_x = 0.5 * (a_x0.max(b_x0) + a_x1.min(b_x1));
        ov_x0 = mid_x - (aabb_gap + margin);
        ov_x1 = mid_x + (aabb_gap + margin);
    }
    if ov_y0 > ov_y1 {
        let mid_y = 0.5 * (a_y0.max(b_y0) + a_y1.min(b_y1));
        ov_y0 = mid_y - (aabb_gap + margin);
        ov_y1 = mid_y + (aabb_gap + margin);
    }

    let (ta_sub, segs_a) = unique_edges_in_aabb(&ax, tris_a, ov_x0, ov_x1, ov_y0, ov_y1);
    let (tb_sub, segs_b) = unique_edges_in_aabb(&bx, tris_b, ov_x0, ov_x1, ov_y0, ov_y1);
    let pts_a = unique_quant_pts(&segs_a, &ax);
    let pts_b = unique_quant_pts(&segs_b, &bx);

    if aabb_gap <= 1e-6 {
        if !ta_sub.is_empty() && any_point_in_triangles_2d(&pts_b, &ax, &ta_sub) {
            return 0.0;
        }
        if !tb_sub.is_empty() && any_point_in_triangles_2d(&pts_a, &bx, &tb_sub) {
            return 0.0;
        }
        if segments_intersect_2d(&segs_a, &segs_b) {
            return 0.0;
        }
    }

    let mut d_best = f64::INFINITY;
    if !pts_a.is_empty()
        && !pts_b.is_empty()
        && let Ok(dists) = nearest_dist_2d_core(&pts_a, &pts_b)
        && let Some(mn) = dists.into_iter().reduce(f64::min)
    {
        d_best = d_best.min(mn);
    }
    if !pts_a.is_empty() && !segs_b.is_empty() {
        d_best = d_best.min(min_dist_points_to_segments_2d_bounded(
            &pts_a, &segs_b, d_best,
        ));
    }
    if !pts_b.is_empty() && !segs_a.is_empty() {
        d_best = d_best.min(min_dist_points_to_segments_2d_bounded(
            &pts_b, &segs_a, d_best,
        ));
    }
    d_best
}

fn extract_bed_subset(
    verts: &[[f64; 3]],
    tris: &[[u32; 3]],
    z_tol_mm: f64,
) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
    if verts.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let z_min = verts.iter().map(|v| v[2]).fold(f64::INFINITY, f64::min);
    let mut idx_map = vec![u32::MAX; verts.len()];
    let mut bed_verts = Vec::new();
    for (i, &v) in verts.iter().enumerate() {
        if v[2] <= z_min + z_tol_mm {
            idx_map[i] = bed_verts.len() as u32;
            bed_verts.push(v);
        }
    }
    if bed_verts.is_empty() {
        return (verts.to_vec(), tris.to_vec());
    }
    let mut bed_tris = Vec::new();
    for &[i0, i1, i2] in tris {
        let (m0, m1, m2) = (
            idx_map.get(i0 as usize).copied().unwrap_or(u32::MAX),
            idx_map.get(i1 as usize).copied().unwrap_or(u32::MAX),
            idx_map.get(i2 as usize).copied().unwrap_or(u32::MAX),
        );
        if m0 != u32::MAX && m1 != u32::MAX && m2 != u32::MAX {
            bed_tris.push([m0, m1, m2]);
        }
    }
    (bed_verts, bed_tris)
}

fn check_intervals_cover(
    intervals: &[(f64, f64)],
    target_z0: f64,
    target_z1: f64,
    tol: f64,
) -> bool {
    let req0 = target_z0 + tol;
    let req1 = target_z1 - tol;
    if req1 <= req0 {
        return true;
    }
    let mut segs: Vec<(f64, f64)> = intervals.iter().copied().filter(|&(a, b)| b > a).collect();
    segs.sort_by(|x, y| x.0.total_cmp(&y.0).then_with(|| x.1.total_cmp(&y.1)));
    let mut cur = req0;
    for (a, b) in segs {
        if a > cur + 1e-4 {
            return false;
        }
        if b > cur {
            cur = b;
        }
        if cur >= req1 - 1e-4 {
            return true;
        }
    }
    cur >= req1 - 1e-4
}

fn dropped_tag(k_name: &str) -> &'static str {
    match k_name {
        "filament_shrinkage_compensation" => "DIM-03/PRV-02",
        "internal_bridge_speed" | "internal_solid_infill_acceleration" => "SPD-02/PRV-02",
        "close_fan_the_first_layers" => "ILA-01/PRV-02",
        _ => "PRV-02",
    }
}

struct PlateItemGeom {
    name: String,
    verts: Vec<[f64; 3]>,
    tris: Vec<[u32; 3]>,
    bed_verts: Vec<[f64; 3]>,
    bed_tris: Vec<[u32; 3]>,
    brim_w: f64,
    aabb: (f64, f64, f64, f64),
}

pub(crate) fn verify_provenance_integrity_core(
    ctx: &ThreeMFArchiveContext,
) -> (bool, bool, bool, Vec<String>) {
    let mut failures = Vec::new();
    let prov_present = ctx.member_names.contains(PROVENANCE_ZIP_PATH);
    let mut prov_sha_ok = false;
    let prov_obj = ctx.provenance.as_ref().and_then(Value::as_object);
    if !prov_present || prov_obj.is_none() {
        failures.push(format!(
            "PRV-03: 缺少 {PROVENANCE_ZIP_PATH} 确定性构建指纹 (疑似经 Bambu Studio GUI 脏回存剥离或非标准生成)"
        ));
    } else if let Some(prov_data) = prov_obj {
        let schema_ok = prov_data.get("schema_version").and_then(Value::as_i64) == Some(1);
        let gen_ok = matches!(
            prov_data.get("generator").and_then(Value::as_str),
            Some("hardware_kit.bambu_3mf" | "m3f.builder")
        );
        if !schema_ok || !gen_ok {
            failures.push(format!(
                "PRV-04: {PROVENANCE_ZIP_PATH} schema_version/generator 非法: schema={:?}, generator={:?}",
                prov_data.get("schema_version"),
                prov_data.get("generator")
            ));
        }
        let mut sha_ok = schema_ok && gen_ok;
        let actual_cfg_members: Vec<String> = ctx
            .member_names
            .iter()
            .filter(|m| {
                m.starts_with("Metadata/")
                    && (m.ends_with(".config") || m.as_str() == "Metadata/layer_config_ranges.xml")
            })
            .cloned()
            .collect();
        match prov_data.get("config_sha256").and_then(Value::as_object) {
            Some(cfg_map) if !cfg_map.is_empty() => {
                let map_keys: Vec<String> = cfg_map.keys().cloned().collect();
                if map_keys != actual_cfg_members {
                    sha_ok = false;
                    let actual_set: BTreeSet<&String> = actual_cfg_members.iter().collect();
                    let map_set: BTreeSet<&String> = map_keys.iter().collect();
                    let missing: Vec<&String> = actual_set.difference(&map_set).copied().collect();
                    let extra: Vec<&String> = map_set.difference(&actual_set).copied().collect();
                    failures.push(format!(
                        "PRV-04: {PROVENANCE_ZIP_PATH} config_sha256 文件清单与压缩包不匹配 (missing={missing:?}, extra={extra:?})"
                    ));
                }
                for m_name in &actual_cfg_members {
                    if let Some(exp_val) = cfg_map.get(m_name) {
                        let exp_str = value_to_trimmed_string(exp_val);
                        let actual_hash = ctx
                            .member_sha256
                            .get(m_name)
                            .map(String::as_str)
                            .unwrap_or("");
                        if exp_str != actual_hash {
                            sha_ok = false;
                            let e_pre = &exp_str[..exp_str.len().min(12)];
                            let a_pre = &actual_hash[..actual_hash.len().min(12)];
                            failures.push(format!(
                                "PRV-04: {m_name} SHA-256 与 {PROVENANCE_ZIP_PATH} 不一致 (期望 {e_pre}..., 实测 {a_pre}..., 疑似篡改或脏回存)"
                            ));
                        }
                    }
                }
            }
            _ => {
                sha_ok = false;
                failures.push(format!(
                    "PRV-04: {PROVENANCE_ZIP_PATH} 缺少有效 config_sha256 摘要表"
                ));
            }
        }

        let actual_model_members: Vec<String> = ctx
            .member_names
            .iter()
            .filter(|m| m.starts_with("3D/") && m.ends_with(".model"))
            .cloned()
            .collect();
        match prov_data.get("model_sha256").and_then(Value::as_object) {
            Some(mod_map) if !mod_map.is_empty() => {
                let map_keys: Vec<String> = mod_map.keys().cloned().collect();
                if map_keys != actual_model_members {
                    sha_ok = false;
                    failures.push(format!(
                        "PRV-04: {PROVENANCE_ZIP_PATH} model_sha256 网格清单与压缩包不匹配"
                    ));
                }
                for m_name in &actual_model_members {
                    if let Some(exp_val) = mod_map.get(m_name) {
                        let exp_str = value_to_trimmed_string(exp_val);
                        let actual_hash = ctx
                            .member_sha256
                            .get(m_name)
                            .map(String::as_str)
                            .unwrap_or("");
                        if exp_str != actual_hash {
                            sha_ok = false;
                            failures.push(format!(
                                "PRV-04: 3D 网格 {m_name} SHA-256 与 {PROVENANCE_ZIP_PATH} 不一致 (疑似换网篡改)"
                            ));
                        }
                    }
                }
            }
            _ => {
                sha_ok = false;
                failures.push(format!(
                    "PRV-04: {PROVENANCE_ZIP_PATH} 缺少 3D/*.model 防篡改摘要 model_sha256"
                ));
            }
        }

        if !ctx.member_names.contains(THREAD_BANDS_CONFIG_ZIP_PATH)
            || ctx.thread_bands_raw.is_none()
        {
            sha_ok = false;
            failures.push(format!(
                "PRV-04: 缺少 {THREAD_BANDS_CONFIG_ZIP_PATH} 螺纹带双载体存根 (阻断单边篡改 provenance.json)"
            ));
        } else if let Some(tb_obj) = ctx.thread_bands_raw.as_ref().and_then(Value::as_object)
            && prov_data.get("thread_bands") != tb_obj.get("thread_bands")
        {
            sha_ok = false;
            failures.push(format!(
                "PRV-04: {PROVENANCE_ZIP_PATH}.thread_bands 与 {THREAD_BANDS_CONFIG_ZIP_PATH} 不一致 (疑似清零螺纹带绕过 DIM-04)"
            ));
        }
        if prov_data.get("fasteners").is_some() {
            if !ctx.member_names.contains(FASTENERS_CONFIG_ZIP_PATH) || ctx.fasteners_raw.is_none()
            {
                sha_ok = false;
                failures.push(format!(
                    "PRV-06: 缺少 {FASTENERS_CONFIG_ZIP_PATH} 紧固件双载体存根 (阻断单边篡改 provenance.json)"
                ));
            } else if let Some(f_obj) = ctx.fasteners_raw.as_ref().and_then(Value::as_object)
                && prov_data.get("fasteners") != f_obj.get("objects")
            {
                sha_ok = false;
                failures.push(format!(
                    "PRV-06: {PROVENANCE_ZIP_PATH}.fasteners 与 {FASTENERS_CONFIG_ZIP_PATH} 不一致 (疑似篡改螺丝/热熔孔声明绕过 HSI)"
                ));
            }
        }
        prov_sha_ok = sha_ok;
    }

    let fasteners_sealed = prov_sha_ok
        && ctx.member_names.contains(FASTENERS_CONFIG_ZIP_PATH)
        && ctx.fasteners_raw.is_some()
        && ctx
            .provenance
            .as_ref()
            .and_then(|v| v.get("config_sha256"))
            .and_then(|m| m.get(FASTENERS_CONFIG_ZIP_PATH))
            .is_some();
    (prov_present, prov_sha_ok, fasteners_sealed, failures)
}

pub fn audit_six_pillars_static(
    ctx: &ThreeMFArchiveContext,
    opts: &SixPillarsStaticOptions<'_>,
) -> SixPillarsStaticReport {
    let mut failures: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut brim_required_names: BTreeSet<String> = BTreeSet::new();
    let mut brim_required_ids: BTreeSet<i64> = BTreeSet::new();
    let mut brim_exempt_plates: BTreeSet<i64> = BTreeSet::new();
    let mut declared_thread_bands: Vec<DeclaredThreadBand> = Vec::new();
    let mut min_warp_sf_obs: Option<f64> = None;
    let mut min_tip_sf_obs: Option<f64> = None;
    let mut min_dlm_sf_obs: Option<f64> = None;
    let mut min_ila_ratio_obs: Option<f64> = None;
    let mut tsp_passed = true;
    let mut max_ext_per_plate: usize = 1;
    let mut prov_present = false;
    let mut prov_sha_ok = false;

    let any_enabled = opts.enforce_warping_thermal_shock
        || opts.enforce_tipping_stability
        || opts.enforce_min_layer_time_cooling
        || opts.enforce_plate_layout_safety
        || opts.forbid_single_color_prime_tower
        || opts.enforce_dimensional_precision
        || opts.enforce_cf_hardened_nozzle
        || opts.enforce_provenance_integrity
        || opts.enforce_safe_speed_bounds
        || opts.forbid_bridge_speedup
        || opts.enforce_overhang_cooling_coupling
        || opts.require_detect_overhang_wall
        || opts.enforce_top_surface_pattern_tree
        || opts.enforce_interlayer_adhesion_window
        || opts.enforce_delamination_safety;
    if !any_enabled {
        return SixPillarsStaticReport {
            failures,
            warnings,
            brim_required_object_names: brim_required_names,
            brim_required_object_ids: brim_required_ids,
            brim_exempt_plate_ids: brim_exempt_plates,
            thread_bands: declared_thread_bands,
            min_warping_sf: None,
            min_tipping_sf: None,
            max_extruders_per_plate: 1,
            provenance_present: false,
            provenance_sha_valid: false,
            fasteners_sealed: false,
            min_dlm_sf: None,
            min_ila_ratio: None,
            top_surface_pattern_passed: true,
            audited_object_ids: BTreeSet::new(),
        };
    }
    let mut six_audited_oids: BTreeSet<i64> = BTreeSet::new();

    let ps = &ctx.project_settings;
    let proc_snap = ctx.process_settings.as_ref();
    let fil_snaps = &ctx.filament_settings;
    let f_types = as_list_csv(ps.get("filament_type"));
    let n_slots = f_types.len();
    let bed_type_raw = ps
        .get("curr_bed_type")
        .map(value_to_trimmed_string)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Engineering Plate".to_string());
    let global_brim_type = ps
        .get("brim_type")
        .map(value_to_trimmed_string)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "no_brim".to_string())
        .to_ascii_lowercase();
    let global_brim_width = parse_float_val(ps.get("brim_width")).unwrap_or(5.0);
    let global_brim_gap = parse_float_val(ps.get("brim_object_gap")).unwrap_or(0.10);
    let wall_loops_i = parse_float_val(ps.get("wall_loops"))
        .map(|v| (v.round() as i64).max(1) as usize)
        .unwrap_or(4);
    let infill_frac = parse_float_val(ps.get("sparse_infill_density"))
        .map(|v| (v / 100.0).clamp(0.0, 1.0))
        .unwrap_or(0.20);

    // ------------------------------------------------------------------
    // 1. Provenance & thread_bands loading
    // ------------------------------------------------------------------
    if ctx.member_names.contains(PROVENANCE_ZIP_PATH) {
        prov_present = true;
        if let Some(ref err) = ctx.provenance_parse_error
            && opts.enforce_provenance_integrity
        {
            failures.push(format!("PRV-03: {PROVENANCE_ZIP_PATH} JSON 损坏: {err}"));
        }
    }
    if ctx.member_names.contains(THREAD_BANDS_CONFIG_ZIP_PATH)
        && let Some(ref err) = ctx.thread_bands_parse_error
        && opts.enforce_provenance_integrity
    {
        failures.push(format!(
            "PRV-04: {THREAD_BANDS_CONFIG_ZIP_PATH} JSON 损坏: {err}"
        ));
    }
    if ctx.member_names.contains(FASTENERS_CONFIG_ZIP_PATH)
        && let Some(ref err) = ctx.fasteners_parse_error
        && opts.enforce_provenance_integrity
    {
        failures.push(format!(
            "PRV-06: {FASTENERS_CONFIG_ZIP_PATH} JSON 损坏: {err}"
        ));
    }

    let mut raw_tb_items: Vec<&Value> = Vec::new();
    if let Some(Value::Object(m)) = ctx.thread_bands_raw.as_ref()
        && let Some(Value::Array(arr)) = m.get("thread_bands")
    {
        raw_tb_items.extend(arr.iter());
    }
    if let Some(Value::Object(m)) = ctx.provenance.as_ref()
        && let Some(Value::Array(arr)) = m.get("thread_bands")
    {
        raw_tb_items.extend(arr.iter());
    }
    let mut seen_tb: BTreeSet<(usize, i64, String, i64, u64, u64, u64)> = BTreeSet::new();
    for item in raw_tb_items {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(oi_i64) = obj.get("object_index").and_then(Value::as_i64) else {
            continue;
        };
        if oi_i64 < 0 {
            continue;
        }
        let oi = oi_i64 as usize;
        let oid = obj
            .get("object_id")
            .and_then(Value::as_i64)
            .unwrap_or(oi_i64);
        let onm = obj
            .get("object_name")
            .map(value_to_trimmed_string)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("object_{oi}"));
        let pid = obj.get("plate_id").and_then(Value::as_i64).unwrap_or(1);
        let z0 = parse_strict_float_val(obj.get("z_min_mm"));
        let z1 = parse_strict_float_val(obj.get("z_max_mm"));
        let pitch = parse_strict_float_val(obj.get("pitch_mm"));
        if let (Some(z0), Some(z1), Some(pitch)) = (z0, z1, pitch)
            && z1 > z0
            && z0 >= 0.0
            && pitch > 0.0
        {
            let key = (
                oi,
                oid,
                onm.clone(),
                pid,
                z0.to_bits(),
                z1.to_bits(),
                pitch.to_bits(),
            );
            if seen_tb.insert(key) {
                declared_thread_bands.push(DeclaredThreadBand {
                    object_index: oi,
                    object_id: oid,
                    object_name: onm,
                    plate_id: pid,
                    z_min_mm: z0,
                    z_max_mm: z1,
                    pitch_mm: pitch,
                });
            }
        }
    }

    // ------------------------------------------------------------------
    // 2. Plate extruder counts & LAY-05 extruder bounds validation
    // ------------------------------------------------------------------
    let mut plate_extruders: BTreeMap<i64, BTreeSet<usize>> = BTreeMap::new();
    for &pid in ctx.model_settings.plates.keys() {
        plate_extruders.entry(pid).or_default();
    }
    let mut invalid_extruder_errors: Vec<String> = Vec::new();
    let max_slot_allowed = n_slots.max(1);
    for (&oid, om) in &ctx.model_settings.objects {
        let pid = ctx
            .model_settings
            .object_to_plate
            .get(&oid)
            .copied()
            .unwrap_or(1);
        plate_extruders.entry(pid).or_default();
        if let Some(ex_raw) = om.own_meta.get("extruder") {
            let ex_s = ex_raw.trim();
            match ex_s.parse::<usize>() {
                Ok(v) if (1..=max_slot_allowed).contains(&v) => {
                    plate_extruders.entry(pid).or_default().insert(v);
                }
                _ => {
                    invalid_extruder_errors.push(format!(
                        "LAY-05: 对象 {:?} (id={oid}) 引用越界耗材槽 extruder={ex_s:?} (合法 1..{n_slots})",
                        om.name
                    ));
                }
            }
        }
        for part in &om.parts {
            if let Some(ex_raw) = part.meta.get("extruder") {
                let ex_s = ex_raw.trim();
                match ex_s.parse::<usize>() {
                    Ok(v) if (1..=max_slot_allowed).contains(&v) => {
                        plate_extruders.entry(pid).or_default().insert(v);
                    }
                    _ => {
                        invalid_extruder_errors.push(format!(
                            "LAY-05: 对象 {:?} part={:?} 引用越界耗材槽 extruder={ex_s:?} (合法 1..{n_slots})",
                            om.name, part.part_id
                        ));
                    }
                }
            }
        }
    }
    if !plate_extruders.is_empty() {
        max_ext_per_plate = plate_extruders
            .values()
            .map(BTreeSet::len)
            .max()
            .unwrap_or(1);
    }
    if opts.enforce_plate_layout_safety {
        failures.extend(invalid_extruder_errors);
    }

    let mut oid_to_ms_idx: BTreeMap<i64, usize> = BTreeMap::new();
    for (&ms_idx, &oid) in &ctx.model_settings.ms_idx_to_oid {
        oid_to_ms_idx.insert(oid, ms_idx);
    }

    // ------------------------------------------------------------------
    // 3. Forbidden <DROPPED> keys across all 4 carriers (R-P15-1)
    // ------------------------------------------------------------------
    if opts.enforce_cf_hardened_nozzle
        || opts.enforce_dimensional_precision
        || opts.enforce_safe_speed_bounds
        || opts.forbid_bridge_speedup
        || opts.enforce_interlayer_adhesion_window
    {
        for &bad_k in FORBIDDEN_DROPPED_BAMBU_KEYS {
            let tag_d = dropped_tag(bad_k);
            if ps.contains_key(bad_k) {
                failures.push(format!(
                    "{tag_d}: project_settings.config 禁止写入被 Bambu Studio CLI 丢弃的键 {bad_k:?}"
                ));
            }
            if let Some(p) = proc_snap
                && p.contains_key(bad_k)
            {
                failures.push(format!(
                    "{tag_d}: process_settings_1.config 禁止写入被 CLI 丢弃的键 {bad_k:?}"
                ));
            }
            for (&s_idx, fsnap) in fil_snaps {
                if fsnap.contains_key(bad_k) {
                    failures.push(format!(
                        "{tag_d}: filament_settings_{s_idx}.config 禁止写入被 CLI 丢弃的键 {bad_k:?}"
                    ));
                }
            }
            for (&oid, om) in &ctx.model_settings.objects {
                if om.own_meta.contains_key(bad_k) {
                    failures.push(format!(
                        "{tag_d}: 对象 {:?} (id={oid}) 禁止写入被 CLI 丢弃的键 {bad_k:?}",
                        om.name
                    ));
                }
                for part in &om.parts {
                    if part.meta.contains_key(bad_k) {
                        failures.push(format!(
                            "{tag_d}: 对象 {:?} part={} 禁止写入被 CLI 丢弃的键 {bad_k:?}",
                            om.name, part.part_id
                        ));
                    }
                }
            }
            for (&lcr_oid, ranges) in &ctx.layer_config_ranges {
                for rng in ranges {
                    if rng.options.contains_key(bad_k) {
                        failures.push(format!(
                            "{tag_d}: layer_config_ranges obj={lcr_oid} [{}..{}] 禁止写入被 CLI 丢弃的键 {bad_k:?}",
                            rng.min_z, rng.max_z
                        ));
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // 4. R-P15-1 & R-P15-2: brim_* dual carrier + <part>/LCR smuggling guard
    // ------------------------------------------------------------------
    if (opts.forbid_brim || opts.enforce_tipping_stability || opts.enforce_warping_thermal_shock)
        && let Some(p) = proc_snap
    {
        for bk in ["brim_type", "brim_width", "brim_object_gap"] {
            if !p.contains_key(bk) {
                failures.push(format!(
                    "R-P15-1: process_settings_1.config 缺少必查双载体键 {bk:?} (双载体分裂)"
                ));
            } else if ps.contains_key(bk) && !dual_vals_equal_csv(ps.get(bk), p.get(bk)) {
                failures.push(format!(
                    "R-P15-1: process_settings_1.config {bk}={:?} 与 project_settings={:?} 双载体分裂",
                    p.get(bk),
                    ps.get(bk)
                ));
            }
        }
    }
    if opts.forbid_brim || opts.enforce_tipping_stability || opts.enforce_warping_thermal_shock {
        for (&lcr_oid, ranges) in &ctx.layer_config_ranges {
            for rng in ranges {
                for bk in ["brim_type", "brim_width", "brim_object_gap"] {
                    if let Some(bv) = rng.options.get(bk) {
                        failures.push(format!(
                            "R-P15-2: layer_config_ranges obj={lcr_oid} [{}..{}] 禁止走私裙边键 {bk}={bv:?}",
                            rng.min_z, rng.max_z
                        ));
                    }
                }
            }
        }
        for (&oid, om) in &ctx.model_settings.objects {
            for part in &om.parts {
                if let Some(bt) = part.meta.get("brim_type")
                    && !bt.trim().eq_ignore_ascii_case("no_brim")
                {
                    failures.push(format!(
                        "R-P15-2: 对象 {:?} (id={oid}) part={} 禁止在子部件走私 brim_type={bt:?}",
                        om.name, part.part_id
                    ));
                }
                if let Some(bw_s) = part.meta.get("brim_width") {
                    let pw = parse_float_str(bw_s);
                    if pw.is_none_or(|v| v < 5.0 - 1e-6) {
                        failures.push(format!(
                            "R-P15-2: 对象 {:?} (id={oid}) part={} 走私非法 brim_width={bw_s:?}",
                            om.name, part.part_id
                        ));
                    }
                }
                if let Some(bg_s) = part.meta.get("brim_object_gap") {
                    let pg = parse_float_str(bg_s);
                    if pg.is_none_or(|v| v > 0.20 + 1e-6) {
                        failures.push(format!(
                            "R-P15-2: 对象 {:?} (id={oid}) part={} 走私脱开伪裙边 brim_object_gap={bg_s:?}",
                            om.name, part.part_id
                        ));
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // 5. Pillar 15 (PRV): Hardened nozzle + Provenance SHA-256
    // ------------------------------------------------------------------
    if opts.enforce_cf_hardened_nozzle {
        let noz_d_raw = as_list_csv(ps.get("nozzle_diameter"));
        let ext_noz_d_raw = as_list_csv(ps.get("extruder_nozzle_diameter"));
        if noz_d_raw.is_empty() && ext_noz_d_raw.is_empty() {
            failures.push(
                "PRV-01: project_settings.config 缺少 nozzle_diameter / extruder_nozzle_diameter"
                    .to_string(),
            );
        }
        let mut all_noz_ds = Vec::new();
        for (lbl, arr) in [
            ("nozzle_diameter", &noz_d_raw),
            ("extruder_nozzle_diameter", &ext_noz_d_raw),
        ] {
            for d_s in arr {
                match parse_strict_float_str(d_s) {
                    Some(dv) if dv > 0.0 => all_noz_ds.push(dv),
                    _ => failures.push(format!("PRV-01: {lbl} 包含非法非正值 {d_s:?}")),
                }
            }
        }
        if !noz_d_raw.is_empty()
            && !ext_noz_d_raw.is_empty()
            && !dual_vals_equal_csv(
                ps.get("nozzle_diameter"),
                ps.get("extruder_nozzle_diameter"),
            )
        {
            failures.push(format!(
                "PRV-01: nozzle_diameter={noz_d_raw:?} 与 extruder_nozzle_diameter={ext_noz_d_raw:?} 喷嘴直径声明不一致"
            ));
        }
        let min_noz_d = all_noz_ds.into_iter().reduce(f64::min);
        let hrc_list = as_list_csv(ps.get("required_nozzle_HRC"));
        for i in 0..n_slots {
            let (spec, slabel) = resolve_slot_material_spec(i, ps);
            let is_cf = is_cf_or_gf_slot(i, ps, spec.as_ref());
            let req_d = if is_cf {
                spec.as_ref()
                    .map(|s| s.min_nozzle_diameter_mm.max(0.40))
                    .unwrap_or(0.40)
            } else {
                spec.as_ref()
                    .map(|s| s.min_nozzle_diameter_mm)
                    .unwrap_or(0.20)
            };
            if min_noz_d.is_none_or(|d| d < req_d - 1e-6) {
                failures.push(format!(
                    "PRV-01: 耗材槽 {} ({slabel}) 要求喷嘴直径 >= {req_d:.2} mm 防拱堵, 实测 nozzle_diameter={noz_d_raw:?}, extruder_nozzle_diameter={ext_noz_d_raw:?}",
                    i + 1
                ));
            }
            if is_cf {
                let req_hrc = spec
                    .as_ref()
                    .map(|s| s.min_nozzle_hrc.max(40))
                    .unwrap_or(40) as f64;
                let hrc_val = hrc_list.get(i).and_then(|s| parse_strict_float_str(s));
                if hrc_val.is_none_or(|v| v < req_hrc - 1e-6) {
                    failures.push(format!(
                        "PRV-02: 碳纤/玻纤耗材槽 {} ({slabel}) 必须锁定硬化钢喷嘴 required_nozzle_HRC >= {}, 实测 {:?}",
                        i + 1,
                        req_hrc as i64,
                        hrc_list.get(i)
                    ));
                }
                if let Some(fsnap) = fil_snaps.get(&(i + 1)) {
                    if !fsnap.contains_key("required_nozzle_HRC") {
                        failures.push(format!(
                            "PRV-02: 耗材槽 {} filament_settings_{}.config 缺少必查双载体键 'required_nozzle_HRC'",
                            i + 1,
                            i + 1
                        ));
                    } else {
                        let f_hrc_list = as_list_csv(fsnap.get("required_nozzle_HRC"));
                        let f_hrc_val = f_hrc_list.first().and_then(|s| parse_strict_float_str(s));
                        if f_hrc_val.is_none_or(|v| {
                            v < req_hrc - 1e-6 || hrc_val.is_some_and(|hv| (v - hv).abs() > 1e-6)
                        }) {
                            failures.push(format!(
                                "PRV-02: 耗材槽 {} filament_settings_{}.config required_nozzle_HRC={f_hrc_list:?} 低于 {} 或与 project_settings={:?} 双载体分裂",
                                i + 1,
                                i + 1,
                                req_hrc as i64,
                                hrc_list.get(i)
                            ));
                        }
                    }
                }
            }
        }
    }

    if opts.enforce_provenance_integrity {
        let (_present, sha_ok, _sealed, prv_fails) = verify_provenance_integrity_core(ctx);
        failures.extend(prv_fails);
        prov_sha_ok = sha_ok;

        let has_any_pla = f_types.iter().any(|ft| ft.to_uppercase().contains("PLA"));
        let def_fil_prof = as_list_csv(ps.get("default_filament_profile"));
        if !has_any_pla
            && def_fil_prof
                .iter()
                .any(|p| p.to_uppercase().contains("PLA"))
        {
            failures.push(format!(
                "PRV-05: 非 PLA 工程检出幽灵 default_filament_profile={def_fil_prof:?} (疑似 Bambu Studio GUI 脏回存退回 PLA Basic)"
            ));
        }
        let slope_type = ps
            .get("seam_slope_type")
            .map(value_to_trimmed_string)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "none".to_string())
            .to_ascii_lowercase();
        let has_scarf_raw = ps
            .get("has_scarf_joint_seam")
            .map(value_to_trimmed_string)
            .unwrap_or_else(|| "0".to_string());
        if slope_type != "none" && has_scarf_raw == "0" {
            failures.push(format!(
                "PRV-05: seam_slope_type={slope_type:?} 但 has_scarf_joint_seam='0' (疑似 GUI 脏回存静默关闭斜接缝)"
            ));
        }
    } else if prov_present && ctx.member_names.contains(FASTENERS_CONFIG_ZIP_PATH) {
        // Universal / non-strict-provenance track: silently verify cryptographic seal
        // when provenance + fasteners manifests are present, without failing external 3MFs.
        let (_present, sha_ok, _sealed, _prv_fails) = verify_provenance_integrity_core(ctx);
        prov_sha_ok = sha_ok;
    }

    // ------------------------------------------------------------------
    // 6. Pillar 10 (WRP-01..02): Aux fan + Bed temp drop
    // ------------------------------------------------------------------
    let aux_fan_list = as_list_csv(ps.get("additional_cooling_fan_speed"));
    let exh_fan_list = as_list_csv(ps.get("during_print_exhaust_fan_speed"));
    if opts.enforce_warping_thermal_shock {
        for i in 0..n_slots {
            let (spec_opt, slabel) = resolve_slot_material_spec(i, ps);
            let Some(spec) = spec_opt else {
                failures.push(format!(
                    "WRP-01: 耗材槽 {} ({slabel}) 材质未标定, 无法判定侧吹辅扇与热冲击窗口",
                    i + 1
                ));
                continue;
            };
            let aux_v = if i < aux_fan_list.len() {
                parse_float_str(&aux_fan_list[i])
            } else {
                Some(0.0)
            };
            match aux_v {
                None => failures.push(format!(
                    "WRP-01: 耗材槽 {} ({slabel}) additional_cooling_fan_speed={:?} 非法",
                    i + 1,
                    aux_fan_list.get(i)
                )),
                Some(v) if !(0.0..=100.0).contains(&v) => failures.push(format!(
                    "WRP-01: 耗材槽 {} ({slabel}) additional_cooling_fan_speed={:?} 非法",
                    i + 1,
                    aux_fan_list.get(i)
                )),
                Some(v) if v > spec.aux_fan_max_pct + 1e-6 => failures.push(format!(
                    "WRP-01: 耗材槽 {} ({slabel}) 侧吹辅助风扇 additional_cooling_fan_speed={v}% > 材料上限 {}% (高翘曲/碳纤料严禁侧吹急冷)",
                    i + 1,
                    spec.aux_fan_max_pct
                )),
                _ => {}
            }
            let fsnap = fil_snaps.get(&(i + 1));
            if let Some(fs) = fsnap {
                if !fs.contains_key("additional_cooling_fan_speed") {
                    failures.push(format!(
                        "WRP-01: 耗材槽 {} filament_settings_{}.config 缺少必查双载体键 'additional_cooling_fan_speed'",
                        i + 1,
                        i + 1
                    ));
                } else {
                    let f_aux_list = as_list_csv(fs.get("additional_cooling_fan_speed"));
                    let f_aux_v = f_aux_list.first().and_then(|s| parse_float_str(s));
                    if f_aux_v.is_none_or(|fv| {
                        aux_v.is_some_and(|av| (fv - av).abs() > 1e-6)
                            || fv > spec.aux_fan_max_pct + 1e-6
                    }) {
                        failures.push(format!(
                            "WRP-01: 耗材槽 {} filament_settings_{}.config additional_cooling_fan_speed={f_aux_list:?} 超限或与 project_settings={aux_v:?} 双载体分裂",
                            i + 1,
                            i + 1
                        ));
                    }
                }
            }
            for &(k_init, k_cruise) in PLATE_TEMP_PAIRS {
                let init_arr = as_list_csv(ps.get(k_init));
                let cr_arr = as_list_csv(ps.get(k_cruise));
                let ti = init_arr.get(i).and_then(|s| parse_float_str(s));
                let tc = cr_arr.get(i).and_then(|s| parse_float_str(s));
                if let (Some(ti_v), Some(tc_v)) = (ti, tc)
                    && (ti_v > 0.0 || tc_v > 0.0)
                {
                    let drop = ti_v - tc_v;
                    if drop > spec.bed_temp_drop_max_c + 1e-6 {
                        failures.push(format!(
                            "WRP-02: 耗材槽 {} ({slabel}) {k_init}={ti_v}°C -> {k_cruise}={tc_v}°C 温降 {drop}°C > 允许上限 {}°C (热床中途降温热冲击)",
                            i + 1,
                            spec.bed_temp_drop_max_c
                        ));
                    }
                }
                if let Some(fs) = fsnap {
                    let fti = as_list_csv(fs.get(k_init))
                        .first()
                        .and_then(|s| parse_float_str(s));
                    let ftc = as_list_csv(fs.get(k_cruise))
                        .first()
                        .and_then(|s| parse_float_str(s));
                    if let (Some(fv), Some(pv)) = (fti, ti)
                        && (fv - pv).abs() > 1e-6
                    {
                        failures.push(format!(
                            "WRP-02: 耗材槽 {} filament_settings_{}.config {k_init}={fv}°C 与 project_settings={pv}°C 双载体分裂",
                            i + 1,
                            i + 1
                        ));
                    }
                    if let (Some(fv), Some(pv)) = (ftc, tc)
                        && (fv - pv).abs() > 1e-6
                    {
                        failures.push(format!(
                            "WRP-02: 耗材槽 {} filament_settings_{}.config {k_cruise}={fv}°C 与 project_settings={pv}°C 双载体分裂",
                            i + 1,
                            i + 1
                        ));
                    }
                    if let (Some(fv), Some(cv)) = (fti, ftc)
                        && (fv - cv) > spec.bed_temp_drop_max_c + 1e-6
                    {
                        failures.push(format!(
                            "WRP-02: 耗材槽 {} filament_settings_{}.config {k_init}={fv}°C -> {k_cruise}={cv}°C 温降 {}°C > {}°C",
                            i + 1,
                            i + 1,
                            fv - cv,
                            spec.bed_temp_drop_max_c
                        ));
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // 7. Pillar 12 (MLT-01..03): Min layer time cooling
    // ------------------------------------------------------------------
    if opts.enforce_min_layer_time_cooling || opts.enforce_safe_speed_bounds {
        let sd_cool_list = as_list_csv(ps.get("slow_down_for_layer_cooling"));
        let sd_time_list = as_list_csv(ps.get("slow_down_layer_time"));
        let sd_min_spd_list = as_list_csv(ps.get("slow_down_min_speed"));
        let n_var = as_list_csv(ps.get("print_extruder_variant")).len().max(1);
        let spd_stride = if n_slots > 0 && sd_min_spd_list.len() == n_slots * n_var {
            n_var
        } else {
            1
        };
        for i in 0..n_slots {
            let (spec_opt, slabel) = resolve_slot_material_spec(i, ps);
            let sc_val = sd_cool_list.get(i).map(|s| s.trim()).unwrap_or("");
            if sc_val != "1" {
                failures.push(format!(
                    "MLT-01: 耗材槽 {} ({slabel}) slow_down_for_layer_cooling={sc_val:?} != '1' (禁止关闭最小层时间慢冷保护)",
                    i + 1
                ));
            }
            let fsnap = fil_snaps.get(&(i + 1));
            if let Some(fs) = fsnap {
                if !fs.contains_key("slow_down_for_layer_cooling") {
                    failures.push(format!(
                        "MLT-01: 耗材槽 {} filament_settings_{}.config 缺少必查双载体键 'slow_down_for_layer_cooling'",
                        i + 1,
                        i + 1
                    ));
                } else {
                    let fsc = as_list_csv(fs.get("slow_down_for_layer_cooling"));
                    if fsc.first().map(|s| s.trim()) != Some("1") {
                        failures.push(format!(
                            "MLT-01: 耗材槽 {} filament_settings_{}.config slow_down_for_layer_cooling={fsc:?} != '1'",
                            i + 1,
                            i + 1
                        ));
                    }
                }
            }
            let lt_v = sd_time_list.get(i).and_then(|s| parse_float_str(s));
            let (lt_lo, lt_hi) = spec_opt
                .as_ref()
                .map(|s| s.slow_down_layer_time_window_s)
                .unwrap_or((2.0, 12.0));
            if lt_v.is_none_or(|v| v < lt_lo - 1e-6 || v > lt_hi + 1e-6) {
                failures.push(format!(
                    "MLT-02: 耗材槽 {} ({slabel}) slow_down_layer_time={:?} 越出材料合法窗 [{lt_lo}, {lt_hi}] s",
                    i + 1,
                    sd_time_list.get(i)
                ));
            }
            if let Some(fs) = fsnap {
                if !fs.contains_key("slow_down_layer_time") {
                    failures.push(format!(
                        "MLT-03: 耗材槽 {} filament_settings_{}.config 缺少必查双载体键 'slow_down_layer_time'",
                        i + 1,
                        i + 1
                    ));
                } else {
                    let flt_arr = as_list_csv(fs.get("slow_down_layer_time"));
                    let flt_v = flt_arr.first().and_then(|s| parse_float_str(s));
                    if flt_v.is_none_or(|fv| lt_v.is_some_and(|lv| (fv - lv).abs() > 1e-6)) {
                        failures.push(format!(
                            "MLT-03: 耗材槽 {} filament_settings_{}.config slow_down_layer_time={flt_arr:?} 与 project_settings={lt_v:?} 双载体分裂",
                            i + 1,
                            i + 1
                        ));
                    }
                }
            }
            let slot_spds: Vec<String> =
                if spd_stride == n_var && sd_min_spd_list.len() >= (i + 1) * n_var {
                    sd_min_spd_list[i * n_var..(i + 1) * n_var].to_vec()
                } else if i < sd_min_spd_list.len() {
                    vec![sd_min_spd_list[i].clone()]
                } else {
                    Vec::new()
                };
            if slot_spds.is_empty() {
                failures.push(format!(
                    "MLT-02: 耗材槽 {} ({slabel}) 缺少 slow_down_min_speed",
                    i + 1
                ));
            }
            let mut parsed_spds = Vec::new();
            let spd_hi_lim = if opts.enforce_safe_speed_bounds {
                15.0
            } else {
                25.0
            };
            for sv_raw in &slot_spds {
                match parse_float_str(sv_raw) {
                    Some(sv) if sv >= 8.0 - 1e-6 && sv <= spd_hi_lim + 1e-6 => parsed_spds.push(sv),
                    _ => failures.push(format!(
                        "MLT-02: 耗材槽 {} ({slabel}) slow_down_min_speed={sv_raw:?} 越出 [8, {spd_hi_lim}] mm/s 合法窗",
                        i + 1
                    )),
                }
            }
            if let Some(fs) = fsnap {
                if !fs.contains_key("slow_down_min_speed") {
                    failures.push(format!(
                        "MLT-03: 耗材槽 {} filament_settings_{}.config 缺少必查双载体键 'slow_down_min_speed'",
                        i + 1,
                        i + 1
                    ));
                } else {
                    let fsp_arr = as_list_csv(fs.get("slow_down_min_speed"));
                    let fsp_vals: Vec<Option<f64>> =
                        fsp_arr.iter().map(|x| parse_float_str(x)).collect();
                    if fsp_vals.is_empty() || fsp_vals.iter().any(Option::is_none) {
                        failures.push(format!(
                            "MLT-03: 耗材槽 {} filament_settings_{}.config slow_down_min_speed={fsp_arr:?} 非法",
                            i + 1,
                            i + 1
                        ));
                    } else if !parsed_spds.is_empty()
                        && fsp_vals.iter().enumerate().any(|(j, fv)| {
                            let ref_v = parsed_spds[j.min(parsed_spds.len() - 1)];
                            (fv.unwrap() - ref_v).abs() > 1e-6
                        })
                    {
                        failures.push(format!(
                            "MLT-03: 耗材槽 {} filament_settings_{}.config slow_down_min_speed={fsp_arr:?} 与 project_settings={slot_spds:?} 双载体分裂",
                            i + 1,
                            i + 1
                        ));
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // 8. Pillar 13 (LAY-04): Single-color prime tower forbid
    // ------------------------------------------------------------------
    if opts.forbid_single_color_prime_tower {
        if let Some(p) = proc_snap {
            if !p.contains_key("enable_prime_tower") {
                failures.push(
                    "LAY-04: process_settings_1.config 缺少必查双载体键 'enable_prime_tower' (双载体分裂)"
                        .to_string(),
                );
            } else {
                let ps_def = Value::String("0".to_string());
                if !dual_vals_equal_csv(
                    Some(ps.get("enable_prime_tower").unwrap_or(&ps_def)),
                    p.get("enable_prime_tower"),
                ) {
                    failures.push(format!(
                        "LAY-04: process_settings_1.config enable_prime_tower={:?} 与 project_settings={:?} 双载体分裂",
                        p.get("enable_prime_tower"),
                        ps.get("enable_prime_tower")
                    ));
                }
            }
        }
        if max_ext_per_plate <= 1 {
            let pt_ps = ps
                .get("enable_prime_tower")
                .map(value_to_trimmed_string)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "0".to_string());
            if pt_ps != "0" {
                failures.push(format!(
                    "LAY-04: 全盘单色单槽 (max_extruders_per_plate={max_ext_per_plate}) 严禁启用废料塔: project_settings.enable_prime_tower={pt_ps:?} (应为 '0')"
                ));
            }
            if let Some(p) = proc_snap
                && p.contains_key("enable_prime_tower")
            {
                let pt_pr = p
                    .get("enable_prime_tower")
                    .map(value_to_trimmed_string)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "0".to_string());
                if pt_pr != "0" {
                    failures.push(format!(
                        "LAY-04: process_settings_1.config enable_prime_tower={pt_pr:?} != '0' (单色盘废料塔双载体分裂)"
                    ));
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // 9. Pillar 14 (DIM-01..05): Dimensional precision
    // ------------------------------------------------------------------
    if opts.enforce_dimensional_precision {
        let check_zero_xy_comp = |carrier: &str,
                                  key: &str,
                                  raw_val: Option<&str>,
                                  out: &mut Vec<String>| {
            match raw_val.and_then(parse_strict_float_str) {
                None => out.push(format!(
                    "DIM-05: {carrier} {key}={raw_val:?} 非有限实数 (fail-closed)"
                )),
                Some(v) if v.abs() > 1e-6 => out.push(format!(
                    "DIM-01: {carrier} {key}={v} mm != 0 (禁止切片端 XY 补偿与 CAD 实配间隙双重叠加)"
                )),
                _ => {}
            }
        };
        let check_arc_and_res = |carrier: &str,
                                 arc_val: Option<&str>,
                                 res_val: Option<&str>,
                                 require_present: bool,
                                 out: &mut Vec<String>| {
            if (arc_val.is_some() || require_present) && arc_val.map(str::trim) != Some("1") {
                out.push(format!(
                    "DIM-02: {carrier} enable_arc_fitting={arc_val:?} != '1' (精密圆弧拟合必须开启)"
                ));
            }
            if res_val.is_some() || require_present {
                match res_val.and_then(parse_strict_float_str) {
                    None => out.push(format!(
                        "DIM-05: {carrier} resolution={res_val:?} 非有限实数 (fail-closed)"
                    )),
                    Some(rv) if !(0.004 - 1e-9..=0.015 + 1e-9).contains(&rv) => {
                        out.push(format!(
                            "DIM-02: {carrier} resolution={rv} mm 越出精密合法窗 [0.004, 0.015] mm"
                        ));
                    }
                    _ => {}
                }
            }
        };

        let xy_h = ps
            .get("xy_hole_compensation")
            .map(value_to_trimmed_string)
            .unwrap_or_else(|| "0".to_string());
        let xy_c = ps
            .get("xy_contour_compensation")
            .map(value_to_trimmed_string)
            .unwrap_or_else(|| "0".to_string());
        let arc_ps = ps.get("enable_arc_fitting").map(value_to_trimmed_string);
        let res_ps = ps.get("resolution").map(value_to_trimmed_string);
        check_zero_xy_comp(
            "project_settings.config",
            "xy_hole_compensation",
            Some(&xy_h),
            &mut failures,
        );
        check_zero_xy_comp(
            "project_settings.config",
            "xy_contour_compensation",
            Some(&xy_c),
            &mut failures,
        );
        check_arc_and_res(
            "project_settings.config",
            arc_ps.as_deref(),
            res_ps.as_deref(),
            true,
            &mut failures,
        );

        if let Some(p) = proc_snap {
            for dk in [
                "xy_hole_compensation",
                "xy_contour_compensation",
                "enable_arc_fitting",
                "resolution",
            ] {
                if !p.contains_key(dk) {
                    failures.push(format!(
                        "DIM-01: process_settings_1.config 缺少必查双载体键 {dk:?} (双载体分裂)"
                    ));
                }
            }
            if let Some(v) = p.get("xy_hole_compensation") {
                let s = value_to_trimmed_string(v);
                check_zero_xy_comp(
                    "process_settings_1.config",
                    "xy_hole_compensation",
                    Some(&s),
                    &mut failures,
                );
            }
            if let Some(v) = p.get("xy_contour_compensation") {
                let s = value_to_trimmed_string(v);
                check_zero_xy_comp(
                    "process_settings_1.config",
                    "xy_contour_compensation",
                    Some(&s),
                    &mut failures,
                );
            }
            let arc_p = p.get("enable_arc_fitting").map(value_to_trimmed_string);
            let res_p = p.get("resolution").map(value_to_trimmed_string);
            check_arc_and_res(
                "process_settings_1.config",
                arc_p.as_deref(),
                res_p.as_deref(),
                true,
                &mut failures,
            );
        }

        for om in ctx.model_settings.objects.values() {
            let lbl = format!("对象 {:?}", om.name);
            for k in ["xy_hole_compensation", "xy_contour_compensation"] {
                if let Some(v) = om.own_meta.get(k) {
                    check_zero_xy_comp(&lbl, k, Some(v), &mut failures);
                }
            }
            check_arc_and_res(
                &lbl,
                om.own_meta.get("enable_arc_fitting").map(String::as_str),
                om.own_meta.get("resolution").map(String::as_str),
                false,
                &mut failures,
            );
            for part in &om.parts {
                let plbl = format!("对象 {:?} part={}", om.name, part.part_id);
                for k in ["xy_hole_compensation", "xy_contour_compensation"] {
                    if let Some(v) = part.meta.get(k) {
                        check_zero_xy_comp(&plbl, k, Some(v), &mut failures);
                    }
                }
                check_arc_and_res(
                    &plbl,
                    part.meta.get("enable_arc_fitting").map(String::as_str),
                    part.meta.get("resolution").map(String::as_str),
                    false,
                    &mut failures,
                );
            }
        }
        for (&lcr_oid, ranges) in &ctx.layer_config_ranges {
            for rng in ranges {
                let tag = format!(
                    "layer_config_ranges obj={lcr_oid} [{}..{}]",
                    rng.min_z, rng.max_z
                );
                for k in ["xy_hole_compensation", "xy_contour_compensation"] {
                    if let Some(v) = rng.options.get(k) {
                        check_zero_xy_comp(&tag, k, Some(v), &mut failures);
                    }
                }
                check_arc_and_res(
                    &tag,
                    rng.options.get("enable_arc_fitting").map(String::as_str),
                    rng.options.get("resolution").map(String::as_str),
                    false,
                    &mut failures,
                );
            }
        }

        let shrink_list = as_list_csv(ps.get("filament_shrink"));
        for i in 0..n_slots {
            let (spec_opt, slabel) = resolve_slot_material_spec(i, ps);
            let raw_sh = shrink_list.get(i).map(|s| s.trim()).unwrap_or("");
            let sh_val = if !raw_sh.ends_with('%') {
                failures.push(format!(
                    "DIM-03: 耗材槽 {} ({slabel}) filament_shrink={raw_sh:?} 缺少百分号 '%'",
                    i + 1
                ));
                None
            } else {
                match parse_float_str(raw_sh) {
                    None => {
                        failures.push(format!(
                            "DIM-03: 耗材槽 {} ({slabel}) filament_shrink={raw_sh:?} 非有限数值",
                            i + 1
                        ));
                        None
                    }
                    Some(v) => {
                        if let Some(spec) = spec_opt.as_ref() {
                            let (lo, hi) = if opts.strict_precision_shrink_window {
                                spec.filament_shrink_precision_window_pct
                            } else {
                                spec.filament_shrink_window_pct
                            };
                            if v < lo - 1e-6 || v > hi + 1e-6 {
                                failures.push(format!(
                                    "DIM-03: 耗材槽 {} ({slabel}) filament_shrink={raw_sh:?} 越出材质合法双边窗 [{lo}%, {hi}%]",
                                    i + 1
                                ));
                            }
                        }
                        Some(v)
                    }
                }
            };
            if let Some(fsnap) = fil_snaps.get(&(i + 1)) {
                if !fsnap.contains_key("filament_shrink") {
                    failures.push(format!(
                        "DIM-03: 耗材槽 {} filament_settings_{}.config 缺少必查双载体键 'filament_shrink'",
                        i + 1,
                        i + 1
                    ));
                } else {
                    let fsh_arr = as_list_csv(fsnap.get("filament_shrink"));
                    let fsh_raw = fsh_arr.first().map(|s| s.trim()).unwrap_or("");
                    let fsh_val = if fsh_raw.ends_with('%') {
                        parse_float_str(fsh_raw)
                    } else {
                        None
                    };
                    if fsh_val.is_none_or(|fv| sh_val.is_some_and(|sv| (fv - sv).abs() > 1e-6)) {
                        failures.push(format!(
                            "DIM-03: 耗材槽 {} filament_settings_{}.config filament_shrink={fsh_arr:?} 与 project_settings={raw_sh:?} 双载体分裂",
                            i + 1,
                            i + 1
                        ));
                    }
                }
            }
        }

        let global_lh = parse_strict_float_val(ps.get("layer_height")).unwrap_or(0.20);
        for tb in &declared_thread_bands {
            let h_lim = tb.max_layer_height_mm();
            if global_lh <= h_lim + 1e-6 {
                continue;
            }
            let ok_intervals: Vec<(f64, f64)> = ctx
                .layer_config_ranges
                .get(&tb.object_index)
                .map(|ranges| {
                    ranges
                        .iter()
                        .filter_map(|rng| {
                            let lh_opt = rng
                                .options
                                .get("layer_height")
                                .and_then(|s| parse_strict_float_str(s))?;
                            if lh_opt <= h_lim + 1e-6 {
                                Some((rng.min_z, rng.max_z))
                            } else {
                                None
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            if !check_intervals_cover(&ok_intervals, tb.z_min_mm, tb.z_max_mm, 0.15) {
                failures.push(format!(
                    "DIM-04: 螺纹对象 {:?} (index={}, pitch={} mm) Z=[{}, {}] mm 要求层高 <= {h_lim:.3} mm (min(0.16, pitch/8)), 但 layer_config_ranges.xml 未完整覆盖该精细变层高区段",
                    tb.object_name, tb.object_index, tb.pitch_mm, tb.z_min_mm, tb.z_max_mm
                ));
            }
        }
    }

    // ------------------------------------------------------------------
    // 10. Pillar 16 (SPD-01..06): Safe speed bounds
    // ------------------------------------------------------------------
    let mut slot_spd_specs = Vec::new();
    for i in 0..n_slots {
        let (wsp, _) = resolve_slot_material_spec(i, ps);
        if let Some(w) = wsp
            && let Ok(s) = get_safe_speed_material_spec(w.material_key)
        {
            slot_spd_specs.push(s);
        }
    }
    if slot_spd_specs.is_empty()
        && let Ok(s) = get_safe_speed_material_spec("bambu_petg_cf")
    {
        slot_spd_specs.push(s);
    }

    let global_lh_spd = parse_strict_float_val(ps.get("layer_height")).unwrap_or(0.20);
    let nozzle_d_spd = as_list_csv(ps.get("nozzle_diameter"))
        .iter()
        .filter_map(|x| parse_strict_float_str(x))
        .filter(|&v| v > 0.0)
        .reduce(f64::min)
        .unwrap_or(0.40);
    let global_w_ow = parse_strict_float_val(ps.get("outer_wall_line_width")).unwrap_or(0.45);
    let global_w_in = parse_strict_float_val(ps.get("inner_wall_line_width")).unwrap_or(0.50);
    let global_w_sp = parse_strict_float_val(ps.get("sparse_infill_line_width")).unwrap_or(0.45);
    let global_w_sol =
        parse_strict_float_val(ps.get("internal_solid_infill_line_width")).unwrap_or(0.45);
    let global_w_top = parse_strict_float_val(ps.get("top_surface_line_width")).unwrap_or(0.42);
    let global_w_init = parse_strict_float_val(ps.get("initial_layer_line_width")).unwrap_or(0.50);
    let global_def_acc = as_list_csv(ps.get("default_acceleration"))
        .iter()
        .filter_map(|x| parse_strict_float_str(x))
        .reduce(f64::max)
        .unwrap_or(8000.0);

    if opts.forbid_bridge_speedup || opts.enforce_safe_speed_bounds {
        if let Some(p) = proc_snap {
            let check_dual_keys: &[&str] = if !opts.enforce_safe_speed_bounds {
                &[
                    "bridge_speed",
                    "overhang_1_4_speed",
                    "overhang_2_4_speed",
                    "overhang_3_4_speed",
                    "overhang_4_4_speed",
                ]
            } else {
                SPD_PROCESS_DUAL_KEYS
            };
            for &dk in check_dual_keys {
                if !p.contains_key(dk) {
                    failures.push(format!(
                        "SPD-06: process_settings_1.config 缺少必查双载体速度/加速度键 {dk:?} (双载体分裂)"
                    ));
                } else if ps.contains_key(dk) && !dual_vals_equal_csv(ps.get(dk), p.get(dk)) {
                    failures.push(format!(
                        "SPD-06: process_settings_1.config {dk}={:?} 与 project_settings={:?} 双载体分裂",
                        p.get(dk),
                        ps.get(dk)
                    ));
                }
            }
        }

        let ov24_cap = slot_spd_specs
            .iter()
            .map(|s| s.overhang_2_4_max_mm_s)
            .fold(f64::INFINITY, f64::min);
        let ov34_cap = slot_spd_specs
            .iter()
            .map(|s| s.overhang_3_4_max_mm_s)
            .fold(f64::INFINITY, f64::min);
        let ov44_cap = slot_spd_specs
            .iter()
            .map(|s| s.overhang_4_4_max_mm_s)
            .fold(f64::INFINITY, f64::min);

        let ps_ow_ref = as_list_csv(ps.get("outer_wall_speed"))
            .iter()
            .filter_map(|x| parse_strict_float_str(x))
            .filter(|&v| v > 0.0)
            .reduce(f64::min)
            .unwrap_or(45.0);

        let audit_v0_lists = |carrier: &str,
                              brg: Option<Vec<String>>,
                              ov24: Option<Vec<String>>,
                              ov34: Option<Vec<String>>,
                              ov44: Option<Vec<String>>,
                              ov14: Option<Vec<String>>,
                              ow_local: Option<Vec<String>>,
                              require_bridge: bool,
                              out: &mut Vec<String>| {
            if require_bridge || brg.is_some() {
                let vals = brg.unwrap_or_default();
                if vals.is_empty() {
                    out.push(format!("SPD-01: {carrier} 缺少 bridge_speed"));
                }
                for (idx_v, raw_v) in vals.iter().enumerate() {
                    let (fv, is_pct) = parse_speed_or_pct(raw_v, None);
                    if fv.is_none_or(|v| is_pct || v <= 0.0 || v > 10.0 + 1e-6) {
                        out.push(format!(
                            "SPD-01: {carrier} bridge_speed[{idx_v}]={raw_v:?} 越出 V0 绝对禁区上限 10 mm/s (桥接速度绝对不动!)"
                        ));
                    }
                }
            }
            for (ok, opt_vals, cap) in [
                ("overhang_2_4_speed", ov24, ov24_cap),
                ("overhang_3_4_speed", ov34, ov34_cap),
                ("overhang_4_4_speed", ov44, ov44_cap),
            ] {
                if let Some(vals) = opt_vals {
                    for (idx_v, raw_v) in vals.iter().enumerate() {
                        let (fv, is_pct) = parse_speed_or_pct(raw_v, None);
                        if fv.is_none_or(|v| is_pct || v <= 0.0 || v > cap + 1e-6) {
                            out.push(format!(
                                "SPD-01: {carrier} {ok}[{idx_v}]={raw_v:?} 非法或越出 V0 悬垂限速上限 (0, {cap}] mm/s"
                            ));
                        }
                    }
                }
            }
            if let Some(vals) = ov14 {
                let ow_ref = ow_local
                    .as_deref()
                    .and_then(|l| {
                        l.iter()
                            .filter_map(|x| parse_strict_float_str(x))
                            .filter(|&v| v > 0.0)
                            .reduce(f64::min)
                    })
                    .unwrap_or(ps_ow_ref);
                for (idx_v, raw_v) in vals.iter().enumerate() {
                    let (fv, _is_pct) = parse_speed_or_pct(raw_v, Some(ow_ref));
                    if fv.is_none_or(|v| v < 0.0 || v > ow_ref + 1e-6) {
                        out.push(format!(
                            "SPD-01: {carrier} overhang_1_4_speed[{idx_v}]={raw_v:?} 非法或反超 outer_wall_speed ({ow_ref} mm/s)"
                        ));
                    }
                }
            }
        };

        let val_opt_list = |m: &BTreeMap<String, Value>, k: &str| -> Option<Vec<String>> {
            m.get(k).map(|v| as_list_csv(Some(v)))
        };
        let str_opt_list = |m: &BTreeMap<String, String>, k: &str| -> Option<Vec<String>> {
            m.get(k).map(|s| as_list_str_csv(s))
        };

        audit_v0_lists(
            "project_settings.config",
            val_opt_list(ps, "bridge_speed"),
            val_opt_list(ps, "overhang_2_4_speed"),
            val_opt_list(ps, "overhang_3_4_speed"),
            val_opt_list(ps, "overhang_4_4_speed"),
            val_opt_list(ps, "overhang_1_4_speed"),
            val_opt_list(ps, "outer_wall_speed"),
            opts.forbid_bridge_speedup,
            &mut failures,
        );
        if let Some(p) = proc_snap {
            audit_v0_lists(
                "process_settings_1.config",
                val_opt_list(p, "bridge_speed"),
                val_opt_list(p, "overhang_2_4_speed"),
                val_opt_list(p, "overhang_3_4_speed"),
                val_opt_list(p, "overhang_4_4_speed"),
                val_opt_list(p, "overhang_1_4_speed"),
                val_opt_list(p, "outer_wall_speed"),
                opts.forbid_bridge_speedup,
                &mut failures,
            );
        }
        for (&oid, om) in &ctx.model_settings.objects {
            let lbl = format!("对象 {:?} (id={oid})", om.name);
            audit_v0_lists(
                &lbl,
                str_opt_list(&om.own_meta, "bridge_speed"),
                str_opt_list(&om.own_meta, "overhang_2_4_speed"),
                str_opt_list(&om.own_meta, "overhang_3_4_speed"),
                str_opt_list(&om.own_meta, "overhang_4_4_speed"),
                str_opt_list(&om.own_meta, "overhang_1_4_speed"),
                str_opt_list(&om.own_meta, "outer_wall_speed"),
                false,
                &mut failures,
            );
            for part in &om.parts {
                let plbl = format!("对象 {:?} (id={oid}) part={}", om.name, part.part_id);
                audit_v0_lists(
                    &plbl,
                    str_opt_list(&part.meta, "bridge_speed"),
                    str_opt_list(&part.meta, "overhang_2_4_speed"),
                    str_opt_list(&part.meta, "overhang_3_4_speed"),
                    str_opt_list(&part.meta, "overhang_4_4_speed"),
                    str_opt_list(&part.meta, "overhang_1_4_speed"),
                    str_opt_list(&part.meta, "outer_wall_speed"),
                    false,
                    &mut failures,
                );
            }
        }
        for (&lcr_oid, ranges) in &ctx.layer_config_ranges {
            for rng in ranges {
                let tag = format!(
                    "layer_config_ranges obj={lcr_oid} [{}..{}]",
                    rng.min_z, rng.max_z
                );
                audit_v0_lists(
                    &tag,
                    str_opt_list(&rng.options, "bridge_speed"),
                    str_opt_list(&rng.options, "overhang_2_4_speed"),
                    str_opt_list(&rng.options, "overhang_3_4_speed"),
                    str_opt_list(&rng.options, "overhang_4_4_speed"),
                    str_opt_list(&rng.options, "overhang_1_4_speed"),
                    str_opt_list(&rng.options, "outer_wall_speed"),
                    false,
                    &mut failures,
                );
                let is_bridge_band = rng.options.contains_key("bridge_speed")
                    || rng.options.contains_key("bridge_flow");
                let sol_w_opt = rng
                    .options
                    .get("internal_solid_infill_line_width")
                    .and_then(|s| parse_strict_float_str(s));
                let lh_opt = rng
                    .options
                    .get("layer_height")
                    .and_then(|s| parse_strict_float_str(s));
                let is_narrow_sealing = sol_w_opt.is_some_and(|w| w <= 0.35 + 1e-6)
                    && lh_opt.is_none_or(|h| h >= 0.175 - 1e-6);
                if (is_bridge_band || is_narrow_sealing)
                    && let Some(raw_s) = rng.options.get("internal_solid_infill_speed")
                {
                    for raw_v in as_list_str_csv(raw_s) {
                        let (fv, is_pct) = parse_speed_or_pct(&raw_v, None);
                        if fv.is_none_or(|v| is_pct || v > 10.0 + 1e-6) {
                            failures.push(format!(
                                "SPD-01: {tag} 桥接/封印带 internal_solid_infill_speed={raw_v:?} > 10 mm/s (桥后封印绝对禁区)"
                            ));
                        }
                    }
                }
            }
        }
    }

    if opts.enforce_safe_speed_bounds {
        let mvs_list_spd = as_list_csv(ps.get("filament_max_volumetric_speed"));
        let n_var_spd = as_list_csv(ps.get("print_extruder_variant")).len().max(1);
        let mvs_stride = if n_slots > 0 && mvs_list_spd.len() == n_slots * n_var_spd {
            n_var_spd
        } else {
            1
        };
        let slot_mvs_bound = |slot_idx0: usize, s_spec_mvs: f64| -> f64 {
            let scaled_spec_mvs = s_spec_mvs * (nozzle_d_spd / 0.40).powi(2);
            let seg: &[String] =
                if mvs_stride == n_var_spd && mvs_list_spd.len() >= (slot_idx0 + 1) * n_var_spd {
                    &mvs_list_spd[slot_idx0 * n_var_spd..(slot_idx0 + 1) * n_var_spd]
                } else if slot_idx0 < mvs_list_spd.len() {
                    &mvs_list_spd[slot_idx0..slot_idx0 + 1]
                } else {
                    &[]
                };
            seg.iter()
                .filter_map(|x| parse_strict_float_str(x))
                .filter(|&v| v > 0.0)
                .fold(scaled_spec_mvs, f64::min)
        };

        if global_lh_spd <= 0.15 + 1e-6 {
            let w_thin_lim_g = (0.90 * nozzle_d_spd).max(3.85 * global_lh_spd);
            for (wk_nm, wv_g) in [
                ("inner_wall_line_width", global_w_in),
                ("sparse_infill_line_width", global_w_sp),
                ("internal_solid_infill_line_width", global_w_sol),
            ] {
                if wv_g > w_thin_lim_g + 1e-6 {
                    failures.push(format!(
                        "SPD-04: project_settings.config 全局薄层 H={global_lh_spd} mm 下 {wk_nm}={wv_g} mm > 上限 {w_thin_lim_g:.3} mm (W/H={:.2}, 违反薄层防刨料物理边界)",
                        wv_g / global_lh_spd
                    ));
                }
            }
        }

        let max_lh_spd = (nozzle_d_spd * 0.75).max(0.30);
        let safe_lh_g = global_lh_spd.clamp(0.06, max_lh_spd);
        let safe_w_cap = if safe_lh_g <= 0.15 + 1e-6 {
            (0.90 * nozzle_d_spd).max(3.84 * safe_lh_g)
        } else {
            1.20
        };
        let mut budgets_global = Vec::new();
        for (s_idx0, s_spec) in slot_spd_specs.iter().enumerate() {
            let mut sp = SafeSpeedParams::defaults_for(s_spec.material_key);
            sp.bed_type = &bed_type_raw;
            sp.layer_height_mm = safe_lh_g;
            sp.nozzle_diameter_mm = nozzle_d_spd;
            sp.max_volumetric_speed_mm3s = Some(slot_mvs_bound(s_idx0, s_spec.mvs_mm3s));
            sp.outer_wall_line_width_mm = global_w_ow.max(safe_lh_g + 0.05);
            sp.inner_wall_line_width_mm = Some(global_w_in.max(safe_lh_g + 0.05).min(safe_w_cap));
            sp.sparse_infill_line_width_mm = global_w_sp.max(safe_lh_g + 0.05).min(safe_w_cap);
            sp.internal_solid_infill_line_width_mm =
                global_w_sol.max(safe_lh_g + 0.05).min(safe_w_cap);
            sp.top_surface_line_width_mm = global_w_top.max(safe_lh_g + 0.05);
            sp.initial_layer_line_width_mm = global_w_init.max(safe_lh_g + 0.05);
            sp.ambient = opts.ambient;
            sp.max_internal_mvs_ratio = opts.max_spd_internal_mvs_ratio;
            if let Ok(b) = solve_safe_speed_budget(&sp) {
                budgets_global.push(b);
            }
        }

        let v_out_cap_g = opts.max_spd_outer_wall_speed_mm_s.unwrap_or(60.0).min(
            slot_spd_specs
                .iter()
                .map(|s| s.v_outer_max_mm_s)
                .fold(f64::INFINITY, f64::min),
        );
        let a_out_cap_g = opts.max_spd_outer_wall_accel_mm_s2.unwrap_or(2000.0).min(
            slot_spd_specs
                .iter()
                .map(|s| s.outer_wall_accel_max_mm_s2)
                .fold(f64::INFINITY, f64::min),
        );
        let v_top_cap_g = budgets_global
            .iter()
            .map(|b| b.top_surface_speed_mm_s)
            .fold(f64::INFINITY, f64::min);
        let a_top_cap_g = slot_spd_specs
            .iter()
            .map(|s| s.top_surface_accel_max_mm_s2)
            .fold(f64::INFINITY, f64::min);
        let v_init_cap_g = budgets_global
            .iter()
            .map(|b| b.initial_layer_speed_mm_s)
            .fold(f64::INFINITY, f64::min);
        let v_init_inf_cap_g = budgets_global
            .iter()
            .map(|b| b.initial_layer_infill_speed_mm_s)
            .fold(f64::INFINITY, f64::min);
        let a_init_cap_g = budgets_global
            .iter()
            .map(|b| b.initial_layer_accel_mm_s2)
            .fold(f64::INFINITY, f64::min);
        let v_in_cap_g = budgets_global
            .iter()
            .map(|b| b.inner_wall_speed_mm_s)
            .fold(f64::INFINITY, f64::min);
        let v_sp_cap_g = budgets_global
            .iter()
            .map(|b| b.sparse_infill_speed_mm_s)
            .fold(f64::INFINITY, f64::min);
        let v_sol_cap_g = budgets_global
            .iter()
            .map(|b| b.internal_solid_infill_speed_mm_s)
            .fold(f64::INFINITY, f64::min);
        let v_gap_cap_g = budgets_global
            .iter()
            .map(|b| b.gap_infill_speed_mm_s)
            .fold(f64::INFINITY, f64::min);
        let v_trv_max_g = slot_spd_specs
            .iter()
            .map(|s| s.travel_speed_mm_s)
            .fold(f64::INFINITY, f64::min);
        let a_trv_max_g = slot_spd_specs
            .iter()
            .map(|s| s.travel_accel_mm_s2)
            .fold(f64::INFINITY, f64::min);
        let a_in_cap_g = slot_spd_specs
            .iter()
            .map(|s| s.inner_wall_accel_cap_mm_s2)
            .fold(f64::INFINITY, f64::min);
        let a_def_cap_g = slot_spd_specs
            .iter()
            .map(|s| s.default_accel_cap_corexy_mm_s2)
            .fold(f64::INFINITY, f64::min);
        let ast_min_trv_spd = slot_spd_specs
            .iter()
            .filter_map(|s| solve_anti_stringing_budget(s.material_key).ok())
            .map(|b| b.min_travel_speed_mm_s)
            .fold(f64::INFINITY, f64::min);
        let ast_min_trv_acc = slot_spd_specs
            .iter()
            .filter_map(|s| solve_anti_stringing_budget(s.material_key).ok())
            .map(|b| b.min_travel_accel_mm_s2)
            .fold(f64::INFINITY, f64::min);

        let audit_spd_kv = |carrier: &str,
                            get_list: &dyn Fn(&str) -> Option<Vec<String>>,
                            lh_here: f64,
                            def_acc_here: f64,
                            v_out_lim: f64,
                            v_top_lim: f64,
                            v_in_lim: f64,
                            v_sp_lim: f64,
                            v_sol_lim: f64,
                            v_gap_lim: f64,
                            check_initial_layer: bool,
                            allow_vlh_outer_iso: bool,
                            out: &mut Vec<String>| {
            let mut cur_def_acc = def_acc_here;
            if let Some(vals) = get_list("default_acceleration") {
                let mut parsed_da = Vec::new();
                for (idx_v, rv) in vals.iter().enumerate() {
                    match parse_strict_float_str(rv) {
                            Some(fv) if fv > 0.0 && fv <= a_def_cap_g + 1.0 => parsed_da.push(fv),
                            _ => out.push(format!(
                                "SPD-05: {carrier} default_acceleration[{idx_v}]={rv:?} 越出安全上限 {a_def_cap_g} mm/s²"
                            )),
                        }
                }
                if let Some(mx) = parsed_da.into_iter().reduce(f64::max) {
                    cur_def_acc = mx;
                }
            }
            if let Some(vals) = get_list("outer_wall_speed") {
                let mut eff_ow_lim = v_out_lim;
                if allow_vlh_outer_iso
                    && lh_here <= VLH_THIN_LAYER_MAX_H_NOZZLE_RATIO * nozzle_d_spd + 1e-6
                    && v_out_lim >= 50.0
                {
                    eff_ow_lim = 78.0_f64.min(v_out_lim * (safe_lh_g / lh_here.max(0.06)));
                }
                if lh_here < 0.50 * nozzle_d_spd - 1e-6 {
                    let sqz_ow = slot_spd_specs
                        .iter()
                        .filter_map(|s_i| {
                            calc_vlh_squeeze_speed_cap(
                                s_i.material_key,
                                lh_here,
                                nozzle_d_spd,
                                "outer_wall",
                            )
                            .ok()
                            .flatten()
                        })
                        .reduce(f64::min);
                    if let Some(c) = sqz_ow {
                        eff_ow_lim = eff_ow_lim.min(c);
                    }
                }
                for (idx_v, rv) in vals.iter().enumerate() {
                    let (fv, is_pct) = parse_speed_or_pct(rv, None);
                    if fv.is_none_or(|v| is_pct || v <= 0.0 || v > eff_ow_lim + 0.5) {
                        out.push(format!(
                                "SPD-02: {carrier} outer_wall_speed[{idx_v}]={rv:?} > 上限 {eff_ow_lim} mm/s (哑光/VFA 越界)"
                            ));
                    }
                }
            }
            if let Some(vals) = get_list("outer_wall_acceleration") {
                for (idx_v, rv) in vals.iter().enumerate() {
                    let fv = expand_accel_value(rv, cur_def_acc);
                    if fv.is_none_or(|v| v <= 0.0 || v > a_out_cap_g + 1.0) {
                        out.push(format!(
                                "SPD-02: {carrier} outer_wall_acceleration[{idx_v}]={rv:?} (展开 {fv:?} mm/s²) > 上限 {a_out_cap_g} mm/s²"
                            ));
                    }
                }
            }
            if let Some(vals) = get_list("top_surface_speed") {
                for (idx_v, rv) in vals.iter().enumerate() {
                    let (fv, is_pct) = parse_speed_or_pct(rv, None);
                    if fv.is_none_or(|v| is_pct || v <= 0.0 || v > v_top_lim + 0.5) {
                        out.push(format!(
                                "SPD-02: {carrier} top_surface_speed[{idx_v}]={rv:?} > 顶面安全上限 {v_top_lim} mm/s"
                            ));
                    }
                }
            }
            if let Some(vals) = get_list("top_surface_acceleration") {
                for (idx_v, rv) in vals.iter().enumerate() {
                    let fv = expand_accel_value(rv, cur_def_acc);
                    if fv.is_none_or(|v| v <= 0.0 || v > a_top_cap_g + 1.0) {
                        out.push(format!(
                                "SPD-02: {carrier} top_surface_acceleration[{idx_v}]={rv:?} (展开 {fv:?} mm/s²) > 顶面加速度上限 {a_top_cap_g} mm/s²"
                            ));
                    }
                }
            }
            if check_initial_layer {
                if let Some(vals) = get_list("initial_layer_speed") {
                    for (idx_v, rv) in vals.iter().enumerate() {
                        let (fv, is_pct) = parse_speed_or_pct(rv, None);
                        if fv.is_none_or(|v| is_pct || v <= 0.0 || v > v_init_cap_g + 0.5) {
                            out.push(format!(
                                    "SPD-03: {carrier} initial_layer_speed[{idx_v}]={rv:?} > 热床/材质首层安全上限 {v_init_cap_g} mm/s"
                                ));
                        }
                    }
                }
                if let Some(vals) = get_list("initial_layer_infill_speed") {
                    for (idx_v, rv) in vals.iter().enumerate() {
                        let (fv, is_pct) = parse_speed_or_pct(rv, None);
                        if fv.is_none_or(|v| is_pct || v <= 0.0 || v > v_init_inf_cap_g + 0.5) {
                            out.push(format!(
                                    "SPD-03: {carrier} initial_layer_infill_speed[{idx_v}]={rv:?} > 首层填充安全上限 {v_init_inf_cap_g} mm/s"
                                ));
                        }
                    }
                }
                if let Some(vals) = get_list("initial_layer_acceleration") {
                    for (idx_v, rv) in vals.iter().enumerate() {
                        let fv = expand_accel_value(rv, cur_def_acc);
                        if fv.is_none_or(|v| v <= 0.0 || v > a_init_cap_g + 1.0) {
                            out.push(format!(
                                    "SPD-03: {carrier} initial_layer_acceleration[{idx_v}]={rv:?} (展开 {fv:?} mm/s²) > 首层加速度上限 {a_init_cap_g} mm/s²"
                                ));
                        }
                    }
                }
            }
            for (sk, feat_k, lim) in [
                ("inner_wall_speed", "inner_wall", v_in_lim),
                ("sparse_infill_speed", "sparse_infill", v_sp_lim),
                ("internal_solid_infill_speed", "internal_solid", v_sol_lim),
                ("gap_infill_speed", "gap_infill", v_gap_lim),
            ] {
                let mut eff_int_lim = lim;
                if lh_here < 0.50 * nozzle_d_spd - 1e-6
                    && let Some(c) = slot_spd_specs
                        .iter()
                        .filter_map(|s_i| {
                            calc_vlh_squeeze_speed_cap(
                                s_i.material_key,
                                lh_here,
                                nozzle_d_spd,
                                feat_k,
                            )
                            .ok()
                            .flatten()
                        })
                        .reduce(f64::min)
                {
                    eff_int_lim = eff_int_lim.min(c);
                }
                if let Some(vals) = get_list(sk) {
                    for (idx_v, rv) in vals.iter().enumerate() {
                        let (fv, is_pct) = parse_speed_or_pct(rv, None);
                        if fv.is_none_or(|v| is_pct || v <= 0.0 || v > eff_int_lim + 2.0) {
                            out.push(format!(
                                    "SPD-04: {carrier} {sk}[{idx_v}]={rv:?} > 安全提速上限 {eff_int_lim:.1} mm/s (H={lh_here} mm, 含夏季降额/MVS/连续挤压约束)"
                                ));
                        }
                    }
                }
            }
            if let Some(vals) = get_list("inner_wall_acceleration") {
                for (idx_v, rv) in vals.iter().enumerate() {
                    let fv = expand_accel_value(rv, cur_def_acc);
                    if fv.is_none_or(|v| v <= 0.0 || v > a_in_cap_g + 1.0) {
                        out.push(format!(
                                "SPD-05: {carrier} inner_wall_acceleration[{idx_v}]={rv:?} (展开 {fv:?} mm/s²) > 内墙加速度上限 {a_in_cap_g} mm/s²"
                            ));
                    }
                }
            }
            if let Some(vals) = get_list("sparse_infill_acceleration") {
                for (idx_v, rv) in vals.iter().enumerate() {
                    let fv = expand_accel_value(rv, cur_def_acc);
                    if fv.is_none_or(|v| v <= 0.0 || v > a_def_cap_g + 1.0) {
                        out.push(format!(
                                "SPD-05: {carrier} sparse_infill_acceleration[{idx_v}]={rv:?} (展开 {fv:?} mm/s²) > 稀疏填充加速度上限 {a_def_cap_g} mm/s²"
                            ));
                    }
                }
            }
            if let Some(vals) = get_list("travel_speed") {
                for (idx_v, rv) in vals.iter().enumerate() {
                    let (fv, is_pct) = parse_speed_or_pct(rv, None);
                    if fv.is_none_or(|v| {
                        is_pct || v < ast_min_trv_spd - 1.0 || v > v_trv_max_g + 1.0
                    }) {
                        out.push(format!(
                                "SPD-05: {carrier} travel_speed[{idx_v}]={rv:?} 越出安全空移窗 [{ast_min_trv_spd}, {v_trv_max_g}] mm/s"
                            ));
                    }
                }
            }
            if let Some(vals) = get_list("travel_acceleration") {
                for (idx_v, rv) in vals.iter().enumerate() {
                    let fv = expand_accel_value(rv, cur_def_acc);
                    if fv.is_none_or(|v| v < ast_min_trv_acc - 1.0 || v > a_trv_max_g + 1.0) {
                        out.push(format!(
                                "SPD-05: {carrier} travel_acceleration[{idx_v}]={rv:?} (展开 {fv:?}) 越出安全空移加速度窗 [{ast_min_trv_acc}, {a_trv_max_g}] mm/s²"
                            ));
                    }
                }
            }
        };

        audit_spd_kv(
            "project_settings.config",
            &|k| ps.get(k).map(|v| as_list_csv(Some(v))),
            global_lh_spd,
            global_def_acc,
            v_out_cap_g,
            v_top_cap_g,
            v_in_cap_g,
            v_sp_cap_g,
            v_sol_cap_g,
            v_gap_cap_g,
            true,
            false,
            &mut failures,
        );
        if let Some(p) = proc_snap {
            audit_spd_kv(
                "process_settings_1.config",
                &|k| p.get(k).map(|v| as_list_csv(Some(v))),
                global_lh_spd,
                global_def_acc,
                v_out_cap_g,
                v_top_cap_g,
                v_in_cap_g,
                v_sp_cap_g,
                v_sol_cap_g,
                v_gap_cap_g,
                true,
                false,
                &mut failures,
            );
        }
        let mut obj_eff_def_acc_by_id: BTreeMap<i64, f64> = BTreeMap::new();
        for (&oid, om) in &ctx.model_settings.objects {
            let obj_def_acc = om
                .own_meta
                .get("default_acceleration")
                .and_then(|s| {
                    as_list_str_csv(s)
                        .iter()
                        .filter_map(|x| parse_strict_float_str(x))
                        .filter(|&v| v > 0.0)
                        .reduce(f64::max)
                })
                .unwrap_or(global_def_acc);
            obj_eff_def_acc_by_id.insert(oid, obj_def_acc);
            audit_spd_kv(
                &format!("对象 {:?} (id={oid})", om.name),
                &|k| om.own_meta.get(k).map(|s| as_list_str_csv(s)),
                global_lh_spd,
                global_def_acc,
                v_out_cap_g,
                v_top_cap_g,
                v_in_cap_g,
                v_sp_cap_g,
                v_sol_cap_g,
                v_gap_cap_g,
                true,
                false,
                &mut failures,
            );
            for part in &om.parts {
                audit_spd_kv(
                    &format!("对象 {:?} (id={oid}) part={}", om.name, part.part_id),
                    &|k| part.meta.get(k).map(|s| as_list_str_csv(s)),
                    global_lh_spd,
                    obj_def_acc,
                    v_out_cap_g,
                    v_top_cap_g,
                    v_in_cap_g,
                    v_sp_cap_g,
                    v_sol_cap_g,
                    v_gap_cap_g,
                    true,
                    false,
                    &mut failures,
                );
            }
        }
        for (&lcr_oid, ranges) in &ctx.layer_config_ranges {
            let parent_oid = ctx
                .model_settings
                .ms_idx_to_oid
                .get(&lcr_oid)
                .copied()
                .unwrap_or(lcr_oid as i64);
            let parent_def_acc = obj_eff_def_acc_by_id
                .get(&parent_oid)
                .copied()
                .unwrap_or(global_def_acc);
            for rng in ranges {
                let lh_lcr = rng
                    .options
                    .get("layer_height")
                    .and_then(|s| parse_strict_float_str(s))
                    .unwrap_or(global_lh_spd);
                let w_in_l = rng
                    .options
                    .get("inner_wall_line_width")
                    .and_then(|s| parse_strict_float_str(s))
                    .unwrap_or(if lh_lcr <= 0.15 {
                        global_w_in.min(0.45)
                    } else {
                        global_w_in
                    });
                let w_sp_l = rng
                    .options
                    .get("sparse_infill_line_width")
                    .and_then(|s| parse_strict_float_str(s))
                    .unwrap_or(global_w_sp);
                let w_sol_l = rng
                    .options
                    .get("internal_solid_infill_line_width")
                    .and_then(|s| parse_strict_float_str(s))
                    .unwrap_or(if lh_lcr <= 0.15 {
                        global_w_sol.min(0.42)
                    } else {
                        global_w_sol
                    });
                let w_ow_l = rng
                    .options
                    .get("outer_wall_line_width")
                    .and_then(|s| parse_strict_float_str(s))
                    .unwrap_or(global_w_ow);
                let tag = format!(
                    "layer_config_ranges obj={lcr_oid} [{}..{}]",
                    rng.min_z, rng.max_z
                );
                if lh_lcr <= 0.15 + 1e-6 {
                    let w_thin_lim_l = (0.90 * nozzle_d_spd).max(3.85 * lh_lcr);
                    for (wk_nm, wv_l) in [
                        ("inner_wall", w_in_l),
                        ("sparse_infill", w_sp_l),
                        ("internal_solid", w_sol_l),
                    ] {
                        if wv_l > w_thin_lim_l + 1e-6 {
                            failures.push(format!(
                                "SPD-04: {tag} 薄层 H={lh_lcr} mm 下 {wk_nm}={wv_l} mm > 上限 {w_thin_lim_l:.3} mm (W/H={:.2})",
                                wv_l / lh_lcr
                            ));
                        }
                    }
                }
                let w_cap_l = if lh_lcr <= 0.15 {
                    (0.90 * nozzle_d_spd).max(3.84 * lh_lcr)
                } else {
                    1.20
                };
                let mut b_lcr_list = Vec::new();
                for (s_idx0, s_spec) in slot_spd_specs.iter().enumerate() {
                    let mut sp = SafeSpeedParams::defaults_for(s_spec.material_key);
                    sp.bed_type = &bed_type_raw;
                    sp.layer_height_mm = lh_lcr.clamp(0.06, max_lh_spd);
                    sp.nozzle_diameter_mm = nozzle_d_spd;
                    sp.max_volumetric_speed_mm3s = Some(slot_mvs_bound(s_idx0, s_spec.mvs_mm3s));
                    sp.outer_wall_line_width_mm = w_ow_l.max(lh_lcr + 0.05);
                    sp.inner_wall_line_width_mm = Some(w_in_l.max(lh_lcr + 0.05).min(w_cap_l));
                    sp.sparse_infill_line_width_mm = w_sp_l.max(lh_lcr + 0.05).min(w_cap_l);
                    sp.internal_solid_infill_line_width_mm =
                        w_sol_l.max(lh_lcr + 0.05).min(w_cap_l);
                    sp.top_surface_line_width_mm = global_w_top;
                    sp.initial_layer_line_width_mm = global_w_init;
                    sp.ambient = opts.ambient;
                    sp.max_internal_mvs_ratio = opts.max_spd_internal_mvs_ratio;
                    if let Ok(b) = solve_safe_speed_budget(&sp) {
                        b_lcr_list.push(b);
                    }
                }
                let eff_list = if b_lcr_list.is_empty() {
                    &budgets_global
                } else {
                    &b_lcr_list
                };
                audit_spd_kv(
                    &tag,
                    &|k| rng.options.get(k).map(|s| as_list_str_csv(s)),
                    lh_lcr,
                    parent_def_acc,
                    v_out_cap_g,
                    eff_list
                        .iter()
                        .map(|b| b.top_surface_speed_mm_s)
                        .fold(f64::INFINITY, f64::min),
                    eff_list
                        .iter()
                        .map(|b| b.inner_wall_speed_mm_s)
                        .fold(f64::INFINITY, f64::min),
                    eff_list
                        .iter()
                        .map(|b| b.sparse_infill_speed_mm_s)
                        .fold(f64::INFINITY, f64::min),
                    eff_list
                        .iter()
                        .map(|b| b.internal_solid_infill_speed_mm_s)
                        .fold(f64::INFINITY, f64::min),
                    eff_list
                        .iter()
                        .map(|b| b.gap_infill_speed_mm_s)
                        .fold(f64::INFINITY, f64::min),
                    false,
                    true,
                    &mut failures,
                );
            }
        }
    }

    // ------------------------------------------------------------------
    // 11. Pillar OHC (OHC-01..04)
    // ------------------------------------------------------------------
    let ov_thr_list = as_list_csv(ps.get("overhang_fan_threshold"));
    let ov_fan_list = as_list_csv(ps.get("overhang_fan_speed"));
    let fan_max_list = as_list_csv(ps.get("fan_max_speed"));
    let en_ov_fan_list = as_list_csv(ps.get("enable_overhang_bridge_fan"));

    if opts.enforce_overhang_cooling_coupling {
        for i in 0..n_slots {
            let (wsp_ohc, slabel_ohc) = resolve_slot_material_spec(i, ps);
            let ohc_spec = wsp_ohc
                .as_ref()
                .and_then(|w| get_overhang_cooling_spec(w.material_key).ok());
            let fsnap = fil_snaps.get(&(i + 1));

            let raw_thr = ov_thr_list.get(i).map(|s| s.trim()).unwrap_or("");
            if !VALID_OVERHANG_FAN_THRESHOLDS_WITH_100.contains(&raw_thr) {
                failures.push(format!(
                    "OHC-01: 耗材槽 {} ({slabel_ohc}) overhang_fan_threshold={raw_thr:?} 非 Bambu Studio 合法枚举 {VALID_OVERHANG_FAN_THRESHOLDS_WITH_100:?}",
                    i + 1
                ));
            }
            if let Some(fs) = fsnap {
                if !fs.contains_key("overhang_fan_threshold") {
                    failures.push(format!(
                        "OHC-01: 耗材槽 {} filament_settings_{}.config 缺少必查双载体键 'overhang_fan_threshold'",
                        i + 1,
                        i + 1
                    ));
                } else {
                    let f_thr_arr = as_list_csv(fs.get("overhang_fan_threshold"));
                    let f_thr = f_thr_arr.first().map(|s| s.trim()).unwrap_or("");
                    if f_thr != raw_thr {
                        failures.push(format!(
                            "OHC-01: 耗材槽 {} filament_settings_{}.config overhang_fan_threshold={f_thr_arr:?} 与 project_settings={raw_thr:?} 双载体分裂",
                            i + 1,
                            i + 1
                        ));
                    }
                }
            }

            let en_ov_raw = en_ov_fan_list.get(i).map(|s| s.trim()).unwrap_or("");
            if en_ov_raw != "1" {
                failures.push(format!(
                    "OHC-02: 耗材槽 {} ({slabel_ohc}) enable_overhang_bridge_fan={en_ov_raw:?} != '1' (禁止关闭悬垂与桥接强冷风总开关)",
                    i + 1
                ));
            }
            if let Some(fs) = fsnap {
                if !fs.contains_key("enable_overhang_bridge_fan") {
                    failures.push(format!(
                        "OHC-02: 耗材槽 {} filament_settings_{}.config 缺少必查双载体键 'enable_overhang_bridge_fan'",
                        i + 1,
                        i + 1
                    ));
                } else {
                    let f_en_arr = as_list_csv(fs.get("enable_overhang_bridge_fan"));
                    if f_en_arr.first().map(|s| s.trim()) != Some("1") {
                        failures.push(format!(
                            "OHC-02: 耗材槽 {} filament_settings_{}.config enable_overhang_bridge_fan={f_en_arr:?} != '1'",
                            i + 1,
                            i + 1
                        ));
                    }
                }
            }

            let ov_v = ov_fan_list.get(i).and_then(|s| parse_float_str(s));
            let fmax_v = fan_max_list.get(i).and_then(|s| parse_float_str(s));
            match ov_v {
                None => failures.push(format!(
                    "OHC-02: 耗材槽 {} ({slabel_ohc}) overhang_fan_speed={:?} 非法",
                    i + 1,
                    ov_fan_list.get(i)
                )),
                Some(v) if !(0.0..=100.0).contains(&v) => failures.push(format!(
                    "OHC-02: 耗材槽 {} ({slabel_ohc}) overhang_fan_speed={:?} 非法",
                    i + 1,
                    ov_fan_list.get(i)
                )),
                Some(v) => {
                    if let Some(os) = ohc_spec.as_ref() {
                        let (w_lo, w_hi) = os.overhang_fan_speed_window_pct;
                        if v < (w_lo as f64) - 1e-6 || v > (w_hi as f64) + 1e-6 {
                            failures.push(format!(
                                "OHC-02: 耗材槽 {} ({slabel_ohc}, {}) overhang_fan_speed={v}% 越出材质冷却耦合窗 [{w_lo}, {w_hi}]%",
                                i + 1,
                                os.cooling_class
                            ));
                        }
                    }
                    if let Some(fm) = fmax_v
                        && v < fm - 1e-6
                    {
                        failures.push(format!(
                            "OHC-02: 耗材槽 {} ({slabel_ohc}) overhang_fan_speed={v}% < 常规最大风 fan_max_speed={fm}%",
                            i + 1
                        ));
                    }
                }
            }
            if let Some(fs) = fsnap {
                if !fs.contains_key("overhang_fan_speed") {
                    failures.push(format!(
                        "OHC-02: 耗材槽 {} filament_settings_{}.config 缺少必查双载体键 'overhang_fan_speed'",
                        i + 1,
                        i + 1
                    ));
                } else {
                    let f_ov_arr = as_list_csv(fs.get("overhang_fan_speed"));
                    let f_ov_v = f_ov_arr.first().and_then(|s| parse_float_str(s));
                    if f_ov_v.is_none_or(|fv| ov_v.is_some_and(|ov| (fv - ov).abs() > 1e-6)) {
                        failures.push(format!(
                            "OHC-02: 耗材槽 {} filament_settings_{}.config overhang_fan_speed={f_ov_arr:?} 与 project_settings={ov_v:?} 双载体分裂",
                            i + 1,
                            i + 1
                        ));
                    }
                }
            }
        }
        // R-OHC-1 smuggling guard
        for (&oid, om) in &ctx.model_settings.objects {
            for &fk in OHC_FORBIDDEN_LCR_KEYS {
                let code_smg = if fk == "overhang_fan_threshold" {
                    "OHC-01"
                } else {
                    "OHC-02"
                };
                if let Some(v) = om.own_meta.get(fk) {
                    failures.push(format!(
                        "{code_smg}: 对象 {:?} (id={oid}) 禁止走私耗材级悬垂风控键 {fk}={v:?}",
                        om.name
                    ));
                }
                for part in &om.parts {
                    if let Some(v) = part.meta.get(fk) {
                        failures.push(format!(
                            "{code_smg}: 对象 {:?} (id={oid}) part={} 禁止走私耗材级悬垂风控键 {fk}={v:?}",
                            om.name, part.part_id
                        ));
                    }
                }
            }
        }
        for (&lcr_oid, ranges) in &ctx.layer_config_ranges {
            for rng in ranges {
                for &fk in OHC_FORBIDDEN_LCR_KEYS {
                    if let Some(v) = rng.options.get(fk) {
                        let code_smg = if fk == "overhang_fan_threshold" {
                            "OHC-01"
                        } else {
                            "OHC-02"
                        };
                        failures.push(format!(
                            "{code_smg}: layer_config_ranges obj={lcr_oid} [{}..{}] 禁止走私悬垂风控键 {fk}={v:?}",
                            rng.min_z, rng.max_z
                        ));
                    }
                }
            }
        }
    }

    let mut ohc_flag_checks: Vec<(&str, &str, &str)> = Vec::new();
    if opts.enforce_overhang_cooling_coupling {
        ohc_flag_checks.push((
            "OHC-03",
            "seam_placement_away_from_overhangs",
            "接缝严禁落入悬垂面 (防下垂起瘤)",
        ));
    }
    if opts.require_detect_overhang_wall || opts.enforce_overhang_cooling_coupling {
        ohc_flag_checks.push((
            "OHC-04",
            "detect_overhang_wall",
            "必须开启悬垂壁检测 (否则慢速悬垂+悬垂强冷风全链静默失灵)",
        ));
    }
    for (ohc_code, flag_key, flag_reason) in ohc_flag_checks {
        let ps_flag = ps
            .get(flag_key)
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        if ps_flag != "1" {
            failures.push(format!(
                "{ohc_code}: project_settings.config {flag_key}={:?} != '1' ({flag_reason})",
                ps.get(flag_key)
            ));
        }
        if let Some(p) = proc_snap {
            if !p.contains_key(flag_key) {
                failures.push(format!(
                    "{ohc_code}: process_settings_1.config 缺少必查双载体键 {flag_key:?} (双载体分裂)"
                ));
            } else {
                let pf = p
                    .get(flag_key)
                    .map(value_to_trimmed_string)
                    .unwrap_or_default();
                if pf != "1" {
                    failures.push(format!(
                        "{ohc_code}: process_settings_1.config {flag_key}={:?} != '1' (双载体分裂)",
                        p.get(flag_key)
                    ));
                }
            }
        }
        for (&oid, om) in &ctx.model_settings.objects {
            if let Some(v) = om.own_meta.get(flag_key)
                && v.trim() != "1"
            {
                failures.push(format!(
                    "{ohc_code}: 对象 {:?} (id={oid}) 偷关 {flag_key}={v:?} ({flag_reason})",
                    om.name
                ));
            }
            for part in &om.parts {
                if let Some(v) = part.meta.get(flag_key)
                    && v.trim() != "1"
                {
                    failures.push(format!(
                        "{ohc_code}: 对象 {:?} (id={oid}) part={} 偷关 {flag_key}={v:?} ({flag_reason})",
                        om.name, part.part_id
                    ));
                }
            }
        }
        for (&lcr_oid, ranges) in &ctx.layer_config_ranges {
            for rng in ranges {
                if let Some(v) = rng.options.get(flag_key)
                    && v.trim() != "1"
                {
                    failures.push(format!(
                        "{ohc_code}: layer_config_ranges obj={lcr_oid} [{}..{}] 偷关 {flag_key}={v:?} ({flag_reason})",
                        rng.min_z, rng.max_z
                    ));
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // 12. TSP / BSP / IRN full-carrier audit
    // ------------------------------------------------------------------
    if opts.enforce_top_surface_pattern_tree {
        let tsp_rep = audit_top_surface_pattern_carriers_with_opts(
            ctx,
            true,
            0.05,
            20.0,
            opts.enforce_seamless_bottom_fusion,
        );
        let bsp_rep = audit_bottom_surface_pattern_carriers_with_opts(
            ctx,
            0.05,
            20.0,
            opts.enforce_seamless_bottom_fusion,
        );
        let irn_rep = audit_ironing_carriers(ctx, 0.05, 20.0, "slide");
        tsp_passed = tsp_rep.passed && bsp_rep.passed && irn_rep.passed;
        for tf in tsp_rep
            .failures
            .into_iter()
            .chain(bsp_rep.failures)
            .chain(irn_rep.failures)
        {
            if !failures.contains(&tf) {
                failures.push(tf);
            }
        }
        for tw in tsp_rep
            .warnings
            .into_iter()
            .chain(bsp_rep.warnings)
            .chain(irn_rep.warnings)
        {
            if !warnings.contains(&tw) {
                warnings.push(tw);
            }
        }
    }

    // ------------------------------------------------------------------
    // 13. ILA-01: Interlayer adhesion cooling window dual-carrier lock
    // ------------------------------------------------------------------
    let cf_first_list = as_list_csv(ps.get("close_fan_the_first_x_layers"));
    let fan_min_list_ila = as_list_csv(ps.get("fan_min_speed"));
    let fan_cool_lt_list = as_list_csv(ps.get("fan_cooling_layer_time"));
    let slow_lt_list_ila = as_list_csv(ps.get("slow_down_layer_time"));
    let noz_temp_list_ila = as_list_csv(ps.get("nozzle_temperature"));
    let noz_temp_per_fil_ila = if n_slots > 0
        && noz_temp_list_ila.len() >= n_slots
        && noz_temp_list_ila.len().is_multiple_of(n_slots)
    {
        noz_temp_list_ila.len() / n_slots
    } else {
        1
    };

    if opts.enforce_interlayer_adhesion_window {
        for i in 0..n_slots {
            let (wsp_ila, slabel_ila) = resolve_slot_material_spec(i, ps);
            let ila_mat_key = wsp_ila
                .as_ref()
                .map(|w| w.material_key)
                .unwrap_or("bambu_petg_cf");
            let ila_spec = get_interlayer_adhesion_spec(ila_mat_key)
                .or_else(|_| get_interlayer_adhesion_spec("bambu_petg_cf"))
                .expect("bambu_petg_cf ILA spec exists");
            let fsnap_ila = fil_snaps.get(&(i + 1));

            for (dk_ila, ps_arr_ila) in [
                ("close_fan_the_first_x_layers", &cf_first_list),
                ("fan_min_speed", &fan_min_list_ila),
                ("fan_max_speed", &fan_max_list),
                ("fan_cooling_layer_time", &fan_cool_lt_list),
                ("additional_cooling_fan_speed", &aux_fan_list),
            ] {
                let ps_val_ila = ps_arr_ila.get(i).map(|s| s.trim()).unwrap_or("");
                if ps_val_ila.is_empty() {
                    failures.push(format!(
                        "ILA-01: 耗材槽 {} ({slabel_ila}) project_settings.config 缺少必查热历史键 {dk_ila:?}",
                        i + 1
                    ));
                }
                if let Some(fs) = fsnap_ila {
                    if !fs.contains_key(dk_ila) {
                        failures.push(format!(
                            "ILA-01: 耗材槽 {} ({slabel_ila}) filament_settings_{}.config 缺少必查双载体键 {dk_ila:?} (双载体分裂)",
                            i + 1,
                            i + 1
                        ));
                    } else if !ps_val_ila.is_empty() {
                        let ps_v = Value::String(ps_val_ila.to_string());
                        if !dual_vals_equal_csv(Some(&ps_v), fs.get(dk_ila)) {
                            failures.push(format!(
                                "ILA-01: 耗材槽 {} ({slabel_ila}) filament_settings_{}.config {dk_ila}={:?} 与 project_settings={ps_val_ila:?} 双载体分裂",
                                i + 1,
                                i + 1,
                                fs.get(dk_ila)
                            ));
                        }
                    }
                }
            }

            let cf_v_ila = cf_first_list.get(i).and_then(|s| parse_strict_float_str(s));
            if cf_v_ila.is_none_or(|v| v < (ila_spec.no_cooling_first_layers_min as f64) - 1e-6) {
                failures.push(format!(
                    "ILA-01: 耗材槽 {} ({slabel_ila}) close_fan_the_first_x_layers={cf_v_ila:?} < {} 首层热保护下限 {} 层",
                    i + 1,
                    ila_spec.material_key,
                    ila_spec.no_cooling_first_layers_min
                ));
            }
            let raw_fmin = fan_min_list_ila.get(i).map(|s| s.trim()).unwrap_or("");
            let raw_fmax = fan_max_list.get(i).map(|s| s.trim()).unwrap_or("");
            let raw_aux = aux_fan_list.get(i).map(|s| s.trim()).unwrap_or("");
            let fmin_v = if raw_fmin.is_empty() {
                None
            } else {
                parse_strict_float_str(raw_fmin)
            };
            let fmax_v = if raw_fmax.is_empty() {
                None
            } else {
                parse_strict_float_str(raw_fmax)
            };
            let aux_v = if raw_aux.is_empty() {
                None
            } else {
                parse_strict_float_str(raw_aux)
            };
            match fmin_v {
                Some(v) if (0.0..=100.0).contains(&v) => {
                    if v > ila_spec.u_fan_bond_cap + 1e-6 {
                        failures.push(format!(
                            "ILA-01: 耗材槽 {} ({slabel_ila}) fan_min_speed={v}% > 焊合稳态基础风上限 {}%",
                            i + 1,
                            ila_spec.u_fan_bond_cap
                        ));
                    }
                }
                _ => failures.push(format!(
                    "ILA-01: 耗材槽 {} ({slabel_ila}) fan_min_speed={raw_fmin:?} 非合法 [0, 100] 纯数值 (fail-closed)",
                    i + 1
                )),
            }
            match fmax_v {
                Some(v) if (0.0..=100.0).contains(&v) => {
                    if v > ila_spec.u_fan_max_cap + 1e-6 {
                        failures.push(format!(
                            "ILA-01: 耗材槽 {} ({slabel_ila}) fan_max_speed={v}% > {} 层间焊合常规风速上限 {}%",
                            i + 1,
                            ila_spec.material_key,
                            ila_spec.u_fan_max_cap
                        ));
                    }
                }
                _ => failures.push(format!(
                    "ILA-01: 耗材槽 {} ({slabel_ila}) fan_max_speed={raw_fmax:?} 非合法 [0, 100] 纯数值 (fail-closed)",
                    i + 1
                )),
            }
            if let (Some(mn), Some(mx)) = (fmin_v, fmax_v)
                && mn > mx + 1e-6
            {
                failures.push(format!(
                    "ILA-01: 耗材槽 {} ({slabel_ila}) fan_min_speed={mn}% > fan_max_speed={mx}%",
                    i + 1
                ));
            }
            match aux_v {
                Some(v) if (0.0..=100.0).contains(&v) => {
                    if v > ila_spec.aux_fan_max_pct + 1e-6 {
                        failures.push(format!(
                            "ILA-01: 耗材槽 {} ({slabel_ila}) additional_cooling_fan_speed={v}% > {} 侧吹辅扇上限 {}% (热冲击剥离风险)",
                            i + 1,
                            ila_spec.material_key,
                            ila_spec.aux_fan_max_pct
                        ));
                    }
                }
                _ => failures.push(format!(
                    "ILA-01: 耗材槽 {} ({slabel_ila}) additional_cooling_fan_speed={raw_aux:?} 非合法 [0, 100] 纯数值 (fail-closed)",
                    i + 1
                )),
            }
            let tcool_v = fan_cool_lt_list
                .get(i)
                .and_then(|s| parse_strict_float_str(s));
            let tslow_v = slow_lt_list_ila
                .get(i)
                .and_then(|s| parse_strict_float_str(s))
                .filter(|&v| v > 0.0)
                .unwrap_or(6.0);
            let tcool_min = FAN_COOLING_LAYER_TIME_MIN_OPT_S.max(tslow_v);
            if tcool_v.is_none_or(|v| v < tcool_min - 1e-6) {
                failures.push(format!(
                    "ILA-01: 耗材槽 {} ({slabel_ila}) fan_cooling_layer_time={tcool_v:?} s < 防塌/慢层下限 {tcool_min} s",
                    i + 1
                ));
            } else if let Some(v) = tcool_v
                && ila_spec.u_fan_max_cap < 95.0
                && v > 22.0 + 1e-6
            {
                failures.push(format!(
                    "ILA-01: 耗材槽 {} ({slabel_ila}) fan_cooling_layer_time={v} s > 22.0 s (过早抬升部件风速削弱中短层层间焊合, 请收紧至 15 s [PETG-CF] / 18 s [PETG/TPU])",
                    i + 1
                ));
            }
        }
        for (&oid_s, om_s) in &ctx.model_settings.objects {
            for &fk_i in ILA_FORBIDDEN_SMUGGLE_KEYS {
                if let Some(v) = om_s.own_meta.get(fk_i) {
                    failures.push(format!(
                        "ILA-01: 对象 {:?} (id={oid_s}) <object> 禁止走私耗材冷却键 {fk_i}={v:?}",
                        om_s.name
                    ));
                }
                for part in &om_s.parts {
                    if let Some(v) = part.meta.get(fk_i) {
                        failures.push(format!(
                            "ILA-01: 对象 {:?} (id={oid_s}) part={} 禁止走私耗材冷却键 {fk_i}={v:?}",
                            om_s.name, part.part_id
                        ));
                    }
                }
            }
        }
        for (&lcr_oid_i, ranges_i) in &ctx.layer_config_ranges {
            for rng in ranges_i {
                for &fk_i in ILA_FORBIDDEN_SMUGGLE_KEYS {
                    if let Some(v) = rng.options.get(fk_i) {
                        failures.push(format!(
                            "ILA-01: layer_config_ranges obj={lcr_oid_i} [{}..{}] 禁止走私耗材冷却键 {fk_i}={v:?}",
                            rng.min_z, rng.max_z
                        ));
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // 14. Mesh geometry + Layout + WRP-03..04 + DLM-01..02 + TIP-01..04 + SPD-05a + OHC-01
    // ------------------------------------------------------------------
    let need_mesh_geom = opts.enforce_warping_thermal_shock
        || opts.enforce_tipping_stability
        || opts.enforce_plate_layout_safety
        || opts.enforce_safe_speed_bounds
        || opts.enforce_overhang_cooling_coupling
        || opts.enforce_delamination_safety;

    if need_mesh_geom && let Some(root_pm) = ctx.parsed_models.get("3D/3dmodel.model") {
        let pa_pts = parse_xy_points(ps.get("printable_area"));
        let (pa_x0, pa_x1, pa_y0, pa_y1) = if !pa_pts.is_empty() {
            let x0 = pa_pts.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
            let x1 = pa_pts
                .iter()
                .map(|p| p[0])
                .fold(f64::NEG_INFINITY, f64::max);
            let y0 = pa_pts.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
            let y1 = pa_pts
                .iter()
                .map(|p| p[1])
                .fold(f64::NEG_INFINITY, f64::max);
            (x0, x1, y0, y1)
        } else {
            (0.0, opts.bed_width_mm, 0.0, opts.bed_depth_mm)
        };
        let exclude_polys = split_exclude_polygons(&parse_xy_points(ps.get("bed_exclude_area")));

        let mut plate_items: BTreeMap<i64, Vec<PlateItemGeom>> = BTreeMap::new();
        let inst_by_bidx: BTreeMap<usize, &(usize, i64, String, crate::archive::MeshData)> = ctx
            .object_instance_meshes
            .iter()
            .map(|entry| (entry.0, entry))
            .collect();
        let mut oid_instance_counts: BTreeMap<i64, usize> = BTreeMap::new();
        for entry in &ctx.object_instance_meshes {
            *oid_instance_counts.entry(entry.1).or_insert(0) += 1;
        }

        #[derive(Default)]
        struct BuildItemGeomOutcome {
            failures: Vec<String>,
            brim_req_name: Option<String>,
            brim_req_id: Option<i64>,
            brim_exempt_pid: Option<i64>,
            min_warp_sf: Option<f64>,
            min_tip_sf: Option<f64>,
            min_dlm_sf: Option<f64>,
            min_ila_ratio: Option<f64>,
            plate_item: Option<(i64, PlateItemGeom)>,
            audited_oid: Option<i64>,
        }

        let per_build_outcomes: Vec<BuildItemGeomOutcome> = root_pm
            .build_items
            .par_iter()
            .enumerate()
            .map(|(idx0, item)| {
                let mut item_out = BuildItemGeomOutcome::default();
                let failures = &mut item_out.failures;
                let build_item_idx_g = idx0 + 1;
                let oid_int = item.object_id.parse::<i64>().unwrap_or(0);
                let om_opt = ctx.model_settings.objects.get(&oid_int);
                let oname = om_opt
                    .map(|o| o.name.clone())
                    .unwrap_or_else(|| format!("object_{}", item.object_id));
                let pid = ctx
                    .model_settings
                    .object_to_plate
                    .get(&oid_int)
                    .copied()
                    .unwrap_or(1);

                // LAY-06 transform check
                if let Some(ref tf_raw) = item.raw_transform {
                    let tf_vals: Vec<Option<f64>> = tf_raw
                        .split_whitespace()
                        .map(parse_strict_float_str)
                        .collect();
                    if tf_vals.len() != 12 || tf_vals.iter().any(Option::is_none) {
                        if opts.enforce_plate_layout_safety {
                            failures.push(format!(
                                "LAY-06: 对象 {oname:?} <item transform> 非 12 元有限仿射矩阵: {tf_raw:?}"
                            ));
                        }
                        return item_out;
                    }
                    let v: Vec<f64> = tf_vals.into_iter().map(Option::unwrap).collect();
                    let det_val = v[0] * (v[4] * v[8] - v[7] * v[5])
                        - v[3] * (v[1] * v[8] - v[7] * v[2])
                        + v[6] * (v[1] * v[5] - v[4] * v[2]);
                    if !det_val.is_finite() || det_val <= 1e-9 {
                        if opts.enforce_plate_layout_safety {
                            failures.push(format!(
                                "LAY-06: 对象 {oname:?} <item transform> 行列式 det={det_val:.4} <= 0 (非法镜像/退化变换)"
                            ));
                        }
                        return item_out;
                    }
                }

                let Some(&(_, _, _, mesh)) = inst_by_bidx.get(&build_item_idx_g) else {
                    return item_out;
                };
                if mesh.verts.is_empty() || mesh.tris.is_empty() {
                    return item_out;
                }
                let verts_all = &mesh.verts;
                let tris_all = &mesh.tris;

                // Merge object + <part> strictest brim attributes
                let mut obj_brim_type = om_opt
                    .and_then(|o| o.own_meta.get("brim_type"))
                    .map(|s| s.trim().to_ascii_lowercase())
                    .unwrap_or_else(|| global_brim_type.clone());
                let mut obj_brim_w = om_opt
                    .and_then(|o| o.own_meta.get("brim_width"))
                    .and_then(|s| parse_float_str(s))
                    .unwrap_or(global_brim_width);
                let mut obj_brim_gap = om_opt
                    .and_then(|o| o.own_meta.get("brim_object_gap"))
                    .and_then(|s| parse_float_str(s))
                    .unwrap_or(global_brim_gap);
                if let Some(om) = om_opt {
                    for part in &om.parts {
                        if let Some(bt) = part.meta.get("brim_type")
                            && !bt.trim().is_empty()
                        {
                            obj_brim_type = bt.trim().to_ascii_lowercase();
                        }
                        if let Some(pw) =
                            part.meta.get("brim_width").and_then(|s| parse_float_str(s))
                        {
                            obj_brim_w = obj_brim_w.min(pw);
                        }
                        if let Some(pg) = part
                            .meta
                            .get("brim_object_gap")
                            .and_then(|s| parse_float_str(s))
                        {
                            obj_brim_gap = obj_brim_gap.max(pg);
                        }
                    }
                }
                let eff_outer_brim_w =
                    if obj_brim_type == "outer_only" || obj_brim_type == "outer_and_inner" {
                        obj_brim_w
                    } else {
                        0.0
                    };

                let slot_idx = om_opt
                    .and_then(|o| o.own_meta.get("extruder"))
                    .and_then(|s| s.trim().parse::<usize>().ok())
                    .filter(|&ex| ex >= 1 && ex <= n_slots.max(1))
                    .map(|ex| ex - 1)
                    .unwrap_or(0);
                let (spec_opt, slabel) = resolve_slot_material_spec(slot_idx, ps);
                let eff_mat_key = spec_opt
                    .as_ref()
                    .map(|s| s.material_key)
                    .unwrap_or("bambu_petg_cf");

                let mesh_raw_owned;
                let mesh_raw = if oid_instance_counts.get(&oid_int).copied().unwrap_or(0) == 1
                    && let Some(cached) =
                        opts.precomputed_mesh_integrity.and_then(|m| m.get(&oid_int))
                {
                    cached
                } else {
                    match analyze_indexed_mesh_integrity_core(verts_all, tris_all, 0.10, 0.15, 1e-4)
                    {
                        Ok(r) => {
                            mesh_raw_owned = r;
                            &mesh_raw_owned
                        }
                        Err(_) => return item_out,
                    }
                };
            let height_mm = mesh_raw.height_mm;
            let z_min_obj = mesh_raw.z_min_mm;
            let bed_area = mesh_raw.bed_contact_area_mm2;
            let bed_d_eq = mesh_raw.bed_d_eq_mm;
            let slenderness = mesh_raw.slenderness_h_over_d_eq;
            let signed_vol = mesh_raw.signed_volume_mm3;
            let cg_z_rel = (mesh_raw.centroid_xyz[2] - z_min_obj).clamp(0.05, height_mm.max(0.05));
            let cg_margin = mesh_raw.centroid_overhang_margin_mm;
            let bed_dx = (mesh_raw.bed_xy_bbox[1] - mesh_raw.bed_xy_bbox[0]).max(0.0);
            let bed_dy = (mesh_raw.bed_xy_bbox[3] - mesh_raw.bed_xy_bbox[2]).max(0.0);
            let l_diag = bed_dx.hypot(bed_dy);
            let (bed_verts_w, _) = extract_bed_subset(verts_all, tris_all, 0.35);
            let bed_pts_xy: Vec<[f64; 2]> = bed_verts_w.iter().map(|v| [v[0], v[1]]).collect();
            let hull_min_w = if bed_pts_xy.len() >= 3 {
                hull_min_width_mm(&bed_pts_xy)
            } else {
                0.0
            };
            let bed_min_w = if hull_min_w > 0.1 {
                hull_min_w
            } else if bed_dx > 0.0 && bed_dy > 0.0 {
                bed_dx.min(bed_dy)
            } else {
                bed_d_eq
            };

            // --- OHC-01 mesh overhang cantilever ratio ---
            let mut obj_has_overhang_ohc = false;
            if opts.enforce_overhang_cooling_coupling && !tris_all.is_empty() {
                let h_obj_base = om_opt
                    .and_then(|o| o.own_meta.get("layer_height"))
                    .and_then(|s| parse_strict_float_str(s))
                    .unwrap_or(global_lh_spd);
                let w_obj_base = om_opt
                    .and_then(|o| o.own_meta.get("outer_wall_line_width"))
                    .and_then(|s| parse_strict_float_str(s))
                    .unwrap_or(global_w_ow);
                let lcr_obj_oh = ctx.layer_config_ranges.get(&build_item_idx_g).or_else(|| {
                    oid_to_ms_idx
                        .get(&oid_int)
                        .and_then(|mi| ctx.layer_config_ranges.get(mi))
                });
                let phi_crit = opts
                    .max_overhang_cantilever_for_50pct_fan
                    .unwrap_or(OVERHANG_CANTILEVER_50PCT_LIMIT);
                let mut crit_phis: Vec<f64> = Vec::new();
                let mut area_crit = 0.0_f64;
                for &[i0, i1, i2] in tris_all {
                    let (Some(&v0), Some(&v1), Some(&v2)) = (
                        verts_all.get(i0 as usize),
                        verts_all.get(i1 as usize),
                        verts_all.get(i2 as usize),
                    ) else {
                        continue;
                    };
                    let cr = cross3(sub3(v1, v0), sub3(v2, v0));
                    let nlen = norm3(cr);
                    if nlen <= 1e-12 {
                        continue;
                    }
                    let mut nz = cr[2] / nlen;
                    if signed_vol < 0.0 {
                        nz = -nz;
                    }
                    let z_rel = (v0[2] + v1[2] + v2[2]) / 3.0 - z_min_obj;
                    if z_rel > 1.0 && nz <= -0.5 && nz > -0.9659258262890683 {
                        let mut h_loc = h_obj_base;
                        let mut w_loc = w_obj_base;
                        if let Some(ranges) = lcr_obj_oh {
                            for rng in ranges {
                                if z_rel >= rng.min_z - 1e-6 && z_rel <= rng.max_z + 1e-6 {
                                    if let Some(lh_b) = rng
                                        .options
                                        .get("layer_height")
                                        .and_then(|s| parse_strict_float_str(s))
                                        && lh_b > 0.0
                                    {
                                        h_loc = lh_b;
                                    }
                                    if let Some(w_b) = rng
                                        .options
                                        .get("outer_wall_line_width")
                                        .and_then(|s| parse_strict_float_str(s))
                                        && w_b > 0.0
                                    {
                                        w_loc = w_b;
                                    }
                                }
                            }
                        }
                        let sin_a = -nz;
                        let cos_a = (1.0 - nz * nz).max(1e-12).sqrt();
                        let phi_oh = (h_loc * (sin_a / cos_a)) / w_loc.max(1e-6);
                        if phi_oh >= phi_crit - 1e-6 {
                            area_crit += 0.5 * nlen;
                            crit_phis.push(phi_oh);
                        }
                    }
                }
                if area_crit >= opts.overhang_cooling_min_area_mm2 - 1e-6 {
                    obj_has_overhang_ohc = true;
                    crit_phis.sort_by(f64::total_cmp);
                    let phi_p90 = if crit_phis.is_empty() {
                        0.0
                    } else {
                        let pos = 0.90 * ((crit_phis.len() - 1) as f64);
                        let lo = pos.floor() as usize;
                        let hi = pos.ceil() as usize;
                        let frac = pos - (lo as f64);
                        crit_phis[lo] * (1.0 - frac) + crit_phis[hi] * frac
                    };
                    let mut part_ohc_slots: BTreeSet<usize> = BTreeSet::new();
                    if let Some(om) = om_opt {
                        for part in &om.parts {
                            if let Some(ex) = part
                                .meta
                                .get("extruder")
                                .and_then(|s| s.trim().parse::<usize>().ok())
                                && ex >= 1
                                && ex <= n_slots.max(1)
                            {
                                part_ohc_slots.insert(ex - 1);
                            }
                        }
                    }
                    let obj_ohc_slots: BTreeSet<usize> = if om_opt
                        .is_some_and(|o| o.own_meta.contains_key("extruder"))
                        || part_ohc_slots.is_empty()
                    {
                        let mut s = part_ohc_slots;
                        s.insert(slot_idx);
                        s
                    } else {
                        part_ohc_slots
                    };
                    for s_idx_oh in obj_ohc_slots {
                        let (wsp_s, slabel_s) = resolve_slot_material_spec(s_idx_oh, ps);
                        let Some(ohc_spec_s) = wsp_s
                            .as_ref()
                            .and_then(|w| get_overhang_cooling_spec(w.material_key).ok())
                        else {
                            continue;
                        };
                        let thr_raw = ov_thr_list.get(s_idx_oh).map(|s| s.trim()).unwrap_or("");
                        let thr_val = if thr_raw.ends_with('%') {
                            parse_float_str(thr_raw)
                        } else {
                            None
                        };
                        if thr_val
                            .is_none_or(|v| v > ohc_spec_s.overhang_fan_threshold_max_pct + 1e-6)
                        {
                            failures.push(format!(
                                "OHC-01: 盘 {pid} 对象 {oname:?} ({slabel_s}, {}) 检出悬臂比 phi_oh >= {phi_crit:.2} 悬垂面积 {area_crit:.1} mm² (>= {} mm², P90={phi_p90:.3}), 但耗材槽 {} overhang_fan_threshold={thr_raw:?} > 材质上限 {}% (推荐 {:?}, 否则 45° 悬垂漏触发强冷风引发喷嘴烘烤卷边)",
                                ohc_spec_s.cooling_class,
                                opts.overhang_cooling_min_area_mm2,
                                s_idx_oh + 1,
                                ohc_spec_s.overhang_fan_threshold_max_pct,
                                ohc_spec_s.overhang_fan_threshold_recommended
                            ));
                        }
                    }
                }
            }

            // --- P10 WRP-03..04: large-footprint warping ---
            if opts.enforce_warping_thermal_shock
                && l_diag > 120.0
                && height_mm > 0.1
                && let Some(spec) = spec_opt.as_ref()
            {
                let aux_v = aux_fan_list
                    .get(slot_idx)
                    .and_then(|s| parse_float_str(s))
                    .unwrap_or(0.0)
                    .clamp(0.0, 100.0);
                let exh_v = exh_fan_list
                    .get(slot_idx)
                    .and_then(|s| parse_float_str(s))
                    .unwrap_or(100.0)
                    .clamp(0.0, 100.0);
                let bed_low = bed_type_raw.to_ascii_lowercase();
                let (k_bi, k_bc) = if bed_low.contains("textured") {
                    ("textured_plate_temp_initial_layer", "textured_plate_temp")
                } else if bed_low.contains("smooth")
                    || bed_low.contains("high")
                    || bed_low.contains("hot")
                {
                    ("hot_plate_temp_initial_layer", "hot_plate_temp")
                } else {
                    ("eng_plate_temp_initial_layer", "eng_plate_temp")
                };
                let t_bi = as_list_csv(ps.get(k_bi))
                    .get(slot_idx)
                    .and_then(|s| parse_float_str(s))
                    .filter(|&v| v > 0.0)
                    .unwrap_or(spec.t_bed_ref_c);
                let t_bc = as_list_csv(ps.get(k_bc))
                    .get(slot_idx)
                    .and_then(|s| parse_float_str(s))
                    .filter(|&v| v > 0.0)
                    .unwrap_or(t_bi);
                let r_corner = estimate_outer_corner_radius_mm(&bed_pts_xy);

                if let Some(amb) = opts.ambient
                    && spec.winter_max_exhaust_fan_pct < 100.0
                    && let Ok(amb_adj) = solve_ambient_process_adjustments(
                        eff_mat_key,
                        Some(amb),
                        None,
                        None,
                        true,
                        18.0,
                        "unknown",
                        t_bc,
                        6.0,
                    )
                    && amb_adj.cold_warp_risk
                    && exh_v > spec.winter_max_exhaust_fan_pct + 1e-6
                {
                    failures.push(format!(
                        "WRP-03: 冬季低温工况 (T_amb={}°C, cold_warp_risk=True) 大底件 {oname:?} (L_diag={l_diag:.1} mm, {slabel}) 排风扇 {exh_v}% > 冬季上限 {}%",
                        amb_adj.resolved.t_ambient_c, spec.winter_max_exhaust_fan_pct
                    ));
                }

                let warp_req_sf = opts.min_warping_sf.unwrap_or(1.15);
                let eff_warp_brim_w = if obj_brim_gap <= 0.20 + 1e-6 {
                    eff_outer_brim_w
                } else {
                    0.0
                };
                if let (Ok(warp_no_brim), Ok(warp_no_brim_nom), Ok(warp_eff)) = (
                    solve_warping_risk_budget(
                        eff_mat_key,
                        &bed_type_raw,
                        l_diag,
                        height_mm,
                        r_corner,
                        wall_loops_i,
                        infill_frac,
                        aux_v,
                        exh_v,
                        Some(t_bi),
                        Some(t_bc),
                        "no_brim",
                        0.0,
                        0.10,
                        opts.ambient,
                    ),
                    solve_warping_risk_budget(
                        eff_mat_key,
                        &bed_type_raw,
                        l_diag,
                        height_mm,
                        r_corner,
                        wall_loops_i,
                        infill_frac,
                        aux_v,
                        exh_v,
                        Some(t_bi),
                        Some(t_bc),
                        "no_brim",
                        0.0,
                        0.10,
                        None,
                    ),
                    solve_warping_risk_budget(
                        eff_mat_key,
                        &bed_type_raw,
                        l_diag,
                        height_mm,
                        r_corner,
                        wall_loops_i,
                        infill_frac,
                        aux_v,
                        exh_v,
                        Some(t_bi),
                        Some(t_bc),
                        if eff_warp_brim_w > 0.0 {
                            &obj_brim_type
                        } else {
                            "no_brim"
                        },
                        eff_warp_brim_w,
                        obj_brim_gap,
                        opts.ambient,
                    ),
                ) {
                    item_out.min_warp_sf = Some(
                        item_out
                            .min_warp_sf
                            .map(|m| m.min(warp_eff.safety_factor))
                            .unwrap_or(warp_eff.safety_factor),
                    );
                    let triggers_wrp_brim = warp_no_brim
                        .safety_factor
                        .min(warp_no_brim_nom.safety_factor)
                        < warp_req_sf - 1e-6;
                    if triggers_wrp_brim {
                        let wrp_brim_spec_ok = global_brim_type == "no_brim"
                            && obj_brim_type == "outer_only"
                            && obj_brim_w >= 5.0 - 1e-6
                            && obj_brim_gap <= 0.20 + 1e-6;
                        if obj_brim_type == "outer_only" && !wrp_brim_spec_ok {
                            if obj_brim_w < 5.0 - 1e-6 {
                                failures.push(format!(
                                    "WRP-04: 盘 {pid} 大底件 {oname:?} 外裙边宽度 brim_width={obj_brim_w} mm < 5.0 mm (S-P15-3 静态同源拦截)"
                                ));
                            }
                            if obj_brim_gap > 0.20 + 1e-6 {
                                failures.push(format!(
                                    "WRP-04: 盘 {pid} 大底件 {oname:?} 外裙边间隙 brim_object_gap={obj_brim_gap} mm > 0.20 mm (脱开伪裙边, R-P15-6 拦截)"
                                ));
                            }
                        }
                        if wrp_brim_spec_ok && warp_eff.safety_factor >= warp_req_sf - 1e-6 {
                            item_out.brim_req_name = Some(oname.clone());
                            item_out.brim_req_id = Some(oid_int);
                            item_out.brim_exempt_pid = Some(pid);
                        }
                    }
                    if warp_eff.safety_factor < warp_req_sf - 1e-6 {
                        failures.push(format!(
                            "WRP-04: 盘 {pid} 大底件 {oname:?} (L_diag={l_diag:.1} mm, r_c={r_corner:.1} mm, {slabel}, brim={obj_brim_type:?}) 翘边安全系数 SF_warp={:.2} < {warp_req_sf:.2} (需加 outer_only 外裙边 w>=5/gap<=0.20 或外周倒圆角/调低侧吹与温降)",
                            warp_eff.safety_factor
                        ));
                    }
                }
            }

            // --- Stage-2 DLM (DLM-01..02) ---
            if opts.enforce_delamination_safety
                && height_mm > 0.1
                && let Some(spec) = spec_opt.as_ref()
            {
                let dlm_topo = analyze_delamination_contour_core(verts_all, tris_all, 1.0);
                let (l_span_dlm, gamma_jump_dlm, step_nz_dlm) = match dlm_topo {
                    Ok(t) => (
                        t.max_straight_wall_span_mm,
                        t.max_section_area_jump_ratio.clamp(0.0, 0.95),
                        t.step_normal_z,
                    ),
                    Err(_) => (0.0, 0.0, 1.0),
                };
                let global_inf_pat = ps
                    .get("sparse_infill_pattern")
                    .map(value_to_trimmed_string)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "gyroid".to_string())
                    .to_ascii_lowercase();
                if let Some(p) = proc_snap
                    && let Some(pv) = p.get("sparse_infill_pattern")
                {
                    let proc_inf_pat = value_to_trimmed_string(pv).to_ascii_lowercase();
                    if !proc_inf_pat.is_empty() && proc_inf_pat != global_inf_pat {
                        failures.push(format!(
                            "DLM-01: process_settings_1.config sparse_infill_pattern={proc_inf_pat:?} 与 project_settings={global_inf_pat:?} 双载体分裂"
                        ));
                    }
                }
                let eff_inf_pat_dlm = om_opt
                    .and_then(|o| o.own_meta.get("sparse_infill_pattern"))
                    .map(|s| s.trim().to_ascii_lowercase())
                    .unwrap_or_else(|| global_inf_pat.clone());
                if l_span_dlm >= 60.0 || l_diag >= 120.0 {
                    if is_high_residual_infill(&eff_inf_pat_dlm) {
                        failures.push(format!(
                            "DLM-01: 盘 {pid} 大跨度件 {oname:?} (L_span={l_span_dlm:.1} mm, L_diag={l_diag:.1} mm) 使用高残余应力填充 sparse_infill_pattern={eff_inf_pat_dlm:?} (易引发热弹层裂与退火翘曲, 请切换为 gyroid/crosshatch/3dhoneycomb)"
                        ));
                    }
                    if let Some(om) = om_opt {
                        for part in &om.parts {
                            if let Some(pp) = part.meta.get("sparse_infill_pattern") {
                                let p_pat = pp.trim().to_ascii_lowercase();
                                if is_high_residual_infill(&p_pat) {
                                    failures.push(format!(
                                        "DLM-01: 盘 {pid} 大跨度件 {oname:?} part={} 走私高残余填充 sparse_infill_pattern={p_pat:?}",
                                        part.part_id
                                    ));
                                }
                            }
                        }
                    }
                    let mut lcr_keys_dlm = vec![build_item_idx_g];
                    if let Some(&mi) = oid_to_ms_idx.get(&oid_int)
                        && !lcr_keys_dlm.contains(&mi)
                    {
                        lcr_keys_dlm.push(mi);
                    }
                    for lk_d in lcr_keys_dlm {
                        if let Some(ranges) = ctx.layer_config_ranges.get(&lk_d) {
                            for rng in ranges {
                                if let Some(lp) = rng.options.get("sparse_infill_pattern") {
                                    let lp_l = lp.trim().to_ascii_lowercase();
                                    if is_high_residual_infill(&lp_l) {
                                        failures.push(format!(
                                            "DLM-01: 盘 {pid} 大跨度件 {oname:?} LCR [{}..{}] 走私高残余填充 sparse_infill_pattern={lp_l:?}",
                                            rng.min_z, rng.max_z
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }

                // DLM-02
                let aux_v_d = aux_fan_list
                    .get(slot_idx)
                    .and_then(|s| parse_float_str(s))
                    .unwrap_or(0.0)
                    .clamp(0.0, 100.0);
                let exh_v_d = exh_fan_list
                    .get(slot_idx)
                    .and_then(|s| parse_float_str(s))
                    .unwrap_or(100.0)
                    .clamp(0.0, 100.0);
                let bed_low_d = bed_type_raw.to_ascii_lowercase();
                let k_bc_d = if bed_low_d.contains("textured") {
                    "textured_plate_temp"
                } else if bed_low_d.contains("smooth")
                    || bed_low_d.contains("high")
                    || bed_low_d.contains("hot")
                {
                    "hot_plate_temp"
                } else {
                    "eng_plate_temp"
                };
                let t_bc_d = as_list_csv(ps.get(k_bc_d))
                    .get(slot_idx)
                    .and_then(|s| parse_float_str(s))
                    .filter(|&v| v > 0.0)
                    .unwrap_or(spec.t_bed_ref_c);
                let t_noz_d = if !noz_temp_list_ila.is_empty() {
                    let start = slot_idx * noz_temp_per_fil_ila;
                    let end = ((slot_idx + 1) * noz_temp_per_fil_ila).min(noz_temp_list_ila.len());
                    if start < end {
                        noz_temp_list_ila[start..end]
                            .iter()
                            .filter_map(|x| parse_float_str(x))
                            .filter(|&v| v > 0.0)
                            .reduce(f64::min)
                    } else {
                        None
                    }
                } else {
                    None
                };
                let fmin_d = fan_min_list_ila
                    .get(slot_idx)
                    .and_then(|s| parse_float_str(s));
                let fmax_d = fan_max_list.get(slot_idx).and_then(|s| parse_float_str(s));
                let tcool_d = fan_cool_lt_list
                    .get(slot_idx)
                    .and_then(|s| parse_float_str(s))
                    .filter(|&v| v > 0.0)
                    .unwrap_or(18.0);
                let tslow_d = slow_lt_list_ila
                    .get(slot_idx)
                    .and_then(|s| parse_float_str(s))
                    .filter(|&v| v > 0.0)
                    .unwrap_or(6.0);
                let no_cool_d = cf_first_list
                    .get(slot_idx)
                    .and_then(|s| parse_float_str(s))
                    .map(|v| (v.round() as i64).max(0) as usize);
                let ov_fan_d = ov_fan_list.get(slot_idx).and_then(|s| parse_float_str(s));
                let ov_thr_d = ov_thr_list.get(slot_idx).and_then(|s| parse_float_str(s));
                let en_ov_d = en_ov_fan_list
                    .get(slot_idx)
                    .map(|s| s.trim() == "1")
                    .unwrap_or(true);
                let brg_spd_d = as_list_csv(ps.get("bridge_speed"))
                    .iter()
                    .filter_map(|x| parse_float_str(x))
                    .filter(|&v| v > 0.0)
                    .reduce(f64::max)
                    .unwrap_or(10.0);
                let ow_spd_d = as_list_csv(ps.get("outer_wall_speed"))
                    .iter()
                    .filter_map(|x| parse_float_str(x))
                    .filter(|&v| v > 0.0)
                    .reduce(f64::max)
                    .unwrap_or(45.0);
                let ov24_spd_d = as_list_csv(ps.get("overhang_2_4_speed"))
                    .iter()
                    .filter_map(|x| parse_float_str(x))
                    .filter(|&v| v > 0.0)
                    .reduce(f64::max)
                    .unwrap_or(20.0);
                let scarf_len_d = as_list_csv(ps.get("filament_scarf_length"))
                    .get(slot_idx)
                    .and_then(|s| parse_float_str(s))
                    .filter(|&v| v > 0.0)
                    .unwrap_or(20.0);
                let r_corner_d = estimate_outer_corner_radius_mm(&bed_pts_xy);
                let eff_dlm_brim_w = if obj_brim_gap <= 0.20 + 1e-6 {
                    eff_outer_brim_w
                } else {
                    0.0
                };
                let dlm_req_sf = opts.min_dlm_safety_factor.unwrap_or(1.35);
                let ila_req_ratio = opts.min_ila_as_printed_ratio.unwrap_or(0.45);
                let inf_pat_str = if eff_inf_pat_dlm.is_empty() {
                    "gyroid"
                } else {
                    eff_inf_pat_dlm.as_str()
                };
                let mut dlm_params = InterlayerAdhesionWindowParams::default_for(eff_mat_key);
                dlm_params.nozzle_temp_c = t_noz_d;
                dlm_params.bed_temp_c = Some(t_bc_d);
                dlm_params.ambient = opts.ambient;
                dlm_params.exhaust_fan_pct = exh_v_d;
                dlm_params.active_chamber_heater = false;
                dlm_params.z_height_mm = height_mm.max(5.0);
                dlm_params.fan_min_pct = fmin_d;
                dlm_params.fan_max_pct = fmax_d;
                dlm_params.fan_cooling_layer_time_s = tcool_d;
                dlm_params.slow_down_layer_time_s = tslow_d;
                dlm_params.aux_fan_pct = aux_v_d;
                dlm_params.no_cooling_first_layers = no_cool_d;
                dlm_params.infill_pattern = inf_pat_str;
                dlm_params.infill_density = infill_frac.max(0.05);
                dlm_params.wall_loops = wall_loops_i;
                dlm_params.span_length_mm = l_span_dlm.max(0.5 * l_diag).max(10.0);
                dlm_params.footprint_diag_mm = Some(l_diag.max(10.0));
                dlm_params.corner_radius_mm = r_corner_d;
                dlm_params.gamma_area_jump = gamma_jump_dlm;
                dlm_params.step_normal_z = step_nz_dlm;
                dlm_params.bed_type = &bed_type_raw;
                dlm_params.brim_type = if eff_dlm_brim_w > 0.0 {
                    &obj_brim_type
                } else {
                    "no_brim"
                };
                dlm_params.brim_width_mm = eff_dlm_brim_w;
                dlm_params.brim_object_gap_mm = obj_brim_gap;
                dlm_params.overhang_fan_speed_pct = ov_fan_d;
                dlm_params.enable_overhang_bridge_fan = en_ov_d;
                dlm_params.overhang_fan_threshold_pct = ov_thr_d;
                dlm_params.overhang_speed_mm_s = ov24_spd_d;
                dlm_params.bridge_speed_mm_s = brg_spd_d;
                dlm_params.outer_wall_speed_mm_s = ow_spd_d;
                dlm_params.scarf_length_mm = scarf_len_d;
                dlm_params.min_dlm_sf = dlm_req_sf;
                dlm_params.min_ila_ratio = ila_req_ratio;
                dlm_params.anneal_credit = ANNEAL_CREDIT_HARD_LOCK;

                match solve_interlayer_adhesion_window(&dlm_params) {
                    Ok(dlm_rep) => {
                        item_out.min_dlm_sf = Some(
                            item_out
                                .min_dlm_sf
                                .map(|m| m.min(dlm_rep.sf_dlm))
                                .unwrap_or(dlm_rep.sf_dlm),
                        );
                        item_out.min_ila_ratio = Some(
                            item_out
                                .min_ila_ratio
                                .map(|m| m.min(dlm_rep.eta_ila_as_printed))
                                .unwrap_or(dlm_rep.eta_ila_as_printed),
                        );
                        if dlm_rep.sf_dlm < dlm_req_sf - 1e-6 {
                            let inv_hint = if let Some(ref gi) = dlm_rep.geometry_inverse {
                                let eq = gi
                                    .conflict_equation
                                    .as_deref()
                                    .unwrap_or(&gi.closed_form_equation);
                                format!(
                                    " | 几何反解[{}/{}/{}]: {eq}",
                                    gi.stage, gi.transition_kind, gi.pareto_status
                                )
                            } else {
                                String::new()
                            };
                            failures.push(format!(
                                "DLM-02: 盘 {pid} 对象 {oname:?} (L_span={l_span_dlm:.1} mm, gamma_A={gamma_jump_dlm:.2}, H={height_mm:.1} mm, {slabel}) 抗层裂安全系数 SF_DLM={:.2} < {dlm_req_sf:.2} (T_env(z)={:.1}°C, sigma_res={:.2} MPa, sigma_z_eff={:.2} MPa, anneal_credit=1.0){inv_hint}",
                                dlm_rep.sf_dlm,
                                dlm_rep.t_env_z_c,
                                dlm_rep.sigma_res_mpa,
                                dlm_rep.sigma_z_eff_mpa
                            ));
                        }
                        if opts.enforce_interlayer_adhesion_window
                            && dlm_rep.eta_ila_as_printed < ila_req_ratio - 1e-6
                        {
                            failures.push(format!(
                                "ILA-01: 盘 {pid} 对象 {oname:?} ({slabel}, H={height_mm:.1} mm) 出仓态层间焊合比 η_ILA={:.3} < {ila_req_ratio:.2} (anneal_credit=1.0 零赊账)",
                                dlm_rep.eta_ila_as_printed
                            ));
                        }
                        if !dlm_rep.all_crosstalk_passed {
                            for (ct_k, ct_res) in &dlm_rep.crosstalk_checks {
                                if ct_res.passed {
                                    continue;
                                }
                                if ct_k == "C6_sc_thin" {
                                    continue;
                                }
                                if ct_k == "C2_ohc" && !obj_has_overhang_ohc {
                                    continue;
                                }
                                failures.push(format!(
                                    "DLM-02: 盘 {pid} 对象 {oname:?} ({slabel}) 防串扰 {ct_k} 失败: {}",
                                    ct_res.detail
                                ));
                            }
                        }
                    }
                    Err(exc_dlm) => {
                        failures.push(format!(
                            "DLM-02: 盘 {pid} 对象 {oname:?} 热弹层裂物理参数非法: {exc_dlm}"
                        ));
                    }
                }
            }

            // --- P11 TIP: Tipping stability ---
            let tip_physically_applicable =
                (height_mm >= 15.0 && slenderness >= 1.5) || (height_mm >= 15.0 && cg_margin > 2.0);
            if opts.enforce_tipping_stability
                && tip_physically_applicable
                && bed_area > 0.1
                && signed_vol > 0.0
            {
                let tip_req_sf = opts.min_tipping_sf.unwrap_or(1.35);
                let max_slend = opts.max_unbrimmed_slenderness_h_over_d.unwrap_or(4.5);
                if let (Ok(tip_no_brim), Ok(tip_eff)) = (
                    solve_tipping_stability_margin(
                        height_mm,
                        bed_area,
                        eff_mat_key,
                        &bed_type_raw,
                        Some(bed_min_w.max(0.5)),
                        Some(signed_vol),
                        Some(cg_z_rel),
                        cg_margin.max(0.0),
                        0.40,
                        60.0,
                        5000.0,
                        0.4,
                        "corexy",
                        "no_brim",
                        0.0,
                        0.10,
                        tip_req_sf,
                    ),
                    solve_tipping_stability_margin(
                        height_mm,
                        bed_area,
                        eff_mat_key,
                        &bed_type_raw,
                        Some(bed_min_w.max(0.5)),
                        Some(signed_vol),
                        Some(cg_z_rel),
                        cg_margin.max(0.0),
                        0.40,
                        60.0,
                        5000.0,
                        0.4,
                        "corexy",
                        &obj_brim_type,
                        eff_outer_brim_w,
                        obj_brim_gap,
                        tip_req_sf,
                    ),
                ) {
                    item_out.min_tip_sf = Some(
                        item_out
                            .min_tip_sf
                            .map(|m| m.min(tip_eff.safety_factor))
                            .unwrap_or(tip_eff.safety_factor),
                    );
                    let triggers_tip = (height_mm >= 40.0 && slenderness >= max_slend - 1e-6)
                        || tip_no_brim.safety_factor < tip_req_sf - 1e-6;
                    if triggers_tip {
                        if obj_brim_type == "no_brim" {
                            failures.push(format!(
                                "TIP-01: 盘 {pid} 高瘦件 {oname:?} (H={height_mm:.1} mm, H/D_eq={slenderness:.2}, SF_tip_no_brim={:.2}) 缺少对象级外裙边 (必须设置 outer_only, w>=5 mm, gap<=0.20 mm)",
                                tip_no_brim.safety_factor
                            ));
                        } else if obj_brim_type != "outer_only" {
                            failures.push(format!(
                                "TIP-04: 盘 {pid} 高瘦件 {oname:?} brim_type={obj_brim_type:?} 非法 (高瘦件仅允许对象级 'outer_only', 禁止 inner_only/outer_and_inner/auto_brim)"
                            ));
                        } else {
                            let mut brim_ok_here = global_brim_type == "no_brim";
                            if obj_brim_w < 5.0 - 1e-6 {
                                brim_ok_here = false;
                                failures.push(format!(
                                    "TIP-02: 盘 {pid} 高瘦件 {oname:?} 外裙边宽度 brim_width={obj_brim_w} mm < 5.0 mm"
                                ));
                            }
                            if obj_brim_gap > 0.20 + 1e-6 {
                                brim_ok_here = false;
                                failures.push(format!(
                                    "TIP-03: 盘 {pid} 高瘦件 {oname:?} 外裙边间隙 brim_object_gap={obj_brim_gap} mm > 0.20 mm (脱开伪裙边无锚固力)"
                                ));
                            }
                            if tip_eff.safety_factor < tip_req_sf - 1e-6 {
                                brim_ok_here = false;
                                failures.push(format!(
                                    "TIP-01: 盘 {pid} 高瘦件 {oname:?} 倾覆安全系数 SF_tip={:.2} < {tip_req_sf:.2} (建议外裙边 >= {} mm, gap <= 0.15 mm)",
                                    tip_eff.safety_factor, tip_eff.recommended_brim_width_mm
                                ));
                            }
                            if brim_ok_here {
                                item_out.brim_req_name = Some(oname.clone());
                                item_out.brim_req_id = Some(oid_int);
                                item_out.brim_exempt_pid = Some(pid);
                            }
                        }
                    }
                }
            }

            // --- P16 V4 (SPD-05a): tall-part object acceleration ---
            if opts.enforce_safe_speed_bounds
                && height_mm >= 35.0
                && slenderness >= 3.5
                && bed_area > 0.1
                && signed_vol > 0.0
            {
                let mut sp = SafeSpeedParams::defaults_for(eff_mat_key);
                sp.bed_type = &bed_type_raw;
                sp.nozzle_diameter_mm = nozzle_d_spd;
                sp.layer_height_mm = global_lh_spd.clamp(0.06, (nozzle_d_spd * 0.75).max(0.30));
                sp.part_height_mm = Some(height_mm);
                sp.bed_contact_area_mm2 = Some(bed_area);
                sp.bed_min_width_mm = Some(bed_min_w.max(0.5));
                sp.part_volume_mm3 = Some(signed_vol);
                sp.centroid_z_mm = Some(cg_z_rel);
                sp.centroid_overhang_margin_mm = cg_margin.max(0.0);
                sp.brim_type = &obj_brim_type;
                sp.brim_width_mm = eff_outer_brim_w;
                sp.brim_object_gap_mm = obj_brim_gap;
                sp.min_tipping_sf = opts.min_tipping_sf.unwrap_or(1.50);
                sp.ambient = opts.ambient;
                if let Ok(spd_tip) = solve_safe_speed_budget(&sp) {
                    let tip_def_lim = spd_tip.default_accel_mm_s2 * 1.05 + 50.0;
                    let tip_iw_lim = spd_tip.inner_wall_accel_mm_s2 * 1.05 + 50.0;
                    let max_exp_str = |raw: &str, base_da: f64| -> Option<f64> {
                        as_list_str_csv(raw)
                            .iter()
                            .filter_map(|x| expand_accel_value(x, base_da))
                            .reduce(f64::max)
                    };
                    let max_exp_val = |raw: Option<&Value>, base_da: f64| -> Option<f64> {
                        as_list_csv(raw)
                            .iter()
                            .filter_map(|x| expand_accel_value(x, base_da))
                            .reduce(f64::max)
                    };
                    let obj_da = om_opt
                        .and_then(|o| o.own_meta.get("default_acceleration"))
                        .and_then(|s| max_exp_str(s, global_def_acc))
                        .unwrap_or(global_def_acc);
                    if obj_da > tip_def_lim {
                        failures.push(format!(
                            "SPD-05: 盘 {pid} 高瘦件 {oname:?} (H={height_mm:.1} mm, H/D_eq={slenderness:.2}) 生效默认加速度 {obj_da:.0} mm/s² > 倾覆/摆振安全上限 {:.0} mm/s² (请在对象级 <object> 挂 default_acceleration & inner_wall_acceleration <= {:.0})",
                            spd_tip.default_accel_mm_s2, spd_tip.default_accel_mm_s2
                        ));
                    }
                    for (ak_nm, lim_v, lbl_v) in [
                        (
                            "inner_wall_acceleration",
                            tip_iw_lim,
                            format!("内墙加速度上限 {:.0}", spd_tip.inner_wall_accel_mm_s2),
                        ),
                        (
                            "sparse_infill_acceleration",
                            tip_def_lim,
                            format!("稀疏填充加速度上限 {:.0}", spd_tip.default_accel_mm_s2),
                        ),
                    ] {
                        let (av, src_lbl) =
                            if let Some(s) = om_opt.and_then(|o| o.own_meta.get(ak_nm)) {
                                (max_exp_str(s, obj_da), "<object>")
                            } else if ps.contains_key(ak_nm) {
                                (max_exp_val(ps.get(ak_nm), obj_da), "继承全局")
                            } else {
                                (None, "")
                            };
                        if let Some(v) = av
                            && v > lim_v
                        {
                            failures.push(format!(
                                "SPD-05: 盘 {pid} 高瘦件 {oname:?} {src_lbl} {ak_nm}={v:.0} mm/s² > {lbl_v} mm/s²"
                            ));
                        }
                    }
                    if let Some(om) = om_opt {
                        for part in &om.parts {
                            let part_da = part
                                .meta
                                .get("default_acceleration")
                                .and_then(|s| max_exp_str(s, obj_da))
                                .unwrap_or(obj_da);
                            if part.meta.contains_key("default_acceleration")
                                && part_da > tip_def_lim
                            {
                                failures.push(format!(
                                    "SPD-05: 盘 {pid} 高瘦件 {oname:?} part={} default_acceleration={part_da:.0} mm/s² > {:.0} mm/s²",
                                    part.part_id, spd_tip.default_accel_mm_s2
                                ));
                            }
                            for (ak_nm, lim_v, lbl_v) in [
                                (
                                    "inner_wall_acceleration",
                                    tip_iw_lim,
                                    format!("内墙加速度上限 {:.0}", spd_tip.inner_wall_accel_mm_s2),
                                ),
                                (
                                    "sparse_infill_acceleration",
                                    tip_def_lim,
                                    format!(
                                        "稀疏填充加速度上限 {:.0}",
                                        spd_tip.default_accel_mm_s2
                                    ),
                                ),
                            ] {
                                if let Some(s) = part.meta.get(ak_nm)
                                    && let Some(av) = max_exp_str(s, part_da)
                                    && av > lim_v
                                {
                                    failures.push(format!(
                                        "SPD-05: 盘 {pid} 高瘦件 {oname:?} part={} {ak_nm}={av:.0} mm/s² > {lbl_v} mm/s²",
                                        part.part_id
                                    ));
                                }
                            }
                        }
                    }
                    let mut lcr_keys_obj = vec![build_item_idx_g];
                    if let Some(&mi) = oid_to_ms_idx.get(&oid_int)
                        && !lcr_keys_obj.contains(&mi)
                    {
                        lcr_keys_obj.push(mi);
                    }
                    for lk_t in lcr_keys_obj {
                        if let Some(ranges) = ctx.layer_config_ranges.get(&lk_t) {
                            for rng in ranges {
                                let lcr_da = rng
                                    .options
                                    .get("default_acceleration")
                                    .and_then(|s| max_exp_str(s, obj_da))
                                    .unwrap_or(obj_da);
                                if rng.options.contains_key("default_acceleration")
                                    && lcr_da > tip_def_lim
                                {
                                    failures.push(format!(
                                        "SPD-05: 盘 {pid} 高瘦件 {oname:?} layer_config_ranges [{}..{}] default_acceleration={lcr_da:.0} mm/s² > {:.0} mm/s²",
                                        rng.min_z, rng.max_z, spd_tip.default_accel_mm_s2
                                    ));
                                }
                                for (ak_nm, lim_v, lbl_v) in [
                                    (
                                        "inner_wall_acceleration",
                                        tip_iw_lim,
                                        format!(
                                            "内墙加速度上限 {:.0}",
                                            spd_tip.inner_wall_accel_mm_s2
                                        ),
                                    ),
                                    (
                                        "sparse_infill_acceleration",
                                        tip_def_lim,
                                        format!(
                                            "稀疏填充加速度上限 {:.0}",
                                            spd_tip.default_accel_mm_s2
                                        ),
                                    ),
                                ] {
                                    if let Some(s) = rng.options.get(ak_nm)
                                        && let Some(av) = max_exp_str(s, lcr_da)
                                        && av > lim_v
                                    {
                                        failures.push(format!(
                                            "SPD-05: 盘 {pid} 高瘦件 {oname:?} layer_config_ranges [{}..{}] {ak_nm}={av:.0} mm/s² > {lbl_v} mm/s²",
                                            rng.min_z, rng.max_z
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // --- P13 LAY: bounds, exclude_area, 2D plate collision ---
            if opts.enforce_plate_layout_safety {
                let (cx_p, cy_p) = opts
                    .plate_centers
                    .get(&(pid as i32))
                    .copied()
                    .unwrap_or((0.5 * opts.bed_width_mm, 0.5 * opts.bed_depth_mm));
                let ox = cx_p - 0.5 * opts.bed_width_mm;
                let oy = cy_p - 0.5 * opts.bed_depth_mm;
                let local_verts: Vec<[f64; 3]> = verts_all
                    .iter()
                    .map(|v| [v[0] - ox, v[1] - oy, v[2]])
                    .collect();
                let (bed_local_verts, bed_local_tris) =
                    extract_bed_subset(&local_verts, tris_all, 0.35);

                let (mut vx0, mut vx1, mut vy0, mut vy1) = (
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                );
                for v in &local_verts {
                    vx0 = vx0.min(v[0]);
                    vx1 = vx1.max(v[0]);
                    vy0 = vy0.min(v[1]);
                    vy1 = vy1.max(v[1]);
                }
                let (mut bx0, mut bx1, mut by0, mut by1) = (
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                );
                for v in &bed_local_verts {
                    bx0 = bx0.min(v[0]);
                    bx1 = bx1.max(v[0]);
                    by0 = by0.min(v[1]);
                    by1 = by1.max(v[1]);
                }
                bx0 -= eff_outer_brim_w;
                bx1 += eff_outer_brim_w;
                by0 -= eff_outer_brim_w;
                by1 += eff_outer_brim_w;

                if vx0 < pa_x0 - 0.5
                    || vx1 > pa_x1 + 0.5
                    || vy0 < pa_y0 - 0.5
                    || vy1 > pa_y1 + 0.5
                    || bx0 < pa_x0 - 0.5
                    || bx1 > pa_x1 + 0.5
                    || by0 < pa_y0 - 0.5
                    || by1 > pa_y1 + 0.5
                {
                    failures.push(format!(
                        "LAY-03: 盘 {pid} 对象 {oname:?} (含外裙边 {eff_outer_brim_w} mm) 局部包络 X=[{:.1},{:.1}] Y=[{:.1},{:.1}] 越出 printable_area [{pa_x0},{pa_x1}]×[{pa_y0},{pa_y1}]",
                        vx0.min(bx0),
                        vx1.max(bx1),
                        vy0.min(by0),
                        vy1.max(by1)
                    ));
                }

                if !exclude_polys.is_empty() {
                    let bed_xy: Vec<[f64; 2]> =
                        bed_local_verts.iter().map(|v| [v[0], v[1]]).collect();
                    let (_, bed_segs) = unique_edges_in_aabb(
                        &bed_xy,
                        &bed_local_tris,
                        pa_x0 - 10.0,
                        pa_x1 + 10.0,
                        pa_y0 - 10.0,
                        pa_y1 + 10.0,
                    );
                    for poly in &exclude_polys {
                        let pn = poly.len();
                        let poly_segs: Vec<([f64; 2], [f64; 2])> =
                            (0..pn).map(|k| (poly[k], poly[(k + 1) % pn])).collect();
                        let d_exc = if any_point_in_triangles_2d(poly, &bed_xy, &bed_local_tris)
                            || segments_intersect_2d(&bed_segs, &poly_segs)
                        {
                            -1.0
                        } else {
                            min_dist_points_to_polygon(&bed_xy, poly)
                                .min(min_dist_points_to_segments_2d(poly, &bed_segs))
                        };
                        if d_exc <= eff_outer_brim_w + 1e-6 {
                            failures.push(format!(
                                "LAY-03: 盘 {pid} 对象 {oname:?} (含外裙边 {eff_outer_brim_w} mm) 侵入或贴边机台 bed_exclude_area 禁区 (d={d_exc:.2} mm <= {eff_outer_brim_w} mm)"
                            ));
                            break;
                        }
                    }
                }

                item_out.plate_item = Some((
                    pid,
                    PlateItemGeom {
                        name: oname,
                        verts: local_verts,
                        tris: tris_all.to_vec(),
                        bed_verts: bed_local_verts,
                        bed_tris: bed_local_tris,
                        brim_w: eff_outer_brim_w,
                        aabb: (vx0, vx1, vy0, vy1),
                    },
                ));
            }
            item_out.audited_oid = Some(oid_int);
            item_out
        })
        .collect();

        for item_out in per_build_outcomes {
            failures.extend(item_out.failures);
            if let Some(aoid) = item_out.audited_oid {
                six_audited_oids.insert(aoid);
            }
            if let Some(nm) = item_out.brim_req_name {
                brim_required_names.insert(nm);
            }
            if let Some(id) = item_out.brim_req_id {
                brim_required_ids.insert(id);
            }
            if let Some(pid) = item_out.brim_exempt_pid {
                brim_exempt_plates.insert(pid);
            }
            if let Some(v) = item_out.min_warp_sf {
                min_warp_sf_obs = Some(min_warp_sf_obs.map(|m| m.min(v)).unwrap_or(v));
            }
            if let Some(v) = item_out.min_tip_sf {
                min_tip_sf_obs = Some(min_tip_sf_obs.map(|m| m.min(v)).unwrap_or(v));
            }
            if let Some(v) = item_out.min_dlm_sf {
                min_dlm_sf_obs = Some(min_dlm_sf_obs.map(|m| m.min(v)).unwrap_or(v));
            }
            if let Some(v) = item_out.min_ila_ratio {
                min_ila_ratio_obs = Some(min_ila_ratio_obs.map(|m| m.min(v)).unwrap_or(v));
            }
            if let Some((pid, pi)) = item_out.plate_item {
                plate_items.entry(pid).or_default().push(pi);
            }
        }

        if opts.enforce_plate_layout_safety {
            let mut candidate_pairs: Vec<(i64, usize, usize)> = Vec::new();
            for (&pid, items) in &plate_items {
                let m = items.len();
                for i in 0..m {
                    let ia = &items[i];
                    let (ax0, ax1, ay0, ay1) = ia.aabb;
                    for (j, ib) in items.iter().enumerate().skip(i + 1) {
                        let (bx0, bx1, by0, by1) = ib.aabb;
                        let brim_sum = ia.brim_w + ib.brim_w;
                        let broad_gap = (ax0 - bx1).max(bx0 - ax1).max(ay0 - by1).max(by0 - ay1);
                        if broad_gap < brim_sum + 2.0 {
                            candidate_pairs.push((pid, i, j));
                        }
                    }
                }
            }
            let pair_failures: Vec<Option<String>> = candidate_pairs
                .into_par_iter()
                .map(|(pid, i, j)| {
                    let items = &plate_items[&pid];
                    let ia = &items[i];
                    let ib = &items[j];
                    let brim_sum = ia.brim_w + ib.brim_w;
                    let d_all = exact_2d_mesh_clearance_mm(
                        &ia.verts,
                        &ia.tris,
                        &ib.verts,
                        &ib.tris,
                        brim_sum + 2.5,
                    );
                    if d_all < 1.5 - 1e-6 {
                        return Some(format!(
                            "LAY-01: 盘 {pid} 对象 {:?} 与 {:?} 实体 2D 净距 {d_all:.2} mm < 1.50 mm (同盘实体碰撞/过密)",
                            ia.name, ib.name
                        ));
                    }
                    if brim_sum > 0.0 {
                        let d_bed = exact_2d_mesh_clearance_mm(
                            &ia.bed_verts,
                            &ia.bed_tris,
                            &ib.bed_verts,
                            &ib.bed_tris,
                            brim_sum + 2.5,
                        );
                        if d_bed - brim_sum < 1.0 - 1e-6 {
                            return Some(format!(
                                "LAY-02: 盘 {pid} 对象 {:?} (brim {} mm) 与 {:?} (brim {} mm) 底面净距 {d_bed:.2} mm - 裙边和 {brim_sum} mm = {:.2} mm < 1.00 mm (外裙边互撞粘连)",
                                ia.name, ia.brim_w, ib.name, ib.brim_w, d_bed - brim_sum
                            ));
                        }
                    }
                    None
                })
                .collect();
            failures.extend(pair_failures.into_iter().flatten());
        }
    }

    SixPillarsStaticReport {
        failures,
        warnings,
        brim_required_object_names: brim_required_names,
        brim_required_object_ids: brim_required_ids,
        brim_exempt_plate_ids: brim_exempt_plates,
        thread_bands: declared_thread_bands,
        min_warping_sf: min_warp_sf_obs,
        min_tipping_sf: min_tip_sf_obs,
        max_extruders_per_plate: max_ext_per_plate,
        provenance_present: prov_present,
        provenance_sha_valid: prov_sha_ok,
        fasteners_sealed: prov_sha_ok
            && ctx.member_names.contains(FASTENERS_CONFIG_ZIP_PATH)
            && ctx.fasteners_raw.is_some()
            && ctx
                .provenance
                .as_ref()
                .and_then(|v| v.get("config_sha256"))
                .and_then(|m| m.get(FASTENERS_CONFIG_ZIP_PATH))
                .is_some(),
        min_dlm_sf: min_dlm_sf_obs,
        min_ila_ratio: min_ila_ratio_obs,
        top_surface_pattern_passed: tsp_passed,
        audited_object_ids: six_audited_oids,
    }
}
