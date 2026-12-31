//! Pure-Rust Stage-2 G-code trajectory geometry kernel + policy evaluator (zero `unsafe`, zero PyO3).
//!
//! 1-to-1 faithful port of `solidware/packages/hardware-kit-rs/src/gcode_geom.rs`
//! and `solidware/packages/hardware-kit/src/hardware_kit/slicing/gcode_geometry.py`.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;

use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

use crate::geometry::geom_common::analyze_closed_polygon_corners;
use crate::rules::profiles::SeamForbiddenZone;

#[inline]
fn point_in_polygon_2d(px: f64, py: f64, poly: &[(f64, f64)]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        let intersects =
            ((yi > py) != (yj > py)) && (px < (xj - xi) * (py - yi) / ((yj - yi) + 1e-18) + xi);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

struct OwLoopHoleCandidate {
    pts: Vec<(f64, f64)>,
    bbox: (f64, f64, f64, f64),
    area_abs: f64,
    perimeter: f64,
    r_eq: f64,
    cx: f64,
    cy: f64,
    speed_mm_s: f64,
    z_mm: f64,
    layer_h_mm: f64,
}

#[inline]
fn round_ties_even(v: f64) -> f64 {
    v.round_ties_even()
}

#[inline]
fn round_ndigits(v: f64, scale: f64) -> f64 {
    (v * scale).round_ties_even() / scale
}

#[inline]
fn pack_cell(ix: i32, iy: i32) -> i64 {
    ((ix as i64) << 32) | ((iy as u32) as i64)
}

#[inline]
fn parse_f64_trim(s: &str) -> Option<f64> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    match fast_float2::parse::<f64, _>(trimmed) {
        Ok(v) if v.is_finite() => Some(v),
        _ => None,
    }
}

#[inline]
fn point_to_seg_dist_sq(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    let dx = bx - ax;
    let dy = by - ay;
    let l2 = dx * dx + dy * dy;
    if l2 <= 1e-12 {
        return (px - ax) * (px - ax) + (py - ay) * (py - ay);
    }
    let t = (((px - ax) * dx + (py - ay) * dy) / l2).clamp(0.0, 1.0);
    let qx = ax + t * dx;
    let qy = ay + t * dy;
    (px - qx) * (px - qx) + (py - qy) * (py - qy)
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn segments_strictly_cross(
    ax: f64,
    ay: f64,
    bx: f64,
    by: f64,
    cx: f64,
    cy: f64,
    dx: f64,
    dy: f64,
    endpoint_clear_sq: f64,
) -> bool {
    let o1 = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
    let o2 = (bx - ax) * (dy - ay) - (by - ay) * (dx - ax);
    if o1 * o2 >= -1e-9 {
        return false;
    }
    let o3 = (dx - cx) * (ay - cy) - (dy - cy) * (ax - cx);
    let o4 = (dx - cx) * (by - cy) - (dy - cy) * (bx - cx);
    if o3 * o4 >= -1e-9 {
        return false;
    }
    if point_to_seg_dist_sq(ax, ay, cx, cy, dx, dy) <= endpoint_clear_sq {
        return false;
    }
    if point_to_seg_dist_sq(bx, by, cx, cy, dx, dy) <= endpoint_clear_sq {
        return false;
    }
    true
}

fn discretize_move_2d(
    g_byte: u8,
    from_xy: [f64; 2],
    to_xy: [f64; 2],
    offset_ij: [f64; 2],
    step_mm: f64,
    out: &mut Vec<(f64, f64)>,
) {
    let (x0, y0) = (from_xy[0], from_xy[1]);
    let (x1, y1) = (to_xy[0], to_xy[1]);
    let (iv, jv) = (offset_ij[0], offset_ij[1]);
    out.clear();
    let step = step_mm.max(0.05);
    if g_byte == b'0' || g_byte == b'1' {
        let ds = (x1 - x0).hypot(y1 - y0);
        if ds <= 1e-9 {
            out.push((x0, y0));
            return;
        }
        let n_seg = ((ds / step).ceil() as usize).max(1);
        let inv_n = 1.0 / (n_seg as f64);
        let dx = x1 - x0;
        let dy = y1 - y0;
        for k in 0..=n_seg {
            let f = (k as f64) * inv_n;
            out.push((x0 + dx * f, y0 + dy * f));
        }
        return;
    }
    let tau = 2.0 * PI;
    let cx = x0 + iv;
    let cy = y0 + jv;
    let rad = iv.hypot(jv);
    let a0 = (y0 - cy).atan2(x0 - cx);
    let a1 = (y1 - cy).atan2(x1 - cx);
    let mut da = if g_byte == b'2' { a0 - a1 } else { a1 - a0 }.rem_euclid(tau);
    if da < 1e-9 {
        da = if (x1 - x0).hypot(y1 - y0) < 1e-4 {
            tau
        } else {
            0.0
        };
    }
    let ds = rad * da;
    if ds <= 1e-9 {
        out.push((x0, y0));
        return;
    }
    let n_seg = ((ds / step).ceil() as usize).max(2);
    let inv_n = 1.0 / (n_seg as f64);
    let sgn = if g_byte == b'2' { -1.0 } else { 1.0 };
    for k in 0..=n_seg {
        if k == 0 {
            out.push((x0, y0));
        } else if k == n_seg {
            out.push((x1, y1));
        } else {
            let ang = a0 + sgn * da * ((k as f64) * inv_n);
            out.push((cx + rad * ang.cos(), cy + rad * ang.sin()));
        }
    }
}

fn dilate_cells(cells: &FxHashSet<i64>, disk: &[(i32, i32)]) -> FxHashSet<i64> {
    let mut expanded: FxHashSet<i64> = FxHashSet::default();
    expanded.reserve(cells.len().saturating_mul(3));
    for &packed in cells.iter() {
        let ix = (packed >> 32) as i32;
        let iy = (packed as u32) as i32;
        for &(dx, dy) in disk.iter() {
            expanded.insert(pack_cell(ix + dx, iy + dy));
        }
    }
    expanded
}

#[inline]
fn is_mid_air_checked_feat(low: &str) -> bool {
    matches!(
        low,
        "outer wall" | "inner wall" | "bottom surface" | "bottom shell"
    )
}

#[inline]
fn is_non_supporting_feat(low: &str) -> bool {
    matches!(low, "skirt" | "prime tower" | "wipe tower" | "custom")
}

struct OuterSeg {
    ax: f64,
    ay: f64,
    bx: f64,
    by: f64,
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
}

struct SpatialSegIndex {
    segs: Vec<OuterSeg>,
    grid: FxHashMap<i64, Vec<u32>>,
    inv_cell: f64,
}

impl SpatialSegIndex {
    fn new(cell_size: f64) -> Self {
        Self {
            segs: Vec::with_capacity(512),
            grid: FxHashMap::default(),
            inv_cell: 1.0 / cell_size,
        }
    }

    fn clear(&mut self) {
        self.segs.clear();
        self.grid.clear();
    }

    #[inline]
    fn push(&mut self, ax: f64, ay: f64, bx: f64, by: f64) {
        let min_x = ax.min(bx);
        let max_x = ax.max(bx);
        let min_y = ay.min(by);
        let max_y = ay.max(by);
        let idx = self.segs.len() as u32;
        self.segs.push(OuterSeg {
            ax,
            ay,
            bx,
            by,
            min_x,
            max_x,
            min_y,
            max_y,
        });
        let gx0 = (min_x * self.inv_cell).floor() as i32;
        let gx1 = (max_x * self.inv_cell).floor() as i32;
        let gy0 = (min_y * self.inv_cell).floor() as i32;
        let gy1 = (max_y * self.inv_cell).floor() as i32;
        for gx in gx0..=gx1 {
            for gy in gy0..=gy1 {
                self.grid.entry(pack_cell(gx, gy)).or_default().push(idx);
            }
        }
    }

    #[inline]
    fn any_strictly_crosses(&self, ax: f64, ay: f64, bx: f64, by: f64, ep_sq: f64) -> bool {
        if self.segs.is_empty() {
            return false;
        }
        let t_min_x = ax.min(bx);
        let t_max_x = ax.max(bx);
        let t_min_y = ay.min(by);
        let t_max_y = ay.max(by);

        if self.segs.len() <= 64 {
            for s in &self.segs {
                if t_max_x < s.min_x || s.max_x < t_min_x || t_max_y < s.min_y || s.max_y < t_min_y
                {
                    continue;
                }
                if segments_strictly_cross(ax, ay, bx, by, s.ax, s.ay, s.bx, s.by, ep_sq) {
                    return true;
                }
            }
            return false;
        }

        let gx0 = (t_min_x * self.inv_cell).floor() as i32;
        let gx1 = (t_max_x * self.inv_cell).floor() as i32;
        let gy0 = (t_min_y * self.inv_cell).floor() as i32;
        let gy1 = (t_max_y * self.inv_cell).floor() as i32;

        let n_cells = ((gx1 - gx0 + 1) as i64) * ((gy1 - gy0 + 1) as i64);
        if n_cells > (self.segs.len() as i64) {
            for s in &self.segs {
                if t_max_x < s.min_x || s.max_x < t_min_x || t_max_y < s.min_y || s.max_y < t_min_y
                {
                    continue;
                }
                if segments_strictly_cross(ax, ay, bx, by, s.ax, s.ay, s.bx, s.by, ep_sq) {
                    return true;
                }
            }
            return false;
        }

        for gx in gx0..=gx1 {
            for gy in gy0..=gy1 {
                if let Some(bucket) = self.grid.get(&pack_cell(gx, gy)) {
                    for &sid in bucket {
                        let s = &self.segs[sid as usize];
                        if t_max_x < s.min_x
                            || s.max_x < t_min_x
                            || t_max_y < s.min_y
                            || s.max_y < t_min_y
                        {
                            continue;
                        }
                        if segments_strictly_cross(ax, ay, bx, by, s.ax, s.ay, s.bx, s.by, ep_sq) {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    /// Detect near-parallel nozzle drag scrapes along an already-printed bead
    /// (distance <= `dist_tol_mm` with longitudinal overlap >= `min_overlap_mm`).
    #[inline]
    fn any_near_parallel_scrape(
        &self,
        ax: f64,
        ay: f64,
        bx: f64,
        by: f64,
        dist_tol_mm: f64,
        min_overlap_mm: f64,
    ) -> bool {
        if self.segs.is_empty() {
            return false;
        }
        let vx = bx - ax;
        let vy = by - ay;
        let len_t = vx.hypot(vy);
        if len_t < min_overlap_mm {
            return false;
        }
        let ux = vx / len_t;
        let uy = vy / len_t;
        let tol_sq = dist_tol_mm * dist_tol_mm;
        let t_min_x = ax.min(bx) - dist_tol_mm;
        let t_max_x = ax.max(bx) + dist_tol_mm;
        let t_min_y = ay.min(by) - dist_tol_mm;
        let t_max_y = ay.max(by) + dist_tol_mm;
        for s in &self.segs {
            if t_max_x < s.min_x || s.max_x < t_min_x || t_max_y < s.min_y || s.max_y < t_min_y {
                continue;
            }
            let sx = s.bx - s.ax;
            let sy = s.by - s.ay;
            let len_s = sx.hypot(sy);
            if len_s < min_overlap_mm {
                continue;
            }
            let dot_abs = ((sx * ux + sy * uy) / len_s).abs();
            if dot_abs < 0.965 {
                continue;
            }
            let p0 = (s.ax - ax) * ux + (s.ay - ay) * uy;
            let p1 = (s.bx - ax) * ux + (s.by - ay) * uy;
            let lo = p0.min(p1).max(0.0);
            let hi = p0.max(p1).min(len_t);
            if hi - lo < min_overlap_mm {
                continue;
            }
            let mx = ax + ux * (0.5 * (lo + hi));
            let my = ay + uy * (0.5 * (lo + hi));
            if point_to_seg_dist_sq(mx, my, s.ax, s.ay, s.bx, s.by) <= tol_sq {
                return true;
            }
        }
        false
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeamPoint {
    pub layer: usize,
    pub z_mm: f64,
    pub x_mm: f64,
    pub y_mm: f64,
    pub object_id: String,
    pub forbidden_zone: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MidAirSegment {
    pub layer: usize,
    pub z_mm: f64,
    pub x0_mm: f64,
    pub y0_mm: f64,
    pub x1_mm: f64,
    pub y1_mm: f64,
    pub length_mm: f64,
    pub extrusion_mm: f64,
    pub feature: String,
    pub object_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GcodeGeometryAuditPolicy {
    pub seam_forbidden_zones: Vec<SeamForbiddenZone>,
    pub max_seam_violations: usize,
    pub min_layer_time_s: Option<f64>,
    pub max_short_layers: usize,
    pub min_layer_extrusion_for_time_mm: f64,
    pub thin_tip_regular_extrusion_mm: f64,
    pub min_consecutive_thin_tip_layers: usize,
    pub forbid_mid_air_extrusion: bool,
    pub max_mid_air_extrusion_mm: f64,
    pub mid_air_grid_res_mm: f64,
    pub mid_air_support_margin_mm: f64,
    pub mid_air_min_segment_mm: f64,
    pub max_unhopped_outer_wall_crossings: Option<usize>,
    pub max_unhopped_solid_surface_scrapes: Option<usize>,
    pub z_hop_safe_mm: f64,
    pub min_travel_length_mm: f64,
    pub outer_endpoint_clearance_mm: f64,
    pub min_scarf_active_outer_loop_pct: Option<f64>,
    pub scarf_min_loop_length_mm: f64,
    pub scarf_min_z_ramp_steps: usize,
    pub scarf_angle_threshold_deg: f64,
    pub corner_tuck_radius_mm: f64,
    pub use_corner_aware_scarf_denominator: bool,
    pub forbid_entire_loop_misuse: bool,
    pub entire_loop_object_ids: Option<Vec<String>>,
    pub max_scarf_slope_angle_deg: Option<f64>,
    pub min_scarf_actual_length_ratio: Option<f64>,
    pub expected_scarf_length_mm: Option<f64>,
    pub scarf_slope_min_perimeter_mm: f64,
}

impl Default for GcodeGeometryAuditPolicy {
    fn default() -> Self {
        Self {
            seam_forbidden_zones: Vec::new(),
            max_seam_violations: 0,
            min_layer_time_s: None,
            max_short_layers: 0,
            min_layer_extrusion_for_time_mm: 0.25,
            thin_tip_regular_extrusion_mm: 1.0,
            min_consecutive_thin_tip_layers: 3,
            forbid_mid_air_extrusion: false,
            max_mid_air_extrusion_mm: 1.0,
            mid_air_grid_res_mm: 0.50,
            mid_air_support_margin_mm: 1.00,
            mid_air_min_segment_mm: 0.50,
            max_unhopped_outer_wall_crossings: None,
            max_unhopped_solid_surface_scrapes: None,
            z_hop_safe_mm: 0.15,
            min_travel_length_mm: 2.0,
            outer_endpoint_clearance_mm: 0.35,
            min_scarf_active_outer_loop_pct: None,
            scarf_min_loop_length_mm: 10.0,
            scarf_min_z_ramp_steps: 5,
            scarf_angle_threshold_deg: 120.0,
            corner_tuck_radius_mm: 1.5,
            use_corner_aware_scarf_denominator: false,
            forbid_entire_loop_misuse: false,
            entire_loop_object_ids: None,
            max_scarf_slope_angle_deg: None,
            min_scarf_actual_length_ratio: None,
            expected_scarf_length_mm: None,
            scarf_slope_min_perimeter_mm: 45.0,
        }
    }
}

pub type ConcaveHoleRecord = (usize, f64, f64, String, f64, f64, f64, f64, f64, bool);
pub type ScarfSlopeSample = (usize, f64, f64, f64, f64, f64);
pub type EntireLoopMisuseSample = (usize, f64, f64, f64, bool);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GcodeGeometryReport {
    pub layer_count: usize,
    pub seam_point_count: usize,
    pub seam_points_sample: Vec<SeamPoint>,
    pub seam_violations: Vec<SeamPoint>,
    pub seam_violation_count: usize,
    pub min_layer_time_s: Option<f64>,
    pub worst_layer_time_layer: Option<usize>,
    pub short_layer_count: usize,
    pub short_layer_indices: Vec<usize>,
    pub layer_times_s: BTreeMap<usize, f64>,
    pub mid_air_checked: bool,
    pub mid_air_segment_count: usize,
    pub mid_air_length_mm: f64,
    pub mid_air_extrusion_mm: f64,
    pub mid_air_samples: Vec<MidAirSegment>,
    pub total_travel_mm: f64,
    pub unhopped_outer_wall_crossings: usize,
    #[serde(default)]
    pub unhopped_solid_surface_scrapes: usize,
    #[serde(default)]
    pub unhopped_solid_scrape_length_mm: f64,
    #[serde(default)]
    pub slope_prefix_solid_scrapes: usize,
    #[serde(default)]
    pub slope_prefix_solid_scrape_length_mm: f64,
    pub unhopped_long_travel_count: usize,
    pub failures: Vec<String>,
    pub passed: bool,
    pub qualifying_outer_wall_loops: usize,
    pub scarf_active_outer_loops: usize,
    pub scarf_active_outer_loop_pct: f64,
    pub wipe_active_outer_loops: usize,
    pub wipe_active_outer_loop_pct: f64,
    pub corner_tucked_outer_loops: usize,
    pub scarf_required_outer_loops: usize,
    pub scarf_required_active_outer_loops: usize,
    pub scarf_required_active_pct: f64,
    pub pseudo_corner_tuck_loops: usize,
    pub qualifying_inner_wall_loops: usize,
    pub scarf_active_inner_wall_loops: usize,
    pub inner_wall_scarf_active_pct: f64,
    pub outer_scarf_median_step_mm: f64,
    pub outer_scarf_p10_step_mm: f64,
    #[serde(default)]
    pub outer_scarf_straight_median_step_mm: f64,
    #[serde(default)]
    pub outer_scarf_straight_step_count: usize,
    pub entire_loop_misuse_count: usize,
    pub entire_loop_misuse_samples: Vec<EntireLoopMisuseSample>,
    pub concave_hole_count: usize,
    pub concave_holes: Vec<ConcaveHoleRecord>,
    pub scarf_slope_large_loop_count: usize,
    pub scarf_actual_length_p10_mm: f64,
    pub scarf_actual_length_median_mm: f64,
    pub scarf_slope_angle_median_deg: f64,
    pub scarf_slope_angle_p90_deg: f64,
    pub scarf_slope_worst_samples: Vec<ScarfSlopeSample>,
    #[serde(default)]
    pub scarf_mid_shock_count: usize,
    #[serde(default)]
    pub scarf_mid_severe_shock_count: usize,
    #[serde(default)]
    pub scarf_mid_shock_samples: Vec<(usize, f64, f64, f64, f64, f64)>,
}

#[allow(unused_assignments)]
pub fn analyze_gcode_geometry(
    gcode_text: &str,
    pol: &GcodeGeometryAuditPolicy,
    plate_id: i32,
    compute_mid_air: Option<bool>,
    compute_travel_crossings: Option<bool>,
) -> GcodeGeometryReport {
    let run_mid_air = compute_mid_air.unwrap_or(pol.forbid_mid_air_extrusion);
    let run_travel = compute_travel_crossings.unwrap_or(
        pol.max_unhopped_outer_wall_crossings.is_some()
            || pol.max_unhopped_solid_surface_scrapes.is_some(),
    );

    let grid_res = pol.mid_air_grid_res_mm.max(0.05);
    let inv_res = 1.0 / grid_res;
    let disk_r = ((pol.mid_air_support_margin_mm / grid_res).ceil() as i32).max(1);
    let mut disk_offsets: Vec<(i32, i32)> = Vec::new();
    if run_mid_air {
        let r2 = disk_r * disk_r;
        for dx in -disk_r..=disk_r {
            for dy in -disk_r..=disk_r {
                if dx * dx + dy * dy <= r2 {
                    disk_offsets.push((dx, dy));
                }
            }
        }
    }
    let ep_clear_sq = pol.outer_endpoint_clearance_mm * pol.outer_endpoint_clearance_mm;

    let mut in_body = false;
    let mut relative_e = true;
    let mut cur_feat: &str = "";
    let mut cur_feat_low = String::new();
    let mut cur_obj_id: String = "__default__".to_string();
    let mut x = 0.0_f64;
    let mut y = 0.0_f64;
    let mut zc = 0.0_f64;
    let mut e_abs = 0.0_f64;
    let mut f_mm_min = 0.0_f64;

    let mut layer_count: usize = 0;
    let mut cur_layer_z = 0.0_f64;
    let mut cur_layer_h = 0.20_f64;
    let mut cur_feat_h = 0.0_f64;
    let mut layer_base_h_set = false;
    let mut cur_layer_time = 0.0_f64;
    let mut cur_layer_e = 0.0_f64;
    let mut layer_times: BTreeMap<usize, f64> = BTreeMap::new();
    let mut layer_extrusions: BTreeMap<usize, f64> = BTreeMap::new();

    let mut seam_point_count: usize = 0;
    let mut seam_points_sample: Vec<SeamPoint> = Vec::with_capacity(64);
    let mut seam_violation_count: usize = 0;
    let mut seam_violations: Vec<SeamPoint> = Vec::new();
    let mut expect_outer_seam = true;

    let mut obj_active_z: FxHashMap<String, f64> = FxHashMap::default();
    let mut obj_layer_idx: FxHashMap<String, usize> = FxHashMap::default();
    let mut obj_cur_cells: FxHashMap<String, FxHashSet<i64>> = FxHashMap::default();
    let mut obj_prev_supported: FxHashMap<String, FxHashSet<i64>> = FxHashMap::default();

    let mut mid_air_samples: Vec<MidAirSegment> = Vec::new();
    let mut mid_air_len_total = 0.0_f64;
    let mut mid_air_e_total = 0.0_f64;

    let mut outer_seg_index = SpatialSegIndex::new(4.0);
    let mut solid_seg_index = SpatialSegIndex::new(4.0);
    let mut prev_solid_seg_index = SpatialSegIndex::new(4.0);
    let mut total_travel_mm = 0.0_f64;
    let mut unhopped_crossings: usize = 0;
    let mut unhopped_solid_scrapes: usize = 0;
    let mut unhopped_solid_scrape_len: f64 = 0.0;
    let mut slope_prefix_solid_scrapes: usize = 0;
    let mut slope_prefix_solid_scrape_len: f64 = 0.0;
    let mut unhopped_long_travels: usize = 0;
    let mut in_wipe = false;
    let solid_ep_clear_sq = 0.16_f64; // 0.40 mm endpoint clearance (tightened from 1.0 mm)

    let mut qualifying_ow_loops: usize = 0;
    let mut scarf_active_ow_loops: usize = 0;
    let mut wipe_active_ow_loops: usize = 0;
    let mut corner_tucked_ow_loops: usize = 0;
    let mut scarf_required_ow_loops: usize = 0;
    let mut scarf_required_active_ow_loops: usize = 0;
    let mut pseudo_corner_tuck_loops: usize = 0;
    let mut outer_scarf_step_lens: Vec<f64> = Vec::new();
    let mut outer_scarf_straight_step_lens: Vec<f64> = Vec::new();
    let mut cur_ow_straight_step_lens: Vec<f64> = Vec::new();
    let mut entire_loop_candidates: Vec<(usize, f64, f64, f64, String)> = Vec::new();
    let mut layers_with_bridge_or_overhang: FxHashSet<(usize, String)> = FxHashSet::default();
    let mut scarf_slope_records: Vec<ScarfSlopeSample> = Vec::new();

    let mut cur_ow_layer: usize = 0;
    let mut cur_ow_z = 0.0_f64;
    let mut cur_ow_lh = 0.20_f64;
    let mut cur_ow_oid = String::new();
    let mut cur_ow_len = 0.0_f64;
    let mut cur_ow_speed_weighted = 0.0_f64;
    let mut cur_ow_z_steps: usize = 0;
    let mut cur_ow_z_ramp_len = 0.0_f64;
    let mut cur_ow_z_up_len = 0.0_f64;
    let mut cur_ow_z_up_dz = 0.0_f64;
    let mut cur_ow_z_up_steps: usize = 0;
    let mut cur_ow_z_up_eff_steps: usize = 0;
    let mut cur_ow_z_up_dz_acc = 0.0_f64;
    let mut cur_ow_prev_ramp_dir: Option<(f64, f64)> = None;
    let mut cur_ow_straight_acc_len = 0.0_f64;
    let mut cur_ow_straight_acc_dz = 0.0_f64;
    let mut cur_ow_z_tail_len = 0.0_f64;
    let mut cur_ow_wipe = false;
    let mut cur_ow_active = false;
    let mut cur_ow_pts: Vec<(f64, f64)> = Vec::with_capacity(128);
    let mut cur_fan_p1_pct: Option<f64> = None;
    let mut pending_fan_p1_pct: Option<f64> = None;
    let mut cur_ow_scarf_v_min = f64::INFINITY;
    let mut cur_ow_scarf_v_max = 0.0_f64;
    let mut cur_ow_scarf_fan_min = f64::INFINITY;
    let mut cur_ow_scarf_fan_max = 0.0_f64;
    let mut cur_ow_scarf_fan_seen = false;
    let mut scarf_mid_shock_count: usize = 0;
    let mut scarf_mid_severe_shock_count: usize = 0;
    let mut scarf_mid_shock_samples: Vec<(usize, f64, f64, f64, f64, f64)> = Vec::new();

    type DirectSupportEntry = (f64, FxHashSet<i64>, FxHashSet<i64>);
    let mut cur_layer_ow_loops: FxHashMap<String, Vec<OwLoopHoleCandidate>> = FxHashMap::default();
    let mut prev_obj_concave_holes: FxHashMap<String, Vec<(f64, f64, f64, f64)>> =
        FxHashMap::default();
    let mut cur_layer_obj_support: FxHashMap<String, DirectSupportEntry> = FxHashMap::default();
    let mut prev_obj_direct_support: FxHashMap<String, DirectSupportEntry> = FxHashMap::default();
    let wall_sup_res = 0.05_f64;
    let inv_wall_sup_res = 20.0_f64;
    let deck_sup_res = 0.14_f64;
    let inv_deck_sup_res = 1.0_f64 / deck_sup_res;
    let mut cur_layer_overhang_pts: Vec<(f64, f64)> = Vec::new();
    let mut concave_hole_records: Vec<ConcaveHoleRecord> = Vec::new();

    let mut qualifying_iw_loops: usize = 0;
    let mut scarf_active_iw_loops: usize = 0;
    let mut cur_iw_layer: usize = 0;
    let mut cur_iw_len = 0.0_f64;
    let mut cur_iw_z_steps: usize = 0;
    let mut cur_iw_active = false;

    let mut scratch_pts: Vec<(f64, f64)> = Vec::with_capacity(64);
    let mut arc_pts: Vec<(f64, f64)> = Vec::with_capacity(64);
    let tau = 2.0 * PI;

    macro_rules! flush_inner_loop {
        () => {
            if cur_iw_active {
                if cur_iw_layer >= 2 && cur_iw_len >= pol.scarf_min_loop_length_mm - 1e-6 {
                    qualifying_iw_loops += 1;
                    if cur_iw_z_steps >= pol.scarf_min_z_ramp_steps {
                        scarf_active_iw_loops += 1;
                    }
                }
            }
            cur_iw_active = false;
            cur_iw_len = 0.0;
            cur_iw_z_steps = 0;
        };
    }

    macro_rules! flush_outer_loop {
        () => {
            if cur_ow_active {
                let mut closed_single_perim: Option<f64> = None;
                if cur_ow_layer >= 1 && cur_ow_pts.len() >= 4 && cur_ow_len >= 4.0 {
                    let p0 = cur_ow_pts[0];
                    let pn = *cur_ow_pts.last().unwrap();
                    let m_raw = cur_ow_pts.len();
                    let mut xmin_r = f64::INFINITY;
                    let mut xmax_r = f64::NEG_INFINITY;
                    let mut ymin_r = f64::INFINITY;
                    let mut ymax_r = f64::NEG_INFINITY;
                    for &(px, py) in &cur_ow_pts {
                        if px < xmin_r {
                            xmin_r = px;
                        }
                        if px > xmax_r {
                            xmax_r = px;
                        }
                        if py < ymin_r {
                            ymin_r = py;
                        }
                        if py > ymax_r {
                            ymax_r = py;
                        }
                    }
                    let cx_bb = 0.5 * (xmin_r + xmax_r);
                    let cy_bb = 0.5 * (ymin_r + ymax_r);
                    let mut acc_theta = 0.0_f64;
                    let mut first_turn_end: Option<usize> = None;
                    for idx in 0..(m_raw - 1) {
                        let a = cur_ow_pts[idx];
                        let b = cur_ow_pts[idx + 1];
                        let vax = a.0 - cx_bb;
                        let vay = a.1 - cy_bb;
                        let vbx = b.0 - cx_bb;
                        let vby = b.1 - cy_bb;
                        let cross = vax * vby - vay * vbx;
                        let dot = vax * vbx + vay * vby;
                        if cross.abs() > 1e-12 || dot.abs() > 1e-12 {
                            acc_theta += cross.atan2(dot);
                        }
                        if first_turn_end.is_none() && acc_theta.abs() >= tau - 0.15 {
                            first_turn_end = Some(idx + 1);
                        }
                    }
                    let turns_total = acc_theta.abs() / tau;
                    let is_closed_loop =
                        (p0.0 - pn.0).hypot(p0.1 - pn.1) <= 2.0 || turns_total >= 0.95;
                    if is_closed_loop {
                        let loop_slice: &[(f64, f64)] = if turns_total > 1.05
                            && let Some(cut_idx) = first_turn_end
                            && cut_idx >= 3
                        {
                            &cur_ow_pts[..=cut_idx]
                        } else {
                            &cur_ow_pts[..]
                        };

                        let mut a2 = 0.0_f64;
                        let mut xmin = f64::INFINITY;
                        let mut xmax = f64::NEG_INFINITY;
                        let mut ymin = f64::INFINITY;
                        let mut ymax = f64::NEG_INFINITY;
                        let mut sx = 0.0_f64;
                        let mut sy = 0.0_f64;
                        let mut single_perim = 0.0_f64;
                        let m = loop_slice.len();
                        for idx in 0..m {
                            let a = loop_slice[idx];
                            let b = loop_slice[(idx + 1) % m];
                            a2 += a.0 * b.1 - b.0 * a.1;
                            if idx + 1 < m {
                                single_perim += (b.0 - a.0).hypot(b.1 - a.1);
                            }
                            if a.0 < xmin {
                                xmin = a.0;
                            }
                            if a.0 > xmax {
                                xmax = a.0;
                            }
                            if a.1 < ymin {
                                ymin = a.1;
                            }
                            if a.1 > ymax {
                                ymax = a.1;
                            }
                            sx += a.0;
                            sy += a.1;
                        }
                        let eff_perim = if turns_total > 1.05 {
                            if first_turn_end.is_some() && single_perim > 1e-4 {
                                closed_single_perim = Some(single_perim);
                            }
                            single_perim.max(1e-6)
                        } else {
                            cur_ow_len
                        };
                        let area_abs = 0.5 * a2.abs();
                        if area_abs > 0.25 {
                            let r_eq = (area_abs / PI).sqrt();
                            let mean_sp = if cur_ow_len > 1e-6 {
                                cur_ow_speed_weighted / cur_ow_len
                            } else {
                                0.0
                            };
                            let oid_key = cur_ow_oid.clone();
                            cur_layer_ow_loops.entry(oid_key).or_default().push(
                                OwLoopHoleCandidate {
                                    pts: loop_slice.to_vec(),
                                    bbox: (xmin, xmax, ymin, ymax),
                                    area_abs,
                                    perimeter: eff_perim,
                                    r_eq,
                                    cx: sx / (m as f64),
                                    cy: sy / (m as f64),
                                    speed_mm_s: mean_sp,
                                    z_mm: cur_ow_z,
                                    layer_h_mm: cur_ow_lh,
                                },
                            );
                        }
                    }
                }
                if cur_ow_layer >= 2 && cur_ow_len >= pol.scarf_min_loop_length_mm - 1e-6 {
                    qualifying_ow_loops += 1;
                    let is_scarf_active = cur_ow_z_steps >= pol.scarf_min_z_ramp_steps;
                    if is_scarf_active {
                        scarf_active_ow_loops += 1;
                        if cur_ow_z_up_eff_steps > 0 && cur_ow_z_up_len > 1e-4 {
                            outer_scarf_step_lens
                                .push(cur_ow_z_up_len / (cur_ow_z_up_eff_steps as f64));
                        } else if cur_ow_z_up_steps > 0 && cur_ow_z_up_len > 1e-4 {
                            outer_scarf_step_lens
                                .push(cur_ow_z_up_len / (cur_ow_z_up_steps as f64));
                        } else if cur_ow_z_ramp_len > 1e-4 {
                            outer_scarf_step_lens.push(cur_ow_z_ramp_len / (cur_ow_z_steps as f64));
                        }
                    }
                    if cur_ow_wipe {
                        wipe_active_ow_loops += 1;
                    }

                    let ca = analyze_closed_polygon_corners(
                        &cur_ow_pts,
                        pol.scarf_angle_threshold_deg,
                        0.02,
                    );
                    let has_sharp = ca.has_sharp_corner();
                    let seam_at_sharp = if has_sharp && !cur_ow_pts.is_empty() {
                        let p0 = cur_ow_pts[0];
                        let pn = *cur_ow_pts.last().unwrap();
                        let d0 = ca
                            .min_dist_to_sharp_corner(p0.0, p0.1)
                            .unwrap_or(f64::INFINITY);
                        let dn = ca
                            .min_dist_to_sharp_corner(pn.0, pn.1)
                            .unwrap_or(f64::INFINITY);
                        d0.min(dn) <= pol.corner_tuck_radius_mm + 1e-6
                    } else {
                        false
                    };

                    if !is_scarf_active && has_sharp && seam_at_sharp {
                        corner_tucked_ow_loops += 1;
                    } else {
                        scarf_required_ow_loops += 1;
                        if is_scarf_active {
                            scarf_required_active_ow_loops += 1;
                        } else if has_sharp && !seam_at_sharp {
                            pseudo_corner_tuck_loops += 1;
                        }
                    }

                    if is_scarf_active && cur_ow_z_ramp_len >= 0.85 * cur_ow_len {
                        entire_loop_candidates.push((
                            cur_ow_layer,
                            cur_ow_z,
                            ca.theta_min_deg,
                            cur_ow_len,
                            cur_ow_oid.clone(),
                        ));
                    }
                }
                let p_geom = if let Some(sp) = closed_single_perim {
                    sp
                } else {
                    (cur_ow_len - cur_ow_z_tail_len).max(0.0)
                };
                if cur_ow_layer >= 2 && cur_ow_z_up_steps >= pol.scarf_min_z_ramp_steps {
                    let v_shock = cur_ow_scarf_v_min.is_finite()
                        && cur_ow_scarf_v_min > 1.0
                        && (cur_ow_scarf_v_max / cur_ow_scarf_v_min) > 1.80 + 1e-6;
                    let f_shock = cur_ow_scarf_fan_seen
                        && (cur_ow_scarf_fan_max - cur_ow_scarf_fan_min) >= 30.0 - 1e-6;
                    if v_shock || f_shock {
                        scarf_mid_shock_count += 1;
                        if v_shock && cur_ow_scarf_v_max >= 55.0 - 1e-6 && cur_ow_lh >= 0.18 - 1e-4
                        {
                            scarf_mid_severe_shock_count += 1;
                        }
                        if scarf_mid_shock_samples.len() < 16 {
                            scarf_mid_shock_samples.push((
                                cur_ow_layer,
                                round_ndigits(cur_ow_z, 1000.0),
                                if cur_ow_scarf_v_min.is_finite() {
                                    round_ndigits(cur_ow_scarf_v_min, 100.0)
                                } else {
                                    0.0
                                },
                                round_ndigits(cur_ow_scarf_v_max, 100.0),
                                if cur_ow_scarf_fan_seen {
                                    round_ndigits(cur_ow_scarf_fan_min, 10.0)
                                } else {
                                    0.0
                                },
                                if cur_ow_scarf_fan_seen {
                                    round_ndigits(cur_ow_scarf_fan_max, 10.0)
                                } else {
                                    0.0
                                },
                            ));
                        }
                    }
                }
                if cur_ow_layer >= 2
                    && cur_ow_lh > 1e-4
                    && cur_ow_z_up_steps >= pol.scarf_min_z_ramp_steps
                    && cur_ow_z_up_len > 1e-4
                    && cur_ow_z_up_dz >= 0.70 * cur_ow_lh - 1e-6
                    && p_geom >= pol.scarf_slope_min_perimeter_mm - 1e-6
                {
                    let theta_deg = (cur_ow_lh / cur_ow_z_up_len).atan().to_degrees();
                    scarf_slope_records.push((
                        cur_ow_layer,
                        round_ndigits(cur_ow_z, 1000.0),
                        round_ndigits(cur_ow_lh, 1000.0),
                        round_ndigits(p_geom, 100.0),
                        round_ndigits(cur_ow_z_up_len, 1000.0),
                        round_ndigits(theta_deg, 1000.0),
                    ));
                }
                if cur_ow_len >= pol.scarf_slope_min_perimeter_mm - 1e-6
                    && !cur_ow_straight_step_lens.is_empty()
                {
                    outer_scarf_straight_step_lens.extend(cur_ow_straight_step_lens.drain(..));
                } else {
                    cur_ow_straight_step_lens.clear();
                }
            }
            cur_ow_active = false;
            cur_ow_len = 0.0;
            cur_ow_speed_weighted = 0.0;
            cur_ow_z_steps = 0;
            cur_ow_z_ramp_len = 0.0;
            cur_ow_z_up_len = 0.0;
            cur_ow_z_up_dz = 0.0;
            cur_ow_z_up_steps = 0;
            cur_ow_z_up_eff_steps = 0;
            cur_ow_z_up_dz_acc = 0.0;
            cur_ow_prev_ramp_dir = None;
            cur_ow_straight_acc_len = 0.0;
            cur_ow_straight_acc_dz = 0.0;
            cur_ow_z_tail_len = 0.0;
            cur_ow_wipe = false;
            cur_ow_pts.clear();
            cur_ow_scarf_v_min = f64::INFINITY;
            cur_ow_scarf_v_max = 0.0;
            cur_ow_scarf_fan_min = f64::INFINITY;
            cur_ow_scarf_fan_max = 0.0;
            cur_ow_scarf_fan_seen = false;
        };
    }

    macro_rules! advance_object_layer {
        ($oid:expr, $z_val:expr) => {
            if run_mid_air {
                if let Some(&prev_z) = obj_active_z.get($oid) {
                    if $z_val > prev_z + 1e-4 {
                        if let Some(cur_cells) = obj_cur_cells.get($oid)
                            && !cur_cells.is_empty()
                        {
                            let dil = dilate_cells(cur_cells, &disk_offsets);
                            obj_prev_supported.insert($oid.to_string(), dil);
                        }
                        if let Some(cc) = obj_cur_cells.get_mut($oid) {
                            cc.clear();
                        } else {
                            obj_cur_cells.insert($oid.to_string(), FxHashSet::default());
                        }
                        obj_active_z.insert($oid.to_string(), $z_val);
                        let li = obj_layer_idx.get($oid).copied().unwrap_or(1) + 1;
                        obj_layer_idx.insert($oid.to_string(), li);
                    }
                } else {
                    obj_active_z.insert($oid.to_string(), $z_val);
                    obj_layer_idx.insert($oid.to_string(), 1);
                    obj_cur_cells.insert($oid.to_string(), FxHashSet::default());
                    obj_prev_supported.insert($oid.to_string(), FxHashSet::default());
                }
            }
        };
    }

    macro_rules! flush_global_layer {
        () => {
            if layer_count >= 1 {
                layer_times.insert(layer_count, cur_layer_time);
                layer_extrusions.insert(layer_count, cur_layer_e);

                for (oid_k, loops) in cur_layer_ow_loops.drain() {
                    let mut next_prev_holes: Vec<(f64, f64, f64, f64)> = Vec::new();
                    let prev_holes = prev_obj_concave_holes.get(&oid_k);
                    let n_lp = loops.len();
                    for i in 0..n_lp {
                        let li = &loops[i];
                        let (tx, ty) = li.pts[0];
                        let mut depth = 0usize;
                        for j in 0..n_lp {
                            if i == j {
                                continue;
                            }
                            let lj = &loops[j];
                            if lj.area_abs <= li.area_abs + 1e-4 {
                                continue;
                            }
                            if tx < lj.bbox.0 - 1e-4
                                || tx > lj.bbox.1 + 1e-4
                                || ty < lj.bbox.2 - 1e-4
                                || ty > lj.bbox.3 + 1e-4
                            {
                                continue;
                            }
                            if point_in_polygon_2d(tx, ty, &lj.pts) {
                                depth += 1;
                            }
                        }
                        if depth % 2 == 1 {
                            let circularity =
                                4.0 * PI * li.area_abs / (li.perimeter * li.perimeter).max(1e-9);
                            if li.r_eq >= 1.0 - 1e-6
                                && li.r_eq <= 60.0 + 1e-6
                                && circularity >= 0.45
                            {
                                let mut delta_r_actual = 0.0_f64;
                                let mut had_support_ref = false;
                                let mut unsupported_pts = 0usize;
                                let mut support_n_pts = 0usize;
                                if layer_count >= 2 {
                                    let mut directly_supported = false;
                                    if let Some((sup_z, prev_walls, prev_decks)) =
                                        prev_obj_direct_support.get(&oid_k)
                                    {
                                        let sup_dz = li.z_mm - *sup_z;
                                        if sup_dz > 0.02 && sup_dz <= 0.45 && !li.pts.is_empty() {
                                            let n_pts = if li.pts.len() >= 2
                                                && (li.pts[0].0 - li.pts[li.pts.len() - 1].0).abs()
                                                    < 1e-6
                                                && (li.pts[0].1 - li.pts[li.pts.len() - 1].1).abs()
                                                    < 1e-6
                                            {
                                                li.pts.len() - 1
                                            } else {
                                                li.pts.len()
                                            };
                                            let mut hit_pts = 0usize;
                                            for &(px, py) in &li.pts[..n_pts] {
                                                let mut hit = false;
                                                if !prev_walls.is_empty() {
                                                    let wx = round_ties_even(px * inv_wall_sup_res)
                                                        as i32;
                                                    let wy = round_ties_even(py * inv_wall_sup_res)
                                                        as i32;
                                                    'wloop: for dx in -1..=1 {
                                                        for dy in -1..=1 {
                                                            if prev_walls.contains(&pack_cell(
                                                                wx + dx,
                                                                wy + dy,
                                                            )) {
                                                                hit = true;
                                                                break 'wloop;
                                                            }
                                                        }
                                                    }
                                                }
                                                if !hit && !prev_decks.is_empty() {
                                                    let gx = round_ties_even(px * inv_deck_sup_res)
                                                        as i32;
                                                    let gy = round_ties_even(py * inv_deck_sup_res)
                                                        as i32;
                                                    'dloop: for dx in -2..=2 {
                                                        for dy in -2..=2 {
                                                            if dx * dx + dy * dy <= 4
                                                                && prev_decks.contains(&pack_cell(
                                                                    gx + dx,
                                                                    gy + dy,
                                                                ))
                                                            {
                                                                hit = true;
                                                                break 'dloop;
                                                            }
                                                        }
                                                    }
                                                }
                                                if hit {
                                                    hit_pts += 1;
                                                }
                                            }
                                            if n_pts > 0 {
                                                had_support_ref = true;
                                                support_n_pts = n_pts;
                                                unsupported_pts = n_pts.saturating_sub(hit_pts);
                                                if (hit_pts as f64) / (n_pts as f64) >= 0.85 {
                                                    directly_supported = true;
                                                }
                                            }
                                        }
                                    }

                                    if !directly_supported && let Some(ph_list) = prev_holes {
                                        let mut best_dr_abs = f64::INFINITY;
                                        let mut best_d = f64::INFINITY;
                                        let mut matched_prev_r: Option<f64> = None;
                                        for &(pcx, pcy, pr, pz) in ph_list {
                                            let dz = li.z_mm - pz;
                                            if dz <= 0.02 || dz > 0.45 {
                                                continue;
                                            }
                                            let d = (li.cx - pcx).hypot(li.cy - pcy);
                                            if d > 0.50 {
                                                continue;
                                            }
                                            let dr_abs = (pr - li.r_eq).abs();
                                            if dr_abs < best_dr_abs - 1e-6
                                                || ((dr_abs - best_dr_abs).abs() <= 1e-6
                                                    && d < best_d)
                                            {
                                                best_dr_abs = dr_abs;
                                                best_d = d;
                                                matched_prev_r = Some(pr);
                                            }
                                        }
                                        if let Some(pr) = matched_prev_r {
                                            delta_r_actual = (pr - li.r_eq).max(0.0);
                                        }
                                    }
                                }
                                let is_ov = cur_layer_overhang_pts.iter().any(|&(ox, oy)| {
                                    (ox - li.cx).hypot(oy - li.cy) <= li.r_eq + 1.0
                                });
                                let is_ov_near_ring =
                                    cur_layer_overhang_pts.iter().any(|&(ox, oy)| {
                                        ((ox - li.cx).hypot(oy - li.cy) - li.r_eq).abs() <= 2.5
                                    });
                                let is_helical_unsupported = layer_count >= 2
                                    && li.r_eq > 15.0 + 1e-6
                                    && had_support_ref
                                    && support_n_pts > 0
                                    && unsupported_pts * 100 >= support_n_pts * 15;
                                let oid_out = if oid_k == "__default__" {
                                    String::new()
                                } else {
                                    oid_k.clone()
                                };
                                let eff_dr_actual = if delta_r_actual <= 1e-6
                                    && layer_count >= 2
                                    && li.r_eq > 15.0 + 1e-6
                                    && (is_ov_near_ring || is_helical_unsupported)
                                {
                                    // Helical internal threads maintain nearly constant equivalent radius
                                    // across Z while shifting crest/root radially into overhang; use
                                    // conservative overhang step (~48° from horizontal).
                                    (li.layer_h_mm * 0.90).max(0.08)
                                } else {
                                    delta_r_actual
                                };
                                if li.r_eq <= 15.0 + 1e-6
                                    || delta_r_actual > 0.025 + 1e-6
                                    || (li.r_eq > 15.0 + 1e-6
                                        && layer_count >= 2
                                        && (is_ov_near_ring || is_helical_unsupported))
                                {
                                    concave_hole_records.push((
                                        layer_count,
                                        round_ndigits(li.z_mm, 1000.0),
                                        round_ndigits(li.layer_h_mm, 1000.0),
                                        oid_out,
                                        round_ndigits(li.cx, 1000.0),
                                        round_ndigits(li.cy, 1000.0),
                                        round_ndigits(li.r_eq, 1000.0),
                                        round_ndigits(li.speed_mm_s, 100.0),
                                        round_ndigits(eff_dr_actual, 10000.0),
                                        is_ov,
                                    ));
                                }
                                next_prev_holes.push((li.cx, li.cy, li.r_eq, li.z_mm));
                            }
                        }
                    }
                    prev_obj_concave_holes.insert(oid_k, next_prev_holes);
                }
                for (oid_s, sup_entry) in cur_layer_obj_support.drain() {
                    prev_obj_direct_support.insert(oid_s, sup_entry);
                }
                cur_layer_overhang_pts.clear();
            }
            if run_travel {
                outer_seg_index.clear();
                std::mem::swap(&mut prev_solid_seg_index, &mut solid_seg_index);
                solid_seg_index.clear();
            }
        };
    }

    for line in gcode_text.lines() {
        let bytes = line.as_bytes();
        if bytes.is_empty() {
            continue;
        }
        if bytes[0] == b';' {
            if line.starts_with("; CHANGE_LAYER") || line.starts_with("; LAYER_CHANGE") {
                flush_outer_loop!();
                flush_inner_loop!();
                if in_body && layer_count >= 1 {
                    flush_global_layer!();
                }
                in_body = true;
                layer_count += 1;
                layer_base_h_set = false;
                cur_feat_h = 0.0;
                cur_layer_time = 0.0;
                cur_layer_e = 0.0;
                expect_outer_seam = true;
            } else if line.starts_with("; EXECUTABLE_BLOCK_END")
                || line.starts_with("; CONFIG_BLOCK_START")
            {
                flush_outer_loop!();
                flush_inner_loop!();
                if in_body && layer_count >= 1 {
                    flush_global_layer!();
                }
                in_body = false;
            } else if in_body && line.starts_with("; Z_HEIGHT:") {
                if let Some(zh) = parse_f64_trim(&line["; Z_HEIGHT:".len()..]) {
                    cur_layer_z = zh;
                }
            } else if in_body
                && (line.starts_with("; LAYER_HEIGHT:") || line.starts_with("; HEIGHT:"))
            {
                let rest_lh = line
                    .strip_prefix("; LAYER_HEIGHT:")
                    .or_else(|| line.strip_prefix("; HEIGHT:"))
                    .unwrap_or("");
                if let Some(lh) = parse_f64_trim(rest_lh)
                    && lh > 0.01
                {
                    cur_feat_h = lh;
                    if !layer_base_h_set {
                        cur_layer_h = lh;
                        layer_base_h_set = true;
                    }
                }
            } else if in_body && line.starts_with("; OBJECT_ID:") {
                flush_outer_loop!();
                flush_inner_loop!();
                let oid = line["; OBJECT_ID:".len()..].trim();
                cur_obj_id.clear();
                if oid.is_empty() {
                    cur_obj_id.push_str("__default__");
                } else {
                    cur_obj_id.push_str(oid);
                }
                expect_outer_seam = true;
                if cur_layer_z > 0.0 {
                    advance_object_layer!(cur_obj_id.as_str(), cur_layer_z);
                }
            } else if let Some(rest) = line
                .strip_prefix("; FEATURE:")
                .or_else(|| line.strip_prefix("; TYPE:"))
            {
                flush_outer_loop!();
                flush_inner_loop!();
                cur_feat = rest.trim();
                cur_feat_low.clear();
                cur_feat_low.push_str(&cur_feat.to_ascii_lowercase());
                cur_feat_h = 0.0;
                if cur_feat_low != "outer wall" {
                    expect_outer_seam = true;
                }
                if in_body && layer_count >= 1 && cur_feat_low == "overhang wall" {
                    layers_with_bridge_or_overhang.insert((layer_count, cur_obj_id.clone()));
                }
            } else if in_body && line.contains("; WIPE_START") {
                in_wipe = true;
                if cur_ow_active {
                    cur_ow_wipe = true;
                }
            } else if in_body && line.contains("; WIPE_END") {
                in_wipe = false;
            }
            continue;
        }

        if in_body && line.contains("; WIPE_START") {
            in_wipe = true;
            if cur_ow_active {
                cur_ow_wipe = true;
            }
            continue;
        }
        if in_body && line.contains("; WIPE_END") {
            in_wipe = false;
            continue;
        }

        let code = match line.find(';') {
            Some(pos) => line[..pos].trim(),
            None => line.trim(),
        };
        if code.is_empty() {
            continue;
        }

        let cb = code.as_bytes();
        if cb.len() >= 3
            && cb[0] == b'G'
            && cb[2] == b' '
            && matches!(cb[1], b'0' | b'1' | b'2' | b'3')
        {
            if !in_body {
                continue;
            }
            let g_byte = cb[1];
            if let Some(pf) = pending_fan_p1_pct.take() {
                cur_fan_p1_pct = Some(pf);
            }
            let mut nx = x;
            let mut ny = y;
            let mut nz = zc;
            let mut de = 0.0_f64;
            let mut has_e = false;
            let mut has_z_tok = false;
            let mut iv = 0.0_f64;
            let mut jv = 0.0_f64;

            for tok in code[3..].split_ascii_whitespace() {
                let tb = tok.as_bytes();
                if tb.len() < 2 {
                    continue;
                }
                let fv = match fast_float2::parse::<f64, _>(&tok[1..]) {
                    Ok(v) if v.is_finite() => v,
                    _ => continue,
                };
                match tb[0] {
                    b'X' => nx = fv,
                    b'Y' => ny = fv,
                    b'Z' => {
                        nz = fv;
                        has_z_tok = true;
                    }
                    b'E' => {
                        has_e = true;
                        if relative_e {
                            de = fv;
                        } else {
                            de = fv - e_abs;
                            e_abs = fv;
                        }
                    }
                    b'F' => f_mm_min = fv,
                    b'I' => iv = fv,
                    b'J' => jv = fv,
                    _ => {}
                }
            }

            let ds_xy = (nx - x).hypot(ny - y);
            let ds = if g_byte == b'2' || g_byte == b'3' {
                let cx = x + iv;
                let cy = y + jv;
                let rad = iv.hypot(jv);
                let a0 = (y - cy).atan2(x - cx);
                let a1 = (ny - cy).atan2(nx - cx);
                let mut da = if g_byte == b'2' { a0 - a1 } else { a1 - a0 }.rem_euclid(tau);
                if da < 1e-9 {
                    da = if ds_xy < 1e-4 { tau } else { 0.0 };
                }
                rad * da
            } else {
                ((nx - x).powi(2) + (ny - y).powi(2) + (nz - zc).powi(2)).sqrt()
            };

            if ds > 1e-6 && f_mm_min > 0.0 {
                cur_layer_time += ds / (f_mm_min / 60.0);
            }

            let z_eff = if cur_layer_z > 0.0 { cur_layer_z } else { nz };

            if has_e && de > 0.0 && ds > 1e-5 && cur_feat_low != "custom" {
                cur_layer_e += de;
                if run_mid_air && z_eff > 0.0 {
                    advance_object_layer!(cur_obj_id.as_str(), z_eff);
                }

                if cur_feat_low == "outer wall" {
                    if !cur_ow_active {
                        cur_ow_active = true;
                        cur_ow_layer = layer_count;
                        cur_ow_z = z_eff;
                        cur_ow_lh = if cur_feat_h > 0.01 {
                            cur_feat_h
                        } else {
                            cur_layer_h
                        };
                        cur_ow_oid.clear();
                        cur_ow_oid.push_str(&cur_obj_id);
                        cur_ow_len = 0.0;
                        cur_ow_speed_weighted = 0.0;
                        cur_ow_z_steps = 0;
                        cur_ow_z_ramp_len = 0.0;
                        cur_ow_z_up_len = 0.0;
                        cur_ow_z_up_dz = 0.0;
                        cur_ow_z_up_steps = 0;
                        cur_ow_z_up_eff_steps = 0;
                        cur_ow_z_up_dz_acc = 0.0;
                        cur_ow_prev_ramp_dir = None;
                        cur_ow_straight_acc_len = 0.0;
                        cur_ow_straight_acc_dz = 0.0;
                        cur_ow_straight_step_lens.clear();
                        cur_ow_z_tail_len = 0.0;
                        cur_ow_wipe = false;
                        cur_ow_pts.clear();
                        cur_ow_pts.push((x, y));
                        cur_ow_scarf_v_min = f64::INFINITY;
                        cur_ow_scarf_v_max = 0.0;
                        cur_ow_scarf_fan_min = f64::INFINITY;
                        cur_ow_scarf_fan_max = 0.0;
                        cur_ow_scarf_fan_seen = false;
                    }
                    cur_ow_len += ds;
                    if f_mm_min > 0.0 {
                        cur_ow_speed_weighted += ds * (f_mm_min / 60.0);
                    }
                    let arc_xy = if g_byte == b'2' || g_byte == b'3' {
                        ds
                    } else {
                        ds_xy
                    };
                    if has_z_tok && arc_xy > 1e-5 {
                        cur_ow_z_steps += 1;
                        cur_ow_z_ramp_len += ds;
                        let dz = nz - zc;
                        if dz > 1e-6 {
                            cur_ow_z_up_len += arc_xy;
                            cur_ow_z_up_dz += dz;
                            cur_ow_z_up_steps += 1;
                            cur_ow_z_up_dz_acc += dz;
                            if f_mm_min > 60.0 {
                                let v_sc = f_mm_min / 60.0;
                                if v_sc < cur_ow_scarf_v_min {
                                    cur_ow_scarf_v_min = v_sc;
                                }
                                if v_sc > cur_ow_scarf_v_max {
                                    cur_ow_scarf_v_max = v_sc;
                                }
                            }
                            if let Some(fp) = cur_fan_p1_pct {
                                if fp < cur_ow_scarf_fan_min {
                                    cur_ow_scarf_fan_min = fp;
                                }
                                if fp > cur_ow_scarf_fan_max {
                                    cur_ow_scarf_fan_max = fp;
                                }
                                cur_ow_scarf_fan_seen = true;
                            }
                            // Coalesce sub-3.5um mesh-fillet vertex splits inside a single scarf step
                            // without merging genuine 15-20 step ramps (Δz >= 5.1-11.3um).
                            if cur_ow_z_up_dz_acc >= 0.0035 {
                                cur_ow_z_up_eff_steps += 1;
                                cur_ow_z_up_dz_acc = 0.0;
                            }
                            // Track mesh-invariant collinear/straight-wall scarf step length:
                            // Bambu Studio inserts a Z-move at every STL polyline vertex on curved walls,
                            // so only collinear G1 runs (turning angle <= 1.0 deg) reflect true seam_slope_steps.
                            if g_byte == b'1' && ds_xy > 1e-4 {
                                let ux = (nx - x) / ds_xy;
                                let uy = (ny - y) / ds_xy;
                                if let Some((px, py)) = cur_ow_prev_ramp_dir {
                                    if px * ux + py * uy >= 0.99985 {
                                        cur_ow_straight_acc_len += ds_xy;
                                        cur_ow_straight_acc_dz += dz;
                                        if cur_ow_straight_acc_dz >= 0.0035 {
                                            // Buffer per loop so tiny closed cells (P < scarf_slope_min_perimeter_mm,
                                            // e.g. 15.85 mm honeycomb holes / Ø3.5 mm peg bores where Bambu Studio 02.09
                                            // ignores seam_slope_steps=8..15 and emits fixed 24-step ramps) do not
                                            // pollute large-wall step density checks.
                                            cur_ow_straight_step_lens.push(cur_ow_straight_acc_len);
                                            cur_ow_straight_acc_len = 0.0;
                                            cur_ow_straight_acc_dz = 0.0;
                                        }
                                    } else {
                                        cur_ow_straight_acc_len = 0.0;
                                        cur_ow_straight_acc_dz = 0.0;
                                    }
                                } else {
                                    cur_ow_straight_acc_len = 0.0;
                                    cur_ow_straight_acc_dz = 0.0;
                                }
                                cur_ow_prev_ramp_dir = Some((ux, uy));
                            } else {
                                cur_ow_prev_ramp_dir = None;
                                cur_ow_straight_acc_len = 0.0;
                                cur_ow_straight_acc_dz = 0.0;
                            }
                        } else if dz.abs() <= 1e-6 {
                            cur_ow_z_tail_len += arc_xy;
                            cur_ow_prev_ramp_dir = None;
                            cur_ow_straight_acc_len = 0.0;
                            cur_ow_straight_acc_dz = 0.0;
                        }
                    } else {
                        cur_ow_prev_ramp_dir = None;
                        cur_ow_straight_acc_len = 0.0;
                        cur_ow_straight_acc_dz = 0.0;
                    }
                    if g_byte == b'0' || g_byte == b'1' {
                        cur_ow_pts.push((nx, ny));
                    } else {
                        discretize_move_2d(g_byte, [x, y], [nx, ny], [iv, jv], 0.5, &mut arc_pts);
                        for &pt in arc_pts.iter().skip(1) {
                            cur_ow_pts.push(pt);
                        }
                    }
                    if expect_outer_seam {
                        let mut hit_zone: Option<String> = None;
                        for zspec in &pol.seam_forbidden_zones {
                            if zspec.plate_id.is_some_and(|pid| pid != plate_id) {
                                continue;
                            }
                            if zspec.contains(x, y, z_eff) {
                                hit_zone = Some(zspec.name.clone());
                                break;
                            }
                        }
                        seam_point_count += 1;
                        let oid_out = if cur_obj_id == "__default__" {
                            String::new()
                        } else {
                            cur_obj_id.clone()
                        };
                        let z_r = round_ndigits(z_eff, 1000.0);
                        let x_r = round_ndigits(x, 1000.0);
                        let y_r = round_ndigits(y, 1000.0);
                        if seam_points_sample.len() < 64 {
                            seam_points_sample.push(SeamPoint {
                                layer: layer_count,
                                z_mm: z_r,
                                x_mm: x_r,
                                y_mm: y_r,
                                object_id: oid_out.clone(),
                                forbidden_zone: hit_zone.clone(),
                            });
                        }
                        if hit_zone.is_some() {
                            seam_violation_count += 1;
                            if seam_violations.len() < 64 {
                                seam_violations.push(SeamPoint {
                                    layer: layer_count,
                                    z_mm: z_r,
                                    x_mm: x_r,
                                    y_mm: y_r,
                                    object_id: oid_out,
                                    forbidden_zone: hit_zone,
                                });
                            }
                        }
                        expect_outer_seam = false;
                    }

                    if run_travel {
                        if g_byte == b'0' || g_byte == b'1' {
                            outer_seg_index.push(x, y, nx, ny);
                        } else {
                            discretize_move_2d(
                                g_byte,
                                [x, y],
                                [nx, ny],
                                [iv, jv],
                                1.0,
                                &mut arc_pts,
                            );
                            for w in arc_pts.windows(2) {
                                outer_seg_index.push(w[0].0, w[0].1, w[1].0, w[1].1);
                            }
                        }
                    }
                } else if cur_feat_low == "inner wall" {
                    if !cur_iw_active {
                        cur_iw_active = true;
                        cur_iw_layer = layer_count;
                        cur_iw_len = 0.0;
                        cur_iw_z_steps = 0;
                    }
                    cur_iw_len += ds;
                    if has_z_tok && ds_xy > 1e-5 {
                        cur_iw_z_steps += 1;
                    }
                } else if cur_feat_low == "overhang wall" {
                    cur_layer_overhang_pts.push((0.5 * (x + nx), 0.5 * (y + ny)));
                    layers_with_bridge_or_overhang.insert((layer_count, cur_obj_id.clone()));
                    if run_travel {
                        solid_seg_index.push(x, y, nx, ny);
                    }
                } else if cur_feat_low == "sparse infill" || cur_feat_low == "gap infill" {
                    if run_travel {
                        if g_byte == b'0' || g_byte == b'1' {
                            solid_seg_index.push(x, y, nx, ny);
                        } else {
                            discretize_move_2d(
                                g_byte,
                                [x, y],
                                [nx, ny],
                                [iv, jv],
                                1.5,
                                &mut arc_pts,
                            );
                            for w in arc_pts.windows(2) {
                                solid_seg_index.push(w[0].0, w[0].1, w[1].0, w[1].1);
                            }
                        }
                    }
                } else if cur_feat_low == "bridge" {
                    let is_internal_sparse_bridge =
                        cur_feat_h > 0.0 && cur_layer_h > 0.0 && cur_feat_h > cur_layer_h + 0.05;
                    if !is_internal_sparse_bridge {
                        layers_with_bridge_or_overhang.insert((layer_count, cur_obj_id.clone()));
                    }
                    if run_travel {
                        solid_seg_index.push(x, y, nx, ny);
                    }
                }

                if matches!(cur_feat_low.as_str(), "outer wall" | "overhang wall") {
                    discretize_move_2d(
                        g_byte,
                        [x, y],
                        [nx, ny],
                        [iv, jv],
                        wall_sup_res,
                        &mut scratch_pts,
                    );
                    let entry = cur_layer_obj_support
                        .entry(cur_obj_id.clone())
                        .or_insert_with(|| (z_eff, FxHashSet::default(), FxHashSet::default()));
                    entry.0 = z_eff;
                    for &(px, py) in &scratch_pts {
                        let wx = round_ties_even(px * inv_wall_sup_res) as i32;
                        let wy = round_ties_even(py * inv_wall_sup_res) as i32;
                        entry.1.insert(pack_cell(wx, wy));
                    }
                } else if matches!(
                    cur_feat_low.as_str(),
                    "inner wall"
                        | "internal solid infill"
                        | "bottom surface"
                        | "top surface"
                        | "bridge"
                ) {
                    if run_travel && cur_feat_low != "bridge" {
                        if g_byte == b'0' || g_byte == b'1' {
                            solid_seg_index.push(x, y, nx, ny);
                        } else {
                            discretize_move_2d(
                                g_byte,
                                [x, y],
                                [nx, ny],
                                [iv, jv],
                                1.5,
                                &mut arc_pts,
                            );
                            for w in arc_pts.windows(2) {
                                solid_seg_index.push(w[0].0, w[0].1, w[1].0, w[1].1);
                            }
                        }
                    }
                    discretize_move_2d(
                        g_byte,
                        [x, y],
                        [nx, ny],
                        [iv, jv],
                        deck_sup_res,
                        &mut scratch_pts,
                    );
                    let entry = cur_layer_obj_support
                        .entry(cur_obj_id.clone())
                        .or_insert_with(|| (z_eff, FxHashSet::default(), FxHashSet::default()));
                    entry.0 = z_eff;
                    for &(px, py) in &scratch_pts {
                        let gx = round_ties_even(px * inv_deck_sup_res) as i32;
                        let gy = round_ties_even(py * inv_deck_sup_res) as i32;
                        entry.2.insert(pack_cell(gx, gy));
                    }
                }

                if run_mid_air {
                    discretize_move_2d(
                        g_byte,
                        [x, y],
                        [nx, ny],
                        [iv, jv],
                        grid_res,
                        &mut scratch_pts,
                    );
                    if !is_non_supporting_feat(cur_feat_low.as_str()) {
                        let cells_set = obj_cur_cells.entry(cur_obj_id.clone()).or_default();
                        for &(px, py) in &scratch_pts {
                            let ix = round_ties_even(px * inv_res) as i32;
                            let iy = round_ties_even(py * inv_res) as i32;
                            cells_set.insert(pack_cell(ix, iy));
                        }
                    }

                    if obj_layer_idx.get(cur_obj_id.as_str()).copied().unwrap_or(1) >= 2
                        && ds >= pol.mid_air_min_segment_mm
                        && is_mid_air_checked_feat(cur_feat_low.as_str())
                        && let Some(prev_sup) = obj_prev_supported.get(cur_obj_id.as_str())
                        && !prev_sup.is_empty()
                        && !scratch_pts.is_empty()
                    {
                        let n_s = scratch_pts.len();
                        let mut unsupported = 0usize;
                        for &(px, py) in &scratch_pts {
                            let c = pack_cell(
                                round_ties_even(px * inv_res) as i32,
                                round_ties_even(py * inv_res) as i32,
                            );
                            if !prev_sup.contains(&c) {
                                unsupported += 1;
                            }
                        }
                        let p0 = scratch_pts[0];
                        let pn = scratch_pts[n_s - 1];
                        let start_sup = prev_sup.contains(&pack_cell(
                            round_ties_even(p0.0 * inv_res) as i32,
                            round_ties_even(p0.1 * inv_res) as i32,
                        ));
                        let end_sup = prev_sup.contains(&pack_cell(
                            round_ties_even(pn.0 * inv_res) as i32,
                            round_ties_even(pn.1 * inv_res) as i32,
                        ));
                        if (unsupported as f64) / (n_s as f64) >= 0.85 && !start_sup && !end_sup {
                            mid_air_len_total += ds;
                            mid_air_e_total += de;
                            if mid_air_samples.len() < 32 {
                                mid_air_samples.push(MidAirSegment {
                                    layer: layer_count,
                                    z_mm: round_ndigits(z_eff, 1000.0),
                                    x0_mm: round_ndigits(x, 1000.0),
                                    y0_mm: round_ndigits(y, 1000.0),
                                    x1_mm: round_ndigits(nx, 1000.0),
                                    y1_mm: round_ndigits(ny, 1000.0),
                                    length_mm: round_ndigits(ds, 1000.0),
                                    extrusion_mm: round_ndigits(de, 10000.0),
                                    feature: if cur_feat.is_empty() {
                                        "Unknown".to_string()
                                    } else {
                                        cur_feat.to_string()
                                    },
                                    object_id: if cur_obj_id == "__default__" {
                                        String::new()
                                    } else {
                                        cur_obj_id.clone()
                                    },
                                });
                            }
                        }
                    }
                }
            } else if ds_xy >= 0.05 {
                if !(has_e && de < 0.0) {
                    flush_outer_loop!();
                    flush_inner_loop!();
                }
                expect_outer_seam = true;
                total_travel_mm += ds_xy;
                let is_retract_wipe = in_wipe || (has_e && de < 0.0);
                let is_layer_chg_lift = cur_layer_z > 0.0
                    && zc < cur_layer_z - 0.01
                    && (nz - cur_layer_z) >= pol.z_hop_safe_mm - 1e-6;
                if run_travel
                    && !is_retract_wipe
                    && !is_layer_chg_lift
                    && ds_xy >= pol.min_travel_length_mm
                {
                    let z_hop_start = if cur_layer_z > 0.0 {
                        zc - cur_layer_z
                    } else {
                        0.0
                    };
                    let z_hop_amt = if cur_layer_z > 0.0 {
                        zc.min(nz) - cur_layer_z
                    } else {
                        0.0
                    };
                    let dz_up = nz - zc;
                    let slope = dz_up / ds_xy;
                    // NOZ-03: 3° Slope Lift ONLY exempts the tail AFTER climbing >= z_hop_safe_mm.
                    // The low-altitude prefix [0..d_safe] (e.g. 2.86 mm at 3°) is STILL checked against
                    // current-layer AND prev-layer (N-1) walls/infill/overhangs/bridges and tracked in
                    // slope_prefix_solid_scrapes (NOZ-03-SLOPE advisory because AST-03/08 mandate Slope Lift
                    // and Bambu Studio 02.09.02.65 hardcodes 3°); flat unhopped scrapes remain HARD NOZ-03 fail.
                    let is_ascending_ramp = cur_layer_z > 0.0
                        && dz_up > 1e-6
                        && slope >= 0.035
                        && (nz - cur_layer_z) >= pol.z_hop_safe_mm - 1e-6;
                    if z_hop_amt < pol.z_hop_safe_mm - 1e-6 {
                        let (cx_end, cy_end, check_len) = if is_ascending_ramp {
                            let need_z = (pol.z_hop_safe_mm - z_hop_start.max(0.0)).max(0.0);
                            let d_safe = (need_z / slope).clamp(0.0, ds_xy);
                            let t = d_safe / ds_xy;
                            (x + (nx - x) * t, y + (ny - y) * t, d_safe)
                        } else {
                            (nx, ny, ds_xy)
                        };
                        if check_len >= pol.min_travel_length_mm {
                            if !is_ascending_ramp {
                                unhopped_long_travels += 1;
                                if outer_seg_index.any_strictly_crosses(
                                    x,
                                    y,
                                    cx_end,
                                    cy_end,
                                    ep_clear_sq,
                                ) {
                                    unhopped_crossings += 1;
                                }
                            }
                            let hit_cur = solid_seg_index.any_strictly_crosses(
                                x,
                                y,
                                cx_end,
                                cy_end,
                                solid_ep_clear_sq,
                            ) || solid_seg_index
                                .any_near_parallel_scrape(x, y, cx_end, cy_end, 0.25, 1.5);
                            let hit_prev = prev_solid_seg_index.any_strictly_crosses(
                                x,
                                y,
                                cx_end,
                                cy_end,
                                solid_ep_clear_sq,
                            ) || prev_solid_seg_index
                                .any_near_parallel_scrape(x, y, cx_end, cy_end, 0.25, 1.5);
                            if hit_cur || hit_prev {
                                if is_ascending_ramp {
                                    slope_prefix_solid_scrapes += 1;
                                    slope_prefix_solid_scrape_len += check_len;
                                } else {
                                    unhopped_solid_scrapes += 1;
                                    unhopped_solid_scrape_len += check_len;
                                }
                            }
                        }
                    }
                }
            }

            x = nx;
            y = ny;
            zc = nz;
            continue;
        }

        if code == "M83" {
            relative_e = true;
            continue;
        }
        if code == "M82" {
            relative_e = false;
            continue;
        }
        if code.starts_with("G92") {
            for tok in code.split_ascii_whitespace().skip(1) {
                if let Some(rest) = tok.strip_prefix('E')
                    && let Some(ev) = parse_f64_trim(rest)
                {
                    e_abs = ev;
                }
            }
            continue;
        }
        if code.starts_with("M106") {
            let mut p_idx: i64 = 1;
            let mut s_val: Option<f64> = None;
            for tok in code.split_ascii_whitespace().skip(1) {
                if let Some(rest) = tok.strip_prefix('P') {
                    if let Some(pv) = parse_f64_trim(rest) {
                        p_idx = round_ties_even(pv) as i64;
                    }
                } else if let Some(rest) = tok.strip_prefix('S') {
                    s_val = parse_f64_trim(rest);
                }
            }
            if p_idx == 1
                && let Some(sv) = s_val
            {
                let pct = (sv / 2.55).clamp(0.0, 100.0);
                // Buffer consecutive zero-motion M106 P1 commands so Bambu Studio's
                // back-to-back normal/overhang emit pairs collapse to the effective fan PWM.
                pending_fan_p1_pct = Some(pct);
            }
            continue;
        }
        if code.starts_with("M107") {
            let mut p_idx: i64 = 1;
            for tok in code.split_ascii_whitespace().skip(1) {
                if let Some(rest) = tok.strip_prefix('P')
                    && let Some(pv) = parse_f64_trim(rest)
                {
                    p_idx = round_ties_even(pv) as i64;
                }
            }
            if p_idx == 1 {
                pending_fan_p1_pct = Some(0.0);
            }
            continue;
        }
        if !in_body {
            continue;
        }
        if code.starts_with("G4 ") {
            for tok in code.split_ascii_whitespace().skip(1) {
                if let Some(rest) = tok.strip_prefix('P') {
                    if let Some(pv) = parse_f64_trim(rest)
                        && pv > 0.0
                    {
                        cur_layer_time += pv / 1000.0;
                    }
                } else if let Some(rest) = tok.strip_prefix('S')
                    && let Some(sv) = parse_f64_trim(rest)
                    && sv > 0.0
                {
                    cur_layer_time += sv;
                }
            }
            continue;
        }
    }

    flush_outer_loop!();
    flush_inner_loop!();
    if in_body && layer_count >= 1 {
        flush_global_layer!();
    }

    let el_oid_filter: Option<FxHashSet<String>> = pol
        .entire_loop_object_ids
        .as_ref()
        .filter(|v| !v.is_empty())
        .map(|v| v.iter().cloned().collect());
    let mut entire_loop_misuse_count: usize = 0;
    let mut entire_loop_misuse_samples: Vec<EntireLoopMisuseSample> = Vec::new();
    for (el_layer, el_z, el_theta, el_len, el_oid) in entire_loop_candidates {
        if let Some(ref allow_oids) = el_oid_filter
            && !allow_oids.contains(&el_oid)
        {
            continue;
        }
        let has_br_ov = layers_with_bridge_or_overhang.contains(&(el_layer, el_oid));
        if has_br_ov || el_theta < pol.scarf_angle_threshold_deg - 1e-6 || el_len < 60.0 - 1e-6 {
            entire_loop_misuse_count += 1;
            if entire_loop_misuse_samples.len() < 32 {
                entire_loop_misuse_samples.push((
                    el_layer,
                    round_ndigits(el_z, 1000.0),
                    round_ndigits(el_theta, 100.0),
                    round_ndigits(el_len, 100.0),
                    has_br_ov,
                ));
            }
        }
    }

    outer_scarf_step_lens.sort_by(|a, b| a.total_cmp(b));
    let outer_scarf_median_step_mm = if outer_scarf_step_lens.is_empty() {
        0.0
    } else {
        round_ndigits(
            outer_scarf_step_lens[outer_scarf_step_lens.len() / 2],
            1000.0,
        )
    };
    let outer_scarf_p10_step_mm = if outer_scarf_step_lens.is_empty() {
        0.0
    } else {
        let idx = ((outer_scarf_step_lens.len() as f64 - 1.0) * 0.10).round() as usize;
        round_ndigits(
            outer_scarf_step_lens[idx.min(outer_scarf_step_lens.len() - 1)],
            1000.0,
        )
    };

    outer_scarf_straight_step_lens.sort_by(|a, b| a.total_cmp(b));
    let outer_scarf_straight_step_count = outer_scarf_straight_step_lens.len();
    let outer_scarf_straight_median_step_mm = if outer_scarf_straight_step_lens.is_empty() {
        0.0
    } else {
        round_ndigits(
            outer_scarf_straight_step_lens[outer_scarf_straight_step_lens.len() / 2],
            1000.0,
        )
    };
    let concave_hole_count = concave_hole_records.len();
    concave_hole_records.sort_by(|a, b| {
        b.8.total_cmp(&a.8)
            .then_with(|| a.6.total_cmp(&b.6))
            .then_with(|| b.7.total_cmp(&a.7))
            .then_with(|| a.0.cmp(&b.0))
    });
    concave_hole_records.truncate(256);

    let scarf_slope_large_loop_count = scarf_slope_records.len();
    let (
        scarf_actual_length_p10_mm,
        scarf_actual_length_median_mm,
        scarf_slope_angle_median_deg,
        scarf_slope_angle_p90_deg,
    ) = if scarf_slope_records.is_empty() {
        (0.0, 0.0, 0.0, 0.0)
    } else {
        let mut lens: Vec<f64> = scarf_slope_records.iter().map(|r| r.4).collect();
        let mut angles: Vec<f64> = scarf_slope_records.iter().map(|r| r.5).collect();
        lens.sort_by(|a, b| a.total_cmp(b));
        angles.sort_by(|a, b| a.total_cmp(b));
        let n = lens.len();
        let i10 = (((n - 1) as f64) * 0.10).round() as usize;
        let i50 = n / 2;
        let i90 = (((n - 1) as f64) * 0.90).round() as usize;
        (
            round_ndigits(lens[i10.min(n - 1)], 1000.0),
            round_ndigits(lens[i50.min(n - 1)], 1000.0),
            round_ndigits(angles[i50.min(n - 1)], 1000.0),
            round_ndigits(angles[i90.min(n - 1)], 1000.0),
        )
    };
    scarf_slope_records.sort_by(|a, b| {
        b.5.total_cmp(&a.5)
            .then_with(|| a.4.total_cmp(&b.4))
            .then_with(|| a.0.cmp(&b.0))
    });
    scarf_slope_records.truncate(16);

    // Policy evaluations (1-to-1 with gcode_geometry.py)
    let scarf_active_pct = if qualifying_ow_loops > 0 {
        100.0 * (scarf_active_ow_loops as f64) / (qualifying_ow_loops as f64)
    } else {
        0.0
    };
    let scarf_required_active_pct = if scarf_required_ow_loops > 0 {
        100.0 * (scarf_required_active_ow_loops as f64) / (scarf_required_ow_loops as f64)
    } else {
        100.0
    };
    let wipe_active_pct = if qualifying_ow_loops > 0 {
        100.0 * (wipe_active_ow_loops as f64) / (qualifying_ow_loops as f64)
    } else {
        0.0
    };
    let inner_wall_scarf_active_pct = if qualifying_iw_loops > 0 {
        100.0 * (scarf_active_iw_loops as f64) / (qualifying_iw_loops as f64)
    } else {
        0.0
    };

    let max_lid = layer_times.keys().copied().max().unwrap_or(0);
    let top_cap_cutoff = if max_lid >= 5 { max_lid - 2 } else { max_lid };
    let reg_e_floor = pol
        .min_layer_extrusion_for_time_mm
        .max(pol.thin_tip_regular_extrusion_mm);
    let eligible_layers: Vec<(usize, f64)> = layer_times
        .iter()
        .filter(|&(&lid, _)| {
            lid >= 2
                && lid <= top_cap_cutoff
                && layer_extrusions.get(&lid).copied().unwrap_or(0.0) >= reg_e_floor
        })
        .map(|(&lid, &t)| (lid, t))
        .collect();
    let thin_eligible_layers: Vec<(usize, f64)> = layer_times
        .iter()
        .filter(|&(&lid, _)| {
            lid >= 2
                && lid <= top_cap_cutoff
                && layer_extrusions.get(&lid).copied().unwrap_or(0.0)
                    >= pol.min_layer_extrusion_for_time_mm
        })
        .map(|(&lid, &t)| (lid, t))
        .collect();

    let mut short_layers: Vec<usize> = Vec::new();
    let mut thin_short_runs: Vec<Vec<usize>> = Vec::new();
    if let Some(min_lt_lim) = pol.min_layer_time_s {
        short_layers = eligible_layers
            .iter()
            .filter(|&&(_, t)| t < min_lt_lim - 1e-6)
            .map(|&(lid, _)| lid)
            .collect();
        let mut cur_run: Vec<usize> = Vec::new();
        let mut prev_lid: Option<usize> = None;
        for &(lid, t) in &thin_eligible_layers {
            if t < min_lt_lim - 1e-6 {
                if prev_lid.is_some_and(|p| lid == p + 1) {
                    cur_run.push(lid);
                } else {
                    if !cur_run.is_empty() {
                        thin_short_runs.push(std::mem::take(&mut cur_run));
                    }
                    cur_run.push(lid);
                }
                prev_lid = Some(lid);
            } else {
                if !cur_run.is_empty() {
                    thin_short_runs.push(std::mem::take(&mut cur_run));
                }
                prev_lid = None;
            }
        }
        if !cur_run.is_empty() {
            thin_short_runs.push(cur_run);
        }
    }

    let min_consec = pol.min_consecutive_thin_tip_layers.max(1);
    let bad_thin_runs: Vec<Vec<usize>> = thin_short_runs
        .into_iter()
        .filter(|r| r.len() >= min_consec)
        .collect();
    let bad_thin_lids: Vec<usize> = bad_thin_runs.iter().flatten().copied().collect();

    let (mut worst_layer, mut min_lt) = eligible_layers
        .iter()
        .min_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)))
        .map(|&(lid, t)| (Some(lid), Some(t)))
        .unwrap_or((None, None));
    if !bad_thin_lids.is_empty()
        && let Some((t_wl, t_min)) = bad_thin_lids
            .iter()
            .map(|&lid| (lid, layer_times[&lid]))
            .min_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)))
        && min_lt.is_none_or(|cur| t_min < cur)
    {
        worst_layer = Some(t_wl);
        min_lt = Some(t_min);
    }

    let mut failures = Vec::new();
    if !pol.seam_forbidden_zones.is_empty() && seam_violation_count > pol.max_seam_violations {
        let sample_desc: Vec<String> = seam_violations
            .iter()
            .take(3)
            .map(|s| {
                format!(
                    "L{}({:.1},{:.1},Z={:.2})∈{}",
                    s.layer,
                    s.x_mm,
                    s.y_mm,
                    s.z_mm,
                    s.forbidden_zone.as_deref().unwrap_or("")
                )
            })
            .collect();
        failures.push(format!(
            "盘 {plate_id}: 检出 {seam_violation_count} 处外墙接缝落入禁区 (允许 <= {}): {}",
            pol.max_seam_violations,
            sample_desc.join(", ")
        ));
    }
    if let Some(min_lt_lim) = pol.min_layer_time_s {
        if short_layers.len() > pol.max_short_layers {
            failures.push(format!(
                "盘 {plate_id}: 检出 {} 层耗时低于 {min_lt_lim:.1} s (最短 L{}={:.2} s, 存在细柱热积聚化泥风险)",
                short_layers.len(),
                worst_layer.unwrap_or(0),
                min_lt.unwrap_or(0.0)
            ));
        } else if !bad_thin_runs.is_empty() {
            let longest_run = bad_thin_runs.iter().max_by_key(|r| r.len()).unwrap();
            let min_run_t = longest_run
                .iter()
                .map(|lid| layer_times[lid])
                .fold(f64::INFINITY, f64::min);
            failures.push(format!(
                "盘 {plate_id}: MLT-05 孤立细尖端/小件连续 {} 层 (L{}..L{}, 单层挤出 >= {} mm) 耗时低于 {min_lt_lim:.1} s (最短 {min_run_t:.2} s, 存在过热塌陷化泥风险)",
                longest_run.len(),
                longest_run[0],
                longest_run[longest_run.len() - 1],
                pol.min_layer_extrusion_for_time_mm
            ));
        }
    }

    let mut reported_short_set: BTreeSet<usize> = short_layers.into_iter().collect();
    reported_short_set.extend(bad_thin_lids);
    let reported_short_layers: Vec<usize> = reported_short_set.into_iter().collect();

    if pol.forbid_mid_air_extrusion && mid_air_e_total > pol.max_mid_air_extrusion_mm + 1e-6 {
        let sample_desc: Vec<String> = mid_air_samples
            .iter()
            .take(3)
            .map(|m| {
                format!(
                    "L{}(Z={:.2},{},{:.1}mm)",
                    m.layer, m.z_mm, m.feature, m.length_mm
                )
            })
            .collect();
        failures.push(format!(
            "盘 {plate_id}: 检出 {} 段无下层托底空中孤岛起丝 (长度 {mid_air_len_total:.1} mm, 挤出 {mid_air_e_total:.2} mm > {:.2} mm): {}",
            mid_air_samples.len(),
            pol.max_mid_air_extrusion_mm,
            sample_desc.join(", ")
        ));
    }
    if let Some(max_cross) = pol.max_unhopped_outer_wall_crossings
        && unhopped_crossings > max_cross
    {
        failures.push(format!(
            "盘 {plate_id}: 检出 {unhopped_crossings} 次未抬升 Z-hop (< {:.2} mm) 空移横穿外墙 (允许 <= {max_cross}), 存在外表面拉丝/擦撞风险",
            pol.z_hop_safe_mm
        ));
    }
    if let Some(max_scrape) = pol.max_unhopped_solid_surface_scrapes
        && unhopped_solid_scrapes > max_scrape
    {
        failures.push(format!(
            "NOZ-03: 盘 {plate_id}: 检出 {unhopped_solid_scrapes} 次未抬升 Z-hop (< {:.2} mm) 贴面空移横刮同层已打印实心面/内墙 (累计刮擦距离 {unhopped_solid_scrape_len:.1} mm, 允许 <= {max_scrape}), 粘性熔料极易刮起积聚在热端喷嘴上, 请检查 Slope Lift Z-hop / retraction_minimum_travel / retract_lift_below",
            pol.z_hop_safe_mm
        ));
    }
    if let Some(min_sc_pct) = pol.min_scarf_active_outer_loop_pct {
        if pol.use_corner_aware_scarf_denominator {
            if scarf_required_ow_loops > 0 && scarf_required_active_pct < min_sc_pct - 1e-6 {
                let pseudo_note = if pseudo_corner_tuck_loops > 0 {
                    format!(", 含伪藏角逃逸 {pseudo_corner_tuck_loops} 圈")
                } else {
                    String::new()
                };
                failures.push(format!(
                    "盘 {plate_id}: 实切需斜接外墙 (大光面/45°倒角/非锐角藏缝) 隐形斜接缝生效比例仅 {scarf_required_active_pct:.1}% ({scarf_required_active_ow_loops}/{scarf_required_ow_loops} 圈, 合法藏角直缝 {corner_tucked_ow_loops} 圈{pseudo_note}, 要求 >= {min_sc_pct:.1}%), 请检查 scarf_angle_threshold<=125° / filament_scarf_seam_type='all' / seam_slope_min_length"
                ));
            }
        } else if qualifying_ow_loops > 0 && scarf_active_pct < min_sc_pct - 1e-6 {
            failures.push(format!(
                "盘 {plate_id}: 实切外墙隐形斜接缝生效比例仅 {scarf_active_pct:.1}% ({scarf_active_ow_loops}/{qualifying_ow_loops} 圈, 要求 >= {min_sc_pct:.1}%), 请检查 seam_slope_conditional / scarf_angle_threshold / filament_scarf_seam_type='all' / seam_slope_min_length"
            ));
        }
    }
    if pol.forbid_entire_loop_misuse && entire_loop_misuse_count > 0 {
        let sample_desc: Vec<String> = entire_loop_misuse_samples
            .iter()
            .take(3)
            .map(|s| {
                format!(
                    "L{}(Z={:.2},θ={:.1}°,P={:.1}mm,br/ov={})",
                    s.0, s.1, s.2, s.3, s.4
                )
            })
            .collect();
        failures.push(format!(
            "盘 {plate_id}: 检出 {entire_loop_misuse_count} 处整圈斜接缝 (entire_loop) 误用于含桥接/悬垂/锐角或短周长回路: {}",
            sample_desc.join(", ")
        ));
    }
    if scarf_slope_large_loop_count > 0 {
        if let Some(max_ang) = pol.max_scarf_slope_angle_deg
            && scarf_slope_angle_p90_deg > max_ang + 1e-4
        {
            let sample_desc: Vec<String> = scarf_slope_records
                .iter()
                .take(3)
                .map(|s| {
                    format!(
                        "L{}(H={:.2},P={:.1},L={:.2}mm,θ={:.3}°)",
                        s.0, s.2, s.3, s.4, s.5
                    )
                })
                .collect();
            failures.push(format!(
                "盘 {plate_id}: SC-10a 实切大周长环 (N={scarf_slope_large_loop_count}, P>={}mm) 斜接缝真实坡角 P90={scarf_slope_angle_p90_deg:.3}° (中位 {scarf_slope_angle_median_deg:.3}°, L_actual P10={scarf_actual_length_p10_mm:.2}/中位 {scarf_actual_length_median_mm:.2} mm) > 上限 {max_ang:.2}° (斜坡过陡易在哑光/CF外壁起毛刺): {}",
                pol.scarf_slope_min_perimeter_mm,
                sample_desc.join(", ")
            ));
        }
        if let (Some(exp_len), Some(min_ratio)) = (
            pol.expected_scarf_length_mm,
            pol.min_scarf_actual_length_ratio,
        ) && exp_len > 0.0
        {
            let min_len_allowed = min_ratio * exp_len;
            if scarf_actual_length_p10_mm < min_len_allowed - 0.15 {
                let sample_desc: Vec<String> = scarf_slope_records
                    .iter()
                    .take(3)
                    .map(|s| {
                        format!(
                            "L{}(H={:.2},P={:.1},L={:.2}mm,θ={:.3}°)",
                            s.0, s.2, s.3, s.4, s.5
                        )
                    })
                    .collect();
                failures.push(format!(
                    "盘 {plate_id}: SC-10b 实切大周长环 (N={scarf_slope_large_loop_count}, P>={}mm) 斜接缝真实上升弧长 P10={scarf_actual_length_p10_mm:.2} mm (中位 {scarf_actual_length_median_mm:.2} mm) < 声明目标 {exp_len} mm × {min_ratio:.2} ({min_len_allowed:.2} mm, 疑似 seam_slope_min_length 或覆写静默截短): {}",
                    pol.scarf_slope_min_perimeter_mm,
                    sample_desc.join(", ")
                ));
            }
        }
    }

    let passed = failures.is_empty();
    let short_layer_count = reported_short_layers.len();
    GcodeGeometryReport {
        layer_count,
        seam_point_count,
        seam_points_sample,
        seam_violations,
        seam_violation_count,
        min_layer_time_s: min_lt,
        worst_layer_time_layer: worst_layer,
        short_layer_count,
        short_layer_indices: reported_short_layers.into_iter().take(64).collect(),
        layer_times_s: layer_times,
        mid_air_checked: run_mid_air,
        mid_air_segment_count: mid_air_samples.len(),
        mid_air_length_mm: round_ndigits(mid_air_len_total, 1000.0),
        mid_air_extrusion_mm: round_ndigits(mid_air_e_total, 10000.0),
        mid_air_samples,
        total_travel_mm: round_ndigits(total_travel_mm, 100.0),
        unhopped_outer_wall_crossings: unhopped_crossings,
        unhopped_solid_surface_scrapes: unhopped_solid_scrapes,
        unhopped_solid_scrape_length_mm: round_ndigits(unhopped_solid_scrape_len, 100.0),
        slope_prefix_solid_scrapes,
        slope_prefix_solid_scrape_length_mm: round_ndigits(slope_prefix_solid_scrape_len, 100.0),
        unhopped_long_travel_count: unhopped_long_travels,
        failures,
        passed,
        qualifying_outer_wall_loops: qualifying_ow_loops,
        scarf_active_outer_loops: scarf_active_ow_loops,
        scarf_active_outer_loop_pct: round_ndigits(scarf_active_pct, 100.0),
        wipe_active_outer_loops: wipe_active_ow_loops,
        wipe_active_outer_loop_pct: round_ndigits(wipe_active_pct, 100.0),
        corner_tucked_outer_loops: corner_tucked_ow_loops,
        scarf_required_outer_loops: scarf_required_ow_loops,
        scarf_required_active_outer_loops: scarf_required_active_ow_loops,
        scarf_required_active_pct: round_ndigits(scarf_required_active_pct, 100.0),
        pseudo_corner_tuck_loops,
        qualifying_inner_wall_loops: qualifying_iw_loops,
        scarf_active_inner_wall_loops: scarf_active_iw_loops,
        inner_wall_scarf_active_pct: round_ndigits(inner_wall_scarf_active_pct, 100.0),
        outer_scarf_median_step_mm,
        outer_scarf_p10_step_mm,
        outer_scarf_straight_median_step_mm,
        outer_scarf_straight_step_count,
        entire_loop_misuse_count,
        entire_loop_misuse_samples,
        concave_hole_count,
        concave_holes: concave_hole_records,
        scarf_slope_large_loop_count,
        scarf_actual_length_p10_mm,
        scarf_actual_length_median_mm,
        scarf_slope_angle_median_deg,
        scarf_slope_angle_p90_deg,
        scarf_slope_worst_samples: scarf_slope_records,
        scarf_mid_shock_count,
        scarf_mid_severe_shock_count,
        scarf_mid_shock_samples,
    }
}
