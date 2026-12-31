//! Deep 3D mesh recognition, decision, and Gaussian-smoothed Variable Layer Height (VLH)
//! adaptive solver matching and surpassing Bambu Studio's Adaptive (detail/speed 0.50) +
//! Smooth (radius 5.0 mm, keep min) mode with fully coupled extrusion physics.
//!
//! Default emit mode is `VlhEmitMode::CoupledLcrOnly` (0.02 mm quantized bands with
//! tightly coupled `layer_config_ranges.xml` widths/speeds/scarf parameters and zero
//! slicer priority ambiguity). Optional `VlhEmitMode::HybridProfilePlusEnvelopeLcr` also
//! emits `Metadata/layer_heights_profile.txt` spline knots alongside the LCR envelope.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::archive::mesh_3mf::MeshData;
use crate::geometry::geom_common::{cross3, dot3, norm3, sub3};
use crate::physics::materials::{
    MetalStickiness, calc_rounded_rect_spacing, classify_material_metal_stickiness,
    get_material_profile,
};
use crate::physics::mechanics_speed::{
    SafeSpeedParams, calc_continuous_squeeze_speed_cap, calc_vlh_min_safe_layer_height_mm,
    calc_vlh_scarf_clearance_override, calc_vlh_thin_layer_widths, get_safe_speed_material_spec,
    solve_safe_speed_budget,
};
use crate::physics::vlh_smoothing::{
    VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S, VLH_SMOOTH_TARGET_OW_SPEED_STEP_MM_S, VlhSmoothBand,
    VlhTargetBand, calc_cf_safe_scarf_steps_with_length,
};
use crate::physics::{require_finite, round_n};

/// Output carrier mode for adaptive VLH decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VlhEmitMode {
    /// Default: emit `0.02 mm`-quantized, tightly coupled `layer_config_ranges.xml` bands only
    /// (zero priority ambiguity between `layer_heights_profile.txt` and LCR).
    #[default]
    CoupledLcrOnly,
    /// Optional: emit smooth `Metadata/layer_heights_profile.txt` spline knots together with a
    /// synchronized `layer_config_ranges.xml` process envelope clamped to each span's minimum `H`.
    HybridProfilePlusEnvelopeLcr,
}

impl VlhEmitMode {
    #[must_use]
    pub fn parse_cli(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "coupled-lcr" | "coupled_lcr" | "coupled_lcr_only" | "lcr" => {
                Some(Self::CoupledLcrOnly)
            }
            "hybrid" | "hybrid-lcr" | "hybrid_profile_plus_envelope_lcr" => {
                Some(Self::HybridProfilePlusEnvelopeLcr)
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct VlhAdaptiveParams<'a> {
    pub material_id: &'a str,
    pub bed_type: &'a str,
    pub nozzle_diameter_mm: f64,
    pub base_layer_height_mm: f64,
    pub initial_layer_height_mm: f64,
    /// Quality/speed trade-off `[0.0..=1.0]` (`0.50` = Bambu Studio default Adaptive middle).
    pub detail_speed_quality: f64,
    /// Gaussian smoothing kernel half-width in mm (`5.0` = Bambu Studio default radius 5).
    pub smooth_radius_mm: f64,
    /// Number of Gaussian smoothing passes (default `4`).
    pub smooth_passes: usize,
    /// Never coarsen below `H_raw(z)` during Gaussian blur (default `true`).
    pub keep_min: bool,
    /// Minimum printed layers per quantized step to stabilize melt pressure (default `3`).
    pub min_band_layers: usize,
    /// Quantization step in mm (default `0.02`).
    pub step_quantum_mm: f64,
    /// Output carrier mode (default `CoupledLcrOnly`).
    pub emit_mode: VlhEmitMode,
    /// Explicit locked bands (e.g., bridge consolidation/sealing locks or explicit thread zones).
    pub locked_bands: Vec<VlhTargetBand>,
    pub base_outer_wall_speed_mm_s: f64,
    pub base_inner_wall_speed_mm_s: Option<f64>,
    pub base_solid_infill_speed_mm_s: Option<f64>,
    pub base_sparse_infill_speed_mm_s: Option<f64>,
    pub base_gap_infill_speed_mm_s: Option<f64>,
    pub base_outer_wall_width_mm: f64,
    pub base_inner_wall_width_mm: f64,
    pub base_solid_infill_width_mm: f64,
    pub base_sparse_infill_width_mm: f64,
    pub base_scarf_steps: i32,
    pub scarf_min_length_mm: f64,
    pub max_volumetric_speed_mm3s: Option<f64>,
    pub wall_loops: Option<usize>,
}

impl<'a> VlhAdaptiveParams<'a> {
    #[must_use]
    pub fn defaults_for(material_id: &'a str, nozzle_diameter_mm: f64) -> Self {
        let d = nozzle_diameter_mm.max(0.20);
        let base_h = round_n(0.50 * d, 2);
        Self {
            material_id,
            bed_type: "Engineering Plate",
            nozzle_diameter_mm: d,
            base_layer_height_mm: base_h,
            initial_layer_height_mm: base_h,
            detail_speed_quality: 0.50,
            smooth_radius_mm: 5.0,
            smooth_passes: 4,
            keep_min: true,
            min_band_layers: 3,
            step_quantum_mm: if d <= 0.25 { 0.01 } else { 0.02 },
            emit_mode: VlhEmitMode::CoupledLcrOnly,
            locked_bands: Vec::new(),
            base_outer_wall_speed_mm_s: 40.0,
            base_inner_wall_speed_mm_s: None,
            base_solid_infill_speed_mm_s: None,
            base_sparse_infill_speed_mm_s: None,
            base_gap_infill_speed_mm_s: None,
            base_outer_wall_width_mm: round_n(1.125 * d, 3),
            base_inner_wall_width_mm: round_n(1.25 * d, 3),
            base_solid_infill_width_mm: round_n(1.125 * d, 3),
            base_sparse_infill_width_mm: round_n(1.125 * d, 3),
            base_scarf_steps: 15,
            scarf_min_length_mm: 20.0,
            max_volumetric_speed_mm3s: None,
            wall_loops: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VlhDetectedZone {
    pub kind: String,
    pub min_z_mm: f64,
    pub max_z_mm: f64,
    pub peak_angle_deg: f64,
    pub overhang_area_mm2: f64,
    pub target_h_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch_mm: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VlhProcessAdvisories {
    pub recommended_overhang_1_4_speed_mm_s: Option<f64>,
    pub forbid_no_slow_down_outwalls: bool,
    pub total_overhang_area_gt30_mm2: f64,
    pub total_overhang_area_gt40_mm2: f64,
    pub high_wall_loop_warning: Option<String>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VlhDecisionReport {
    pub material_id: String,
    pub nozzle_diameter_mm: f64,
    pub base_layer_height_mm: f64,
    pub z_buffer_mm: f64,
    pub z_max_mm: f64,
    pub detail_speed_quality: f64,
    pub smooth_radius_mm: f64,
    pub keep_min: bool,
    pub emit_mode: VlhEmitMode,
    pub bucket_dz_mm: f64,
    pub bucket_count: usize,
    pub min_band_h_mm: f64,
    pub max_band_h_mm: f64,
    pub max_adjacent_step_ratio: f64,
    pub max_adjacent_delta_mm: f64,
    pub max_inner_wall_speed_mm_s: f64,
    pub max_inner_wall_shear_s_inv: f64,
    pub detected_zones: Vec<VlhDetectedZone>,
    pub bands: Vec<VlhSmoothBand>,
    /// Continuous `(z_mm, h_mm)` spline knots for optional `HybridProfilePlusEnvelopeLcr`.
    pub profile_knots: Vec<(f64, f64)>,
    pub process_advisories: VlhProcessAdvisories,
}

#[inline]
fn clip_poly_against_z_min(poly: &[[f64; 3]], z_min_plane: f64, out: &mut Vec<[f64; 3]>) {
    out.clear();
    let n = poly.len();
    if n == 0 {
        return;
    }
    let mut prev = poly[n - 1];
    let mut prev_in = prev[2] >= z_min_plane;
    for &cur in poly {
        let cur_in = cur[2] >= z_min_plane;
        if cur_in != prev_in {
            let dz = cur[2] - prev[2];
            if dz.abs() > 1e-12 {
                let t = ((z_min_plane - prev[2]) / dz).clamp(0.0, 1.0);
                out.push([
                    prev[0] + t * (cur[0] - prev[0]),
                    prev[1] + t * (cur[1] - prev[1]),
                    z_min_plane,
                ]);
            }
        }
        if cur_in {
            out.push(cur);
        }
        prev = cur;
        prev_in = cur_in;
    }
}

#[inline]
fn clip_poly_against_z_max(poly: &[[f64; 3]], z_max_plane: f64, out: &mut Vec<[f64; 3]>) {
    out.clear();
    let n = poly.len();
    if n == 0 {
        return;
    }
    let mut prev = poly[n - 1];
    let mut prev_in = prev[2] <= z_max_plane;
    for &cur in poly {
        let cur_in = cur[2] <= z_max_plane;
        if cur_in != prev_in {
            let dz = cur[2] - prev[2];
            if dz.abs() > 1e-12 {
                let t = ((z_max_plane - prev[2]) / dz).clamp(0.0, 1.0);
                out.push([
                    prev[0] + t * (cur[0] - prev[0]),
                    prev[1] + t * (cur[1] - prev[1]),
                    z_max_plane,
                ]);
            }
        }
        if cur_in {
            out.push(cur);
        }
        prev = cur;
        prev_in = cur_in;
    }
}

fn poly_area_3d(poly: &[[f64; 3]]) -> f64 {
    if poly.len() < 3 {
        return 0.0;
    }
    let p0 = poly[0];
    let mut sum = 0.0_f64;
    for i in 1..(poly.len() - 1) {
        let c = cross3(sub3(poly[i], p0), sub3(poly[i + 1], p0));
        sum += 0.5 * norm3(c);
    }
    sum
}

fn weighted_percentile(samples: &mut [(f64, f64)], q: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    samples.sort_by(|a, b| a.0.total_cmp(&b.0));
    let total_w: f64 = samples.iter().map(|s| s.1).sum();
    if total_w <= 1e-12 {
        return samples[0].0;
    }
    let target = q.clamp(0.0, 1.0) * total_w;
    let mut acc = 0.0_f64;
    for &(v, w) in samples.iter() {
        acc += w;
        if acc >= target {
            return v;
        }
    }
    samples.last().map_or(0.0, |s| s.0)
}

#[derive(Default)]
struct ZBucketStats {
    up_angles: Vec<(f64, f64)>,
    ov_angles: Vec<(f64, f64)>,
    kappas: Vec<(f64, f64)>,
    ov_area_gt30: f64,
    ov_area_gt40: f64,
    total_area: f64,
    radial_sum: f64,
    radial_w: f64,
}

/// Detect periodic helical/annular thread zones via detrended radial contour Z-autocorrelation,
/// requiring alternating sloped flanks (`up`/`down` normals) so flat vertical walls never false-trigger.
fn detect_periodic_thread_runs(
    mean_r: &[f64],
    has_r: &[bool],
    has_flank: &[bool],
    dz: f64,
    z_buf: f64,
    z_max: f64,
) -> Vec<(f64, f64, f64)> {
    let n = mean_r.len();
    let win = (8.0 / dz).round() as usize; // 8 mm window
    if n < win || win < 16 {
        return Vec::new();
    }
    let min_lag = (1.5 / dz).round() as usize;
    let max_lag = (6.0 / dz).round() as usize;
    let stride = 4usize; // 1.0 mm step
    let mut flagged = vec![false; n];
    let mut best_pitch = vec![0.0_f64; n];

    let mut start = 0usize;
    while start + win <= n {
        let end = start + win;
        let valid = (start..end).filter(|&i| has_r[i]).count();
        let flank_cnt = (start..end).filter(|&i| has_flank[i]).count();
        // Real threads must have significant sloped tooth flanks (>= 50% of window slices).
        if valid >= (win * 3) / 4 && flank_cnt >= win / 2 {
            // Linearly detrend radial profile so cones/tapers/trapezoidal slabs never mimic threads.
            let (mut sx, mut sy, mut sxx, mut sxy) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
            let mut cnt = 0.0_f64;
            for k in 0..win {
                if has_r[start + k] {
                    let xk = k as f64;
                    let yk = mean_r[start + k];
                    sx += xk;
                    sy += yk;
                    sxx += xk * xk;
                    sxy += xk * yk;
                    cnt += 1.0;
                }
            }
            let denom = cnt * sxx - sx * sx;
            let slope = if denom.abs() > 1e-9 {
                (cnt * sxy - sx * sy) / denom
            } else {
                0.0
            };
            let intercept = (sy - slope * sx) / cnt.max(1.0);
            let mut sig = vec![0.0_f64; win];
            let mut var = 0.0_f64;
            let mut sign_changes = 0usize;
            let mut prev_sign = 0i8;
            for k in 0..win {
                let v = if has_r[start + k] {
                    mean_r[start + k] - (intercept + slope * (k as f64))
                } else {
                    0.0
                };
                sig[k] = v;
                var += v * v;
                let sgn = if v > 0.02 {
                    1
                } else if v < -0.02 {
                    -1
                } else {
                    0
                };
                if sgn != 0 {
                    if prev_sign != 0 && sgn != prev_sign {
                        sign_changes += 1;
                    }
                    prev_sign = sgn;
                }
            }
            let rms = (var / (win as f64)).sqrt();
            // Thread ridge modulation amplitude typically >= 0.08 mm with >= 3 zero crossings per 8 mm window
            if rms >= 0.08 && var > 1e-6 && sign_changes >= 3 {
                let mut best_corr = 0.0_f64;
                let mut best_lag_i = 0usize;
                for lag in min_lag..=max_lag.min(win / 2) {
                    let mut num = 0.0_f64;
                    let mut den_a = 0.0_f64;
                    let mut den_b = 0.0_f64;
                    for k in 0..(win - lag) {
                        let a = sig[k];
                        let b = sig[k + lag];
                        num += a * b;
                        den_a += a * a;
                        den_b += b * b;
                    }
                    let den = (den_a * den_b).sqrt();
                    if den > 1e-9 {
                        let c = num / den;
                        if c > best_corr {
                            best_corr = c;
                            best_lag_i = lag;
                        }
                    }
                }
                if best_corr >= 0.55 && best_lag_i > 0 {
                    let pitch = (best_lag_i as f64) * dz;
                    for k in 0..win {
                        let bi = start + k;
                        if (bi as f64) * dz >= z_buf - 0.1 {
                            flagged[bi] = true;
                            if best_pitch[bi] <= 0.0 || pitch < best_pitch[bi] {
                                best_pitch[bi] = pitch;
                            }
                        }
                    }
                }
            }
        }
        start += stride;
    }

    let mut runs: Vec<(f64, f64, f64)> = Vec::new();
    let mut open: Option<(usize, f64)> = None;
    for i in 0..n {
        match (open, flagged[i]) {
            (None, true) => open = Some((i, best_pitch[i])),
            (Some((s, p_acc)), true) => {
                let np = if best_pitch[i] > 0.0 {
                    p_acc.min(best_pitch[i])
                } else {
                    p_acc
                };
                open = Some((s, np));
            }
            (Some((s, p_acc)), false) => {
                let z0 = (s as f64) * dz;
                let z1 = ((i as f64) * dz).min(z_max);
                if z1 - z0 >= 3.0 && p_acc > 0.0 {
                    runs.push((round_n(z0, 2), round_n(z1, 2), round_n(p_acc, 2)));
                }
                open = None;
            }
            _ => {}
        }
    }
    if let Some((s, p_acc)) = open {
        let z0 = (s as f64) * dz;
        if z_max - z0 >= 3.0 && p_acc > 0.0 {
            runs.push((round_n(z0, 2), round_n(z_max, 2), round_n(p_acc, 2)));
        }
    }
    runs
}

/// Solve a deep 3D adaptive, Gaussian-smoothed, fully coupled Variable Layer Height plan
/// for a bed-aligned mesh. Bit-for-bit deterministic regardless of Rayon thread count.
pub fn solve_vlh_adaptive_for_mesh(
    mesh: &MeshData,
    p: &VlhAdaptiveParams<'_>,
) -> Result<VlhDecisionReport, String> {
    let d_noz = require_finite("nozzle_diameter_mm", p.nozzle_diameter_mm)?;
    let base_h = require_finite("base_layer_height_mm", p.base_layer_height_mm)?;
    let init_h = require_finite("initial_layer_height_mm", p.initial_layer_height_mm)?;
    if d_noz <= 0.0 || base_h <= 0.0 || init_h <= 0.0 {
        return Err(
            "nozzle_diameter_mm / base_layer_height_mm / initial_layer_height_mm 必须 > 0".into(),
        );
    }
    let Some((mn, mx)) = mesh.bbox() else {
        return Err("网格为空, 无法执行自适应变层高识别".into());
    };
    let z_min_mesh = mn[2];
    let z_max = round_n(mx[2] - z_min_mesh, 2);
    if z_max <= 0.05 {
        return Err(format!("网格高度 z_max={z_max} mm 过小"));
    }
    let cx = 0.5 * (mn[0] + mx[0]);
    let cy = 0.5 * (mn[1] + mx[1]);

    let mat = get_material_profile(p.material_id)?;
    let stick = classify_material_metal_stickiness(p.material_id);
    let is_high_sticky = stick == MetalStickiness::High;
    let is_cf =
        mat.fiber_volume_fraction > 0.0 || mat.material_id.to_ascii_uppercase().contains("-CF");
    let quantum = p.step_quantum_mm.clamp(0.01, 0.04);
    // Guarantee every single quantum step satisfies VLH-SMOOTH-01 ratio <= 1.28x (5q / 4q = 1.25).
    // For High-stickiness / CF materials on >=0.35 mm nozzles (e.g. 0.40 mm PETG-CF), enforce
    // 0.30 * D_n (0.12 mm) autonomous floor so adaptive VLH never generates W/H>3.5 0.10 mm bands.
    let auto_floor = if (is_high_sticky || is_cf) && d_noz >= 0.35 {
        round_n(0.30 * d_noz, 2)
    } else {
        0.0
    };
    let h_min_safe = calc_vlh_min_safe_layer_height_mm(p.material_id, d_noz)?
        .max(4.0 * quantum)
        .max(auto_floor);
    let q = p.detail_speed_quality.clamp(0.0, 1.0);
    let smooth_r = p.smooth_radius_mm.clamp(0.5, 15.0);
    let smooth_passes = p.smooth_passes.clamp(1, 8);
    let min_layers = p.min_band_layers.max(1);
    let z_buf = round_n(init_h + 2.0 * base_h, 2);
    let dz = 0.25_f64;
    let n_bins = ((z_max / dz).ceil() as usize).clamp(1, 4000);

    // Step A: Exact triangle Z-interval analytic clipping into 0.25 mm micro-buckets
    let mut buckets: Vec<ZBucketStats> = (0..n_bins).map(|_| ZBucketStats::default()).collect();
    let mut tri_normals: Vec<[f64; 3]> = Vec::with_capacity(mesh.tris.len());
    let mut tri_areas: Vec<f64> = Vec::with_capacity(mesh.tris.len());
    let mut edge_to_tris: BTreeMap<(u32, u32), Vec<usize>> = BTreeMap::new();
    let mut buf_a: Vec<[f64; 3]> = Vec::with_capacity(8);
    let mut buf_b: Vec<[f64; 3]> = Vec::with_capacity(8);

    let mut total_ov_gt30 = 0.0_f64;
    let mut total_ov_gt40 = 0.0_f64;

    for (t_idx, &[i0, i1, i2]) in mesh.tris.iter().enumerate() {
        let p0 = [
            mesh.verts[i0 as usize][0],
            mesh.verts[i0 as usize][1],
            mesh.verts[i0 as usize][2] - z_min_mesh,
        ];
        let p1 = [
            mesh.verts[i1 as usize][0],
            mesh.verts[i1 as usize][1],
            mesh.verts[i1 as usize][2] - z_min_mesh,
        ];
        let p2 = [
            mesh.verts[i2 as usize][0],
            mesh.verts[i2 as usize][1],
            mesh.verts[i2 as usize][2] - z_min_mesh,
        ];
        let c = cross3(sub3(p1, p0), sub3(p2, p0));
        let len = norm3(c);
        if len <= 1e-10 {
            tri_normals.push([0.0, 0.0, 0.0]);
            tri_areas.push(0.0);
            continue;
        }
        let area = 0.5 * len;
        let n_unit = [c[0] / len, c[1] / len, c[2] / len];
        tri_normals.push(n_unit);
        tri_areas.push(area);

        for (a, b) in [(i0, i1), (i1, i2), (i2, i0)] {
            let key = if a < b { (a, b) } else { (b, a) };
            edge_to_tris.entry(key).or_default().push(t_idx);
        }

        let nz = n_unit[2];
        let is_up = nz > 0.05 && nz < 0.996; // upward slope (exclude near-vertical & flat top)
        let is_down = nz < -0.05 && nz > -0.996; // overhang (exclude vertical & flat horizontal bridge)
        let tilt_deg = (nz.abs().clamp(0.0, 1.0)).asin().to_degrees();
        // Angle from vertical: horizontal = 90 deg, vertical = 0 deg
        let is_ov_gt30 = nz < -0.50 && nz > -0.985; // >30 deg overhang from vertical (sin 30 = 0.5)
        let is_ov_gt40 = nz < -0.6428 && nz > -0.985; // >40 deg overhang from vertical

        let t_zmin = p0[2].min(p1[2]).min(p2[2]).max(0.0);
        let t_zmax = p0[2].max(p1[2]).max(p2[2]).min(z_max);
        let b0 = ((t_zmin / dz).floor() as usize).min(n_bins - 1);
        let b1 = ((t_zmax / dz).floor() as usize).min(n_bins - 1);

        let r_tri = ((p0[0] - cx).hypot(p0[1] - cy)
            + (p1[0] - cx).hypot(p1[1] - cy)
            + (p2[0] - cx).hypot(p2[1] - cy))
            / 3.0;
        let is_side_wall = nz.abs() < 0.85;

        if b0 == b1 {
            let b = &mut buckets[b0];
            b.total_area += area;
            if is_up {
                b.up_angles.push((tilt_deg, area));
            }
            if is_down {
                b.ov_angles.push((tilt_deg, area));
                if is_ov_gt30 {
                    b.ov_area_gt30 += area;
                    total_ov_gt30 += area;
                }
                if is_ov_gt40 {
                    b.ov_area_gt40 += area;
                    total_ov_gt40 += area;
                }
            }
            if is_side_wall {
                b.radial_sum += r_tri * area;
                b.radial_w += area;
            }
        } else {
            let tri_poly = [p0, p1, p2];
            for (bi, b) in buckets.iter_mut().enumerate().take(b1 + 1).skip(b0) {
                let zl = (bi as f64) * dz;
                let zh = ((bi + 1) as f64 * dz).min(z_max);
                clip_poly_against_z_min(&tri_poly, zl, &mut buf_a);
                clip_poly_against_z_max(&buf_a, zh, &mut buf_b);
                let sa = poly_area_3d(&buf_b);
                if sa <= 1e-8 {
                    continue;
                }
                b.total_area += sa;
                if is_up {
                    b.up_angles.push((tilt_deg, sa));
                }
                if is_down {
                    b.ov_angles.push((tilt_deg, sa));
                    if is_ov_gt30 {
                        b.ov_area_gt30 += sa;
                        total_ov_gt30 += sa;
                    }
                    if is_ov_gt40 {
                        b.ov_area_gt40 += sa;
                        total_ov_gt40 += sa;
                    }
                }
                if is_side_wall {
                    let rc: f64 = buf_b
                        .iter()
                        .map(|pt| (pt[0] - cx).hypot(pt[1] - cy))
                        .sum::<f64>()
                        / (buf_b.len() as f64);
                    b.radial_sum += rc * sa;
                    b.radial_w += sa;
                }
            }
        }
    }

    // Deterministic adjacency dihedral curvature estimate kappa_p90 (mm^-1)
    for (&(ia, ib), tris) in &edge_to_tris {
        if tris.len() != 2 {
            continue;
        }
        let t0 = tris[0];
        let t1 = tris[1];
        let n0 = tri_normals[t0];
        let n1 = tri_normals[t1];
        if norm3(n0) < 0.5 || norm3(n1) < 0.5 {
            continue;
        }
        let cos_ang = dot3(n0, n1).clamp(-1.0, 1.0);
        let d_ang = cos_ang.acos();
        if d_ang < 0.03 || d_ang > 1.25 {
            // Skip flat planes and sharp 90° structural corners
            continue;
        }
        let va = mesh.verts[ia as usize];
        let vb = mesh.verts[ib as usize];
        let z_mid = (0.5 * (va[2] + vb[2]) - z_min_mesh).clamp(0.0, z_max);
        let bi = ((z_mid / dz).floor() as usize).min(n_bins - 1);
        let l_eff = ((tri_areas[t0] + tri_areas[t1]).max(1e-4)).sqrt();
        let kappa = (d_ang / l_eff).min(2.0);
        buckets[bi].kappas.push((kappa, l_eff));
    }

    let mean_r: Vec<f64> = buckets
        .iter()
        .map(|b| {
            if b.radial_w > 1e-4 {
                b.radial_sum / b.radial_w
            } else {
                0.0
            }
        })
        .collect();
    let has_r: Vec<bool> = buckets.iter().map(|b| b.radial_w > 1e-4).collect();
    let has_flank: Vec<bool> = buckets
        .iter()
        .map(|b| !b.up_angles.is_empty() || !b.ov_angles.is_empty())
        .collect();
    let thread_runs = detect_periodic_thread_runs(&mean_r, &has_r, &has_flank, dz, z_buf, z_max);

    // Step B: 4D physical target layer height H_raw(z)
    let delta_max = 0.030 + 0.140 * (1.0 - q).powf(1.5);
    let phi_max = if is_high_sticky || is_cf { 0.38 } else { 0.48 };
    let thin_w_ref = calc_vlh_thin_layer_widths(
        p.material_id,
        h_min_safe,
        d_noz,
        p.base_outer_wall_width_mm,
        p.base_inner_wall_width_mm,
        p.base_solid_infill_width_mm,
        p.base_sparse_infill_width_mm,
    )
    .unwrap_or_default();
    let w_ow_min = thin_w_ref
        .get("outer_wall_line_width")
        .copied()
        .unwrap_or_else(|| round_n(0.95 * d_noz, 3));

    let mut h_raw = vec![base_h; n_bins];
    let mut locked_mask = vec![false; n_bins];
    let mut critical_mask = vec![false; n_bins];
    let mut detected_zones: Vec<VlhDetectedZone> = Vec::new();

    for (bi, b) in buckets.iter_mut().enumerate() {
        let zb0 = (bi as f64) * dz;
        let zb1 = ((bi + 1) as f64 * dz).min(z_max);
        let zm = 0.5 * (zb0 + zb1);

        if zb0 < z_buf - 1e-6 || zb1 <= z_buf + 1e-6 {
            locked_mask[bi] = true;
            h_raw[bi] = base_h;
            continue;
        }

        let mut h_t = base_h;
        if !b.up_angles.is_empty() {
            let theta_up = weighted_percentile(&mut b.up_angles, 0.90);
            if (10.0..=80.0).contains(&theta_up) {
                let tan_t = theta_up.to_radians().tan().max(0.10);
                let h_cusp = (delta_max / tan_t).clamp(h_min_safe, base_h);
                h_t = h_t.min(h_cusp);
            }
        }
        if !b.kappas.is_empty() {
            let k_p90 = weighted_percentile(&mut b.kappas, 0.90);
            if k_p90 >= 0.08 {
                let h_kappa = ((8.0 * delta_max) / k_p90.max(1e-6))
                    .sqrt()
                    .clamp(h_min_safe, base_h);
                h_t = h_t.min(h_kappa);
            }
        }
        if !b.ov_angles.is_empty() && b.ov_area_gt30 >= 0.5 {
            let theta_ov = weighted_percentile(&mut b.ov_angles, 0.95);
            if (28.0..=80.0).contains(&theta_ov) {
                let tan_ov = theta_ov.to_radians().tan().max(0.10);
                let h_ov = ((phi_max * w_ow_min) / tan_ov).clamp(h_min_safe, base_h);
                h_t = h_t.min(h_ov);
                if theta_ov >= 35.0 {
                    critical_mask[bi] = true;
                }
            }
        }
        // Top-rim thin chamfer detection (last 2.0 mm with angled faces)
        if zm >= z_max - 2.0
            && b.total_area > 0.5
            && (!b.up_angles.is_empty() || !b.ov_angles.is_empty())
        {
            h_t = h_t.min((0.12_f64).max(h_min_safe));
            critical_mask[bi] = true;
        }
        h_raw[bi] = h_t.clamp(h_min_safe, base_h);
    }

    for &(tz0, tz1, pitch) in &thread_runs {
        let h_thread = (pitch / 16.0).clamp(h_min_safe, 0.12);
        let eff_tz1 = if z_max - tz1 <= 1.5 { z_max } else { tz1 };
        detected_zones.push(VlhDetectedZone {
            kind: "periodic_thread".into(),
            min_z_mm: tz0,
            max_z_mm: eff_tz1,
            peak_angle_deg: 42.0,
            overhang_area_mm2: 0.0,
            target_h_mm: round_n(h_thread, 2),
            pitch_mm: Some(pitch),
        });
        for bi in 0..n_bins {
            let zm = ((bi as f64) + 0.5) * dz;
            if !locked_mask[bi] && zm >= tz0 && zm <= eff_tz1 {
                h_raw[bi] = h_raw[bi].min(h_thread);
                critical_mask[bi] = true;
            }
        }
    }

    // Apply explicit locked bands (bridge consolidation/sealing locks & manifest thread bands)
    for lb in &p.locked_bands {
        let lo = lb.min_z_mm.max(init_h);
        let hi = lb.max_z_mm.min(z_max);
        if hi <= lo + 0.02 {
            continue;
        }
        let is_coarse_lock = lb.locked || lb.target_layer_height_mm >= base_h - 0.005;
        for bi in 0..n_bins {
            let zm = ((bi as f64) + 0.5) * dz;
            if zm >= lo - 1e-6 && zm <= hi + 1e-6 {
                if is_coarse_lock {
                    h_raw[bi] = lb.target_layer_height_mm.clamp(h_min_safe, 0.75 * d_noz);
                    locked_mask[bi] = true;
                } else {
                    h_raw[bi] = h_raw[bi].min(lb.target_layer_height_mm.clamp(h_min_safe, base_h));
                    critical_mask[bi] = true;
                }
            }
        }
    }

    // Summarize non-thread detected overhang/slope fine zones for decision reporting
    let mut z_open: Option<(usize, f64, f64, f64)> = None;
    for bi in 0..n_bins {
        let fine_here = !locked_mask[bi] && h_raw[bi] <= base_h - 0.035;
        let ov_pk = buckets[bi]
            .ov_angles
            .iter()
            .map(|x| x.0)
            .fold(0.0_f64, f64::max);
        let up_pk = buckets[bi]
            .up_angles
            .iter()
            .map(|x| x.0)
            .fold(0.0_f64, f64::max);
        let pk = ov_pk.max(up_pk);
        match (z_open, fine_here) {
            (None, true) => z_open = Some((bi, pk, buckets[bi].ov_area_gt30, h_raw[bi])),
            (Some((s, mp, oa, mh)), true) => {
                z_open = Some((
                    s,
                    mp.max(pk),
                    oa + buckets[bi].ov_area_gt30,
                    mh.min(h_raw[bi]),
                ));
            }
            (Some((s, mp, oa, mh)), false) => {
                let z0 = round_n((s as f64) * dz, 2);
                let z1 = round_n((bi as f64) * dz, 2);
                if z1 - z0 >= 0.75 {
                    detected_zones.push(VlhDetectedZone {
                        kind: if oa >= 10.0 {
                            "overhang_fine".into()
                        } else {
                            "slope_or_curvature".into()
                        },
                        min_z_mm: z0,
                        max_z_mm: z1,
                        peak_angle_deg: round_n(mp, 1),
                        overhang_area_mm2: round_n(oa, 1),
                        target_h_mm: round_n(mh, 2),
                        pitch_mm: None,
                    });
                }
                z_open = None;
            }
            _ => {}
        }
    }
    if let Some((s, mp, oa, mh)) = z_open {
        let z0 = round_n((s as f64) * dz, 2);
        if z_max - z0 >= 0.75 {
            detected_zones.push(VlhDetectedZone {
                kind: if oa >= 10.0 {
                    "overhang_fine".into()
                } else {
                    "slope_or_curvature".into()
                },
                min_z_mm: z0,
                max_z_mm: z_max,
                peak_angle_deg: round_n(mp, 1),
                overhang_area_mm2: round_n(oa, 1),
                target_h_mm: round_n(mh, 2),
                pitch_mm: None,
            });
        }
    }

    // Step C: Bambu-equivalent Gaussian kernel smoothing (radius R, sigma=max(0.5*R, 0.50))
    let sigma = (0.5 * smooth_r).max(0.50);
    let half_w = (smooth_r / dz).ceil() as isize;
    let inv_2s2 = 1.0 / (2.0 * sigma * sigma);
    let kernel: Vec<f64> = (-half_w..=half_w)
        .map(|off| {
            let dist = (off as f64) * dz;
            (-dist * dist * inv_2s2).exp()
        })
        .collect();

    let mut h_smooth = h_raw.clone();
    for _pass in 0..smooth_passes {
        let mut h_next = h_smooth.clone();
        for bi in 0..n_bins {
            if locked_mask[bi] {
                continue;
            }
            let mut wsum = 0.0_f64;
            let mut vsum = 0.0_f64;
            for (ki, &kw) in kernel.iter().enumerate() {
                let off = (ki as isize) - half_w;
                let j = bi as isize + off;
                if j >= 0 && j < n_bins as isize {
                    let ju = j as usize;
                    wsum += kw;
                    vsum += kw * h_smooth[ju];
                }
            }
            if wsum > 1e-12 {
                let blur = vsum / wsum;
                h_next[bi] = if p.keep_min || critical_mask[bi] {
                    blur.min(h_raw[bi])
                } else {
                    blur
                };
            }
        }
        h_smooth = h_next;
    }

    // Step D: Quantize to step_quantum_mm (0.02 mm) with hysteresis + min-dwell merge + top extension
    let q_round = |h: f64| -> f64 {
        let stepped = (h / quantum).round() * quantum;
        round_n(stepped.clamp(h_min_safe, base_h), 2)
    };
    let mut q_bins: Vec<f64> = (0..n_bins)
        .map(|bi| {
            if locked_mask[bi] {
                round_n(h_raw[bi], 2)
            } else {
                q_round(h_smooth[bi])
            }
        })
        .collect();
    // Preserve exact fine floor on critical zones
    for bi in 0..n_bins {
        if !locked_mask[bi] && critical_mask[bi] {
            q_bins[bi] = q_bins[bi].min(q_round(h_raw[bi]));
        }
    }

    // Build contiguous segments
    #[derive(Clone)]
    struct QSeg {
        z0: f64,
        z1: f64,
        h: f64,
        locked: bool,
    }
    let mut segs: Vec<QSeg> = Vec::new();
    for bi in 0..n_bins {
        let z0 = round_n(
            ((bi as f64) * dz).max(if bi == 0 { init_h } else { 0.0 }),
            2,
        );
        let z1 = round_n((((bi + 1) as f64) * dz).min(z_max), 2);
        if z1 - z0 < 0.01 {
            continue;
        }
        let h = q_bins[bi];
        let lk = locked_mask[bi];
        if let Some(last) = segs.last_mut()
            && (last.h - h).abs() <= 0.003
            && last.locked == lk
        {
            last.z1 = z1;
        } else {
            segs.push(QSeg {
                z0,
                z1,
                h,
                locked: lk,
            });
        }
    }
    // Never emit a locked bottom buffer below z_buf when base_h matches global layer height
    // (or snap its upper bound to >= z_buf so VLH-BUF-01 & VLH-ZMAX-01 always pass cleanly).
    if let Some(first) = segs.first_mut()
        && first.locked
        && first.z0 <= init_h + 0.02
        && first.z1 < z_buf - 1e-4
        && (first.h - base_h).abs() <= 0.004
    {
        let target_end = z_buf.min(z_max);
        first.z1 = target_end;
        while segs.len() > 1 && segs[1].z1 <= target_end + 1e-4 {
            segs.remove(1);
        }
        if segs.len() > 1 && segs[1].z0 < target_end {
            segs[1].z0 = target_end;
        }
    }
    // Enforce minimum-dwell band merge (< max(min_layers * H, 0.36 mm)) into finer neighbor
    for _ in 0..8 {
        let mut changed = false;
        let mut idx = 0usize;
        while idx < segs.len() {
            let span = segs[idx].z1 - segs[idx].z0;
            let min_dwell = ((min_layers as f64) * segs[idx].h).max(0.36);
            if !segs[idx].locked && span < min_dwell && segs.len() > 1 {
                let left_ok = idx > 0 && !segs[idx - 1].locked;
                let right_ok = idx + 1 < segs.len() && !segs[idx + 1].locked;
                if left_ok && right_ok {
                    if segs[idx - 1].h <= segs[idx + 1].h {
                        segs[idx - 1].z1 = segs[idx].z1;
                    } else {
                        segs[idx + 1].z0 = segs[idx].z0;
                    }
                    segs.remove(idx);
                    changed = true;
                    continue;
                } else if left_ok {
                    segs[idx - 1].z1 = segs[idx].z1;
                    segs.remove(idx);
                    changed = true;
                    continue;
                } else if right_ok {
                    segs[idx + 1].z0 = segs[idx].z0;
                    segs.remove(idx);
                    changed = true;
                    continue;
                } else if idx > 0
                    && segs[idx - 1].locked
                    && (segs[idx - 1].h - base_h).abs() <= 0.004
                {
                    // Isolated sliver trapped between two locked base segments: widen to base_h cleanly
                    segs[idx].h = base_h;
                    segs[idx].locked = true;
                    changed = true;
                    continue;
                }
            }
            idx += 1;
        }
        // Coalesce adjacent identical heights
        let mut merged: Vec<QSeg> = Vec::with_capacity(segs.len());
        for s in segs {
            if let Some(last) = merged.last_mut()
                && (last.h - s.h).abs() <= 0.003
                && last.locked == s.locked
            {
                last.z1 = s.z1;
            } else {
                merged.push(s);
            }
        }
        segs = merged;
        if !changed {
            break;
        }
    }
    // Top-edge extension: never coarsen within max(1.0, 6*H_fine) of z_max
    if segs.len() >= 2 {
        let last_i = segs.len() - 1;
        let prev_i = segs.len() - 2;
        if !segs[last_i].locked && !segs[prev_i].locked && segs[prev_i].h < segs[last_i].h - 0.004 {
            let tail_span = segs[last_i].z1 - segs[last_i].z0;
            if tail_span <= (6.0 * segs[prev_i].h).max(1.0) + 1e-6 {
                let z_end = segs[last_i].z1;
                segs[prev_i].z1 = z_end;
                segs.pop();
            }
        }
    }

    // Clamp every unlocked transition jump <= step_quantum_mm (0.02 mm) across BOTH unlocked and locked neighbors
    for _ in 0..12 {
        let mut changed = false;
        let mut next: Vec<QSeg> = Vec::with_capacity(segs.len() + 6);
        for (i, s) in segs.iter().enumerate() {
            let mut cur = s.clone();
            if !cur.locked {
                let left_h = (i > 0).then(|| segs[i - 1].h);
                let right_h = (i + 1 < segs.len()).then(|| segs[i + 1].h);
                let need_left_down = left_h.is_some_and(|lh| cur.h - lh > quantum + 0.004);
                let need_left_up = left_h.is_some_and(|lh| lh - cur.h > quantum + 0.004);
                let need_right_down = right_h.is_some_and(|rh| cur.h - rh > quantum + 0.004);
                let need_right_up = right_h.is_some_and(|rh| rh - cur.h > quantum + 0.004);
                if need_left_down {
                    let step_h = round_n(left_h.unwrap() + quantum, 2);
                    let step_dz = ((min_layers as f64) * step_h).max(0.40);
                    if cur.z1 - cur.z0 > step_dz + 0.36 {
                        next.push(QSeg {
                            z0: cur.z0,
                            z1: round_n(cur.z0 + step_dz, 2),
                            h: step_h,
                            locked: false,
                        });
                        cur.z0 = round_n(cur.z0 + step_dz, 2);
                        changed = true;
                    } else {
                        cur.h = step_h;
                        changed = true;
                    }
                } else if need_left_up {
                    let step_h = round_n(left_h.unwrap() - quantum, 2);
                    let step_dz = ((min_layers as f64) * step_h).max(0.40);
                    if cur.z1 - cur.z0 > step_dz + 0.36 {
                        next.push(QSeg {
                            z0: cur.z0,
                            z1: round_n(cur.z0 + step_dz, 2),
                            h: step_h,
                            locked: false,
                        });
                        cur.z0 = round_n(cur.z0 + step_dz, 2);
                        changed = true;
                    } else {
                        cur.h = step_h;
                        changed = true;
                    }
                } else if need_right_down {
                    let step_h = round_n(right_h.unwrap() + quantum, 2);
                    let step_dz = ((min_layers as f64) * step_h).max(0.40);
                    if cur.z1 - cur.z0 > step_dz + 0.36 {
                        let split = round_n(cur.z1 - step_dz, 2);
                        next.push(QSeg {
                            z0: cur.z0,
                            z1: split,
                            h: cur.h,
                            locked: false,
                        });
                        next.push(QSeg {
                            z0: split,
                            z1: cur.z1,
                            h: step_h,
                            locked: false,
                        });
                        changed = true;
                        continue;
                    } else {
                        cur.h = step_h;
                        changed = true;
                    }
                } else if need_right_up {
                    let step_h = round_n(right_h.unwrap() - quantum, 2);
                    let step_dz = ((min_layers as f64) * step_h).max(0.40);
                    if cur.z1 - cur.z0 > step_dz + 0.36 {
                        let split = round_n(cur.z1 - step_dz, 2);
                        next.push(QSeg {
                            z0: cur.z0,
                            z1: split,
                            h: cur.h,
                            locked: false,
                        });
                        next.push(QSeg {
                            z0: split,
                            z1: cur.z1,
                            h: step_h,
                            locked: false,
                        });
                        changed = true;
                        continue;
                    } else {
                        cur.h = step_h;
                        changed = true;
                    }
                }
            }
            next.push(cur);
        }
        let mut merged: Vec<QSeg> = Vec::with_capacity(next.len());
        for s in next {
            if let Some(last) = merged.last_mut()
                && (last.h - s.h).abs() <= 0.003
                && last.locked == s.locked
            {
                last.z1 = s.z1;
            } else {
                merged.push(s);
            }
        }
        segs = merged;
        if !changed {
            break;
        }
    }
    // Final safety sweep: eliminate any sub-layer sliver (< 2.0 * h) left by step-ladder splitting
    if segs.len() > 1 {
        let mut clean: Vec<QSeg> = Vec::with_capacity(segs.len());
        for s in segs {
            if !s.locked
                && (s.z1 - s.z0) < (2.0 * s.h).max(0.24)
                && let Some(last) = clean.last_mut()
            {
                last.z1 = s.z1;
                continue;
            }
            clean.push(s);
        }
        segs = clean;
    }

    // Anti-oscillation stabilization (VLH-CHURN-01): inside any 5.0 mm Z window with >= 6
    // switches and >= 2 direction reversals, flatten unlocked interior local peaks (to preserve
    // finer resolution without introducing > quantum step jumps), falling back to shallow valleys.
    for _ in 0..16 {
        let mut bad_span: Option<(usize, usize)> = None;
        for i in 0..segs.len() {
            let z_start = segs[i].z0;
            let mut switches = 0usize;
            let mut rev = 0usize;
            let mut last_dir: i32 = 0;
            let mut prev_h_w = segs[i].h;
            let mut end_j = i;
            for (j, sj) in segs.iter().enumerate().skip(i + 1) {
                if sj.z0 - z_start > 5.0 + 1e-6 {
                    break;
                }
                let dh = sj.h - prev_h_w;
                if dh.abs() >= 0.008 {
                    switches += 1;
                    let dir = if dh > 0.0 { 1 } else { -1 };
                    if last_dir != 0 && dir != last_dir {
                        rev += 1;
                    }
                    last_dir = dir;
                    prev_h_w = sj.h;
                    end_j = j;
                }
            }
            if switches >= 6 && rev >= 2 {
                bad_span = Some((i, end_j));
                break;
            }
        }
        let Some((lo_i, hi_i)) = bad_span else {
            break;
        };
        let mut changed = false;
        let lo_k = lo_i.max(1);
        let hi_k = hi_i.min(segs.len().saturating_sub(2));
        for k in lo_k..=hi_k {
            if !segs[k].locked {
                let lh = segs[k - 1].h;
                let rh = segs[k + 1].h;
                let nb_hi = lh.max(rh);
                if segs[k].h > nb_hi + 0.004 {
                    segs[k].h = nb_hi;
                    changed = true;
                    break;
                }
            }
        }
        if !changed {
            for k in lo_k..=hi_k {
                if !segs[k].locked {
                    let lh = segs[k - 1].h;
                    let rh = segs[k + 1].h;
                    let nb_lo = lh.min(rh);
                    if segs[k].h < nb_lo - 0.004 {
                        segs[k].h = nb_lo;
                        changed = true;
                        break;
                    }
                }
            }
        }
        if !changed {
            break;
        }
        let mut merged: Vec<QSeg> = Vec::with_capacity(segs.len());
        for s in segs {
            if let Some(last) = merged.last_mut()
                && (last.h - s.h).abs() <= 0.003
                && last.locked == s.locked
            {
                last.z1 = s.z1;
            } else {
                merged.push(s);
            }
        }
        segs = merged;
    }

    // Build continuous profile knots (used when emit_mode == HybridProfilePlusEnvelopeLcr)
    let mut profile_knots: Vec<(f64, f64)> = Vec::new();
    let knot_stride = 4usize; // every 1.0 mm
    for bi in (0..n_bins).step_by(knot_stride) {
        let z = round_n(((bi as f64) * dz).min(z_max), 2);
        let h = round_n(h_smooth[bi].clamp(h_min_safe, base_h), 3);
        profile_knots.push((z, h));
    }
    if profile_knots
        .last()
        .is_none_or(|&(lz, _)| (z_max - lz).abs() > 0.05)
    {
        profile_knots.push((z_max, round_n(*h_smooth.last().unwrap_or(&base_h), 3)));
    }

    // Derive coupled process parameters for every non-base (and locked) segment
    let speed_spec = get_safe_speed_material_spec(p.material_id).ok();
    let bore_mvs_default =
        speed_spec.map_or(mat.max_volumetric_speed_04mm, |sp| sp.mvs_mm3s) * (d_noz / 0.40).powi(2);
    let mvs_eff = p
        .max_volumetric_speed_mm3s
        .filter(|v| v.is_finite() && *v > 0.0)
        .map_or(bore_mvs_default, |v| v.min(bore_mvs_default));

    let mut base_sp_p = SafeSpeedParams::defaults_for(p.material_id);
    base_sp_p.bed_type = p.bed_type;
    base_sp_p.nozzle_diameter_mm = d_noz;
    base_sp_p.layer_height_mm = base_h;
    base_sp_p.max_volumetric_speed_mm3s = Some(mvs_eff);
    base_sp_p.outer_wall_line_width_mm = p.base_outer_wall_width_mm;
    base_sp_p.inner_wall_line_width_mm = Some(p.base_inner_wall_width_mm);
    base_sp_p.internal_solid_infill_line_width_mm = p.base_solid_infill_width_mm;
    base_sp_p.sparse_infill_line_width_mm = p.base_sparse_infill_width_mm;
    base_sp_p.max_internal_mvs_ratio = Some(0.75);
    let base_spd = solve_safe_speed_budget(&base_sp_p).ok();

    let v_base_ow = p.base_outer_wall_speed_mm_s.clamp(15.0, 60.0);
    let v_base_iw = p
        .base_inner_wall_speed_mm_s
        .unwrap_or_else(|| base_spd.as_ref().map_or(85.0, |b| b.inner_wall_speed_mm_s))
        .floor()
        .max(25.0);
    let v_base_sol = p
        .base_solid_infill_speed_mm_s
        .unwrap_or_else(|| {
            base_spd
                .as_ref()
                .map_or(80.0, |b| b.internal_solid_infill_speed_mm_s)
        })
        .floor()
        .max(25.0);
    let v_base_sp = p
        .base_sparse_infill_speed_mm_s
        .unwrap_or_else(|| {
            base_spd
                .as_ref()
                .map_or(100.0, |b| b.sparse_infill_speed_mm_s)
        })
        .floor()
        .max(30.0);
    let v_base_gap = p
        .base_gap_infill_speed_mm_s
        .unwrap_or_else(|| base_spd.as_ref().map_or(80.0, |b| b.gap_infill_speed_mm_s))
        .floor()
        .max(25.0);

    let min_fine_h = segs
        .iter()
        .map(|s| s.h)
        .fold(base_h, f64::min)
        .min(base_h - 0.02);
    let thin_w_min = calc_vlh_thin_layer_widths(
        p.material_id,
        min_fine_h.max(h_min_safe),
        d_noz,
        p.base_outer_wall_width_mm,
        p.base_inner_wall_width_mm,
        p.base_solid_infill_width_mm,
        p.base_sparse_infill_width_mm,
    )
    .unwrap_or_default();
    let s_base = calc_rounded_rect_spacing(p.base_outer_wall_width_mm, base_h)
        .unwrap_or(p.base_outer_wall_width_mm);
    let q_base = s_base * base_h * v_base_ow;
    let v_ow_fine_ceil = calc_continuous_squeeze_speed_cap(
        p.material_id,
        min_fine_h.max(h_min_safe),
        d_noz,
        "outer_wall",
    )
    .unwrap_or(66.0)
    .min(75.0);
    let quant_005 = |v: f64| -> f64 { round_n((v * 200.0).floor() / 200.0, 3) };

    let mut out_bands: Vec<VlhSmoothBand> = Vec::new();
    let mut ow_caps: Vec<f64> = Vec::new();
    let mut int_caps: Vec<(f64, f64, f64, f64)> = Vec::new();
    let mut max_ratio = 1.0_f64;
    let mut max_delta = 0.0_f64;
    let mut prev_h_m = base_h;
    let mut max_iw_spd = 0.0_f64;
    let mut max_iw_shear = 0.0_f64;

    for s in &segs {
        let r = prev_h_m.max(s.h) / prev_h_m.min(s.h).max(1e-9);
        let d = (s.h - prev_h_m).abs();
        max_ratio = max_ratio.max(r);
        max_delta = max_delta.max(d);
        prev_h_m = s.h;

        if !s.locked && (s.h - base_h).abs() <= 0.004 {
            continue;
        }
        let h = s.h;
        let below_base = h < base_h - 0.004;
        let t_fine = if base_h > min_fine_h + 1e-6 && h < base_h {
            ((base_h - h) / (base_h - min_fine_h)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mut w_ow = p.base_outer_wall_width_mm;
        let mut w_iw = p.base_inner_wall_width_mm;
        let mut w_sol = p.base_solid_infill_width_mm;
        let mut w_sp = p.base_sparse_infill_width_mm;
        if below_base
            && let Ok(wc) =
                calc_vlh_thin_layer_widths(p.material_id, h, d_noz, w_ow, w_iw, w_sol, w_sp)
        {
            if let Some(&v) = wc.get("outer_wall_line_width") {
                w_ow = quant_005(w_ow.min(v));
            }
            if let Some(&v) = wc.get("inner_wall_line_width") {
                w_iw = quant_005(w_iw.min(v));
            }
            if let Some(&v) = wc.get("internal_solid_infill_line_width") {
                w_sol = quant_005(w_sol.min(v));
            }
            if let Some(&v) = wc.get("sparse_infill_line_width") {
                w_sp = quant_005(w_sp.min(v));
            }
        }
        let _ = (t_fine, &thin_w_min);
        let sqz_ow = below_base
            .then(|| calc_continuous_squeeze_speed_cap(p.material_id, h, d_noz, "outer_wall").ok())
            .flatten();
        let sqz_iw = below_base
            .then(|| calc_continuous_squeeze_speed_cap(p.material_id, h, d_noz, "inner_wall").ok())
            .flatten();
        let sqz_sol = below_base
            .then(|| {
                calc_continuous_squeeze_speed_cap(p.material_id, h, d_noz, "internal_solid").ok()
            })
            .flatten();
        let sqz_sp = below_base
            .then(|| {
                calc_continuous_squeeze_speed_cap(p.material_id, h, d_noz, "sparse_infill").ok()
            })
            .flatten();
        let sqz_gap = below_base
            .then(|| calc_continuous_squeeze_speed_cap(p.material_id, h, d_noz, "gap_infill").ok())
            .flatten();

        let s_ow = calc_rounded_rect_spacing(w_ow, h).unwrap_or(w_ow);
        let v_ow_iso = q_base / (s_ow * h).max(1e-9);
        let v_ow_interp = v_base_ow + t_fine * (v_ow_fine_ceil - v_base_ow);
        let v_ow_cap = v_ow_interp
            .max(v_base_ow)
            .min(sqz_ow.unwrap_or(60.0))
            .min(if h > 0.36 * d_noz + 1e-6 {
                60.0
            } else {
                f64::INFINITY
            })
            .min((0.65 * mvs_eff) / (s_ow * h).max(1e-9))
            .floor()
            .max(15.0);
        let v_ow = v_ow_iso.min(v_ow_cap).floor().max(15.0);

        let v_iw = v_base_iw.min(sqz_iw.unwrap_or(v_base_iw)).floor().max(25.0);
        let v_sol = v_base_sol
            .min(sqz_sol.unwrap_or(v_base_sol))
            .floor()
            .max(25.0);
        let v_sp = v_base_sp.min(sqz_sp.unwrap_or(v_base_sp)).floor().max(30.0);
        let v_gap = v_base_gap
            .min(sqz_gap.unwrap_or(v_base_gap))
            .floor()
            .max(25.0);

        let (sc_iw, sc_pct, sc_steps, dz_um) = if is_high_sticky {
            let (inner_on, st_str) = calc_vlh_scarf_clearance_override(p.material_id, h, d_noz)
                .ok()
                .flatten()
                .unwrap_or((false, "15%".into()));
            let min_pct_sticky = ((24.0 / (h * 10.0)).ceil() as i32).clamp(15, 40);
            let pct = st_str
                .trim_end_matches('%')
                .parse::<i32>()
                .unwrap_or(15)
                .max(min_pct_sticky);
            let (st, dz_s) = calc_cf_safe_scarf_steps_with_length(
                h,
                pct,
                p.base_scarf_steps,
                p.scarf_min_length_mm,
                d_noz,
                is_cf,
            );
            (Some(inner_on), Some(pct), Some(st), dz_s)
        } else {
            let pct = if is_cf { 15 } else { 8 };
            let (st, dz_s) = calc_cf_safe_scarf_steps_with_length(
                h,
                pct,
                p.base_scarf_steps,
                p.scarf_min_length_mm,
                d_noz,
                is_cf,
            );
            (None, None, (st != p.base_scarf_steps).then_some(st), dz_s)
        };

        ow_caps.push(v_ow_cap);
        int_caps.push((v_iw, v_sol, v_sp, v_gap));
        out_bands.push(VlhSmoothBand {
            min_z_mm: s.z0,
            max_z_mm: s.z1,
            layer_height_mm: h,
            is_transition: below_base && !s.locked && h > min_fine_h + 0.004,
            locked: s.locked,
            outer_wall_line_width_mm: w_ow,
            inner_wall_line_width_mm: w_iw,
            internal_solid_infill_line_width_mm: w_sol,
            sparse_infill_line_width_mm: w_sp,
            outer_wall_speed_mm_s: v_ow,
            inner_wall_speed_mm_s: v_iw,
            internal_solid_infill_speed_mm_s: v_sol,
            sparse_infill_speed_mm_s: v_sp,
            gap_infill_speed_mm_s: v_gap,
            seam_slope_inner_walls: sc_iw,
            seam_slope_start_height_pct: sc_pct,
            seam_slope_steps: sc_steps,
            scarf_step_dz_um: dz_um,
        });
    }

    // Bidirectional Lipschitz smoothing across ALL 5 speeds
    let n_b = out_bands.len();
    for _ in 0..6 {
        let (mut pz, mut pow, mut piw, mut psol, mut psp, mut pgap) = (
            init_h, v_base_ow, v_base_iw, v_base_sol, v_base_sp, v_base_gap,
        );
        for i in 0..n_b {
            let b = &mut out_bands[i];
            if b.min_z_mm - pz > 0.15 {
                pow = v_base_ow;
                piw = v_base_iw;
                psol = v_base_sol;
                psp = v_base_sp;
                pgap = v_base_gap;
            }
            if !b.locked {
                let (ciw, csol, csp, cgap) = int_caps[i];
                b.outer_wall_speed_mm_s = b
                    .outer_wall_speed_mm_s
                    .min((pow + VLH_SMOOTH_TARGET_OW_SPEED_STEP_MM_S).floor())
                    .max((pow - VLH_SMOOTH_TARGET_OW_SPEED_STEP_MM_S).ceil())
                    .min(ow_caps[i]);
                b.inner_wall_speed_mm_s = b
                    .inner_wall_speed_mm_s
                    .min((piw + VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S).floor())
                    .max((piw - VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S).ceil())
                    .min(ciw);
                b.internal_solid_infill_speed_mm_s = b
                    .internal_solid_infill_speed_mm_s
                    .min((psol + VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S).floor())
                    .max((psol - VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S).ceil())
                    .min(csol);
                b.sparse_infill_speed_mm_s = b
                    .sparse_infill_speed_mm_s
                    .min((psp + VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S).floor())
                    .max((psp - VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S).ceil())
                    .min(csp);
                b.gap_infill_speed_mm_s = b
                    .gap_infill_speed_mm_s
                    .min((pgap + VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S).floor())
                    .max((pgap - VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S).ceil())
                    .min(cgap);
            }
            pz = b.max_z_mm;
            if b.locked {
                pow = v_base_ow;
                piw = v_base_iw;
                psol = v_base_sol;
                psp = v_base_sp;
                pgap = v_base_gap;
            } else {
                pow = b.outer_wall_speed_mm_s;
                piw = b.inner_wall_speed_mm_s;
                psol = b.internal_solid_infill_speed_mm_s;
                psp = b.sparse_infill_speed_mm_s;
                pgap = b.gap_infill_speed_mm_s;
            }
        }
        let (mut nz, mut now, mut niw, mut nsol, mut nsp, mut ngap) = if let Some(last) =
            out_bands.last()
            && last.max_z_mm >= z_max - 0.15
            && !last.locked
        {
            (
                last.max_z_mm,
                last.outer_wall_speed_mm_s,
                last.inner_wall_speed_mm_s,
                last.internal_solid_infill_speed_mm_s,
                last.sparse_infill_speed_mm_s,
                last.gap_infill_speed_mm_s,
            )
        } else {
            (
                z_max, v_base_ow, v_base_iw, v_base_sol, v_base_sp, v_base_gap,
            )
        };
        for i in (0..n_b).rev() {
            let b = &mut out_bands[i];
            if nz - b.max_z_mm > 0.15 {
                now = v_base_ow;
                niw = v_base_iw;
                nsol = v_base_sol;
                nsp = v_base_sp;
                ngap = v_base_gap;
            }
            if !b.locked {
                let (ciw, csol, csp, cgap) = int_caps[i];
                b.outer_wall_speed_mm_s = b
                    .outer_wall_speed_mm_s
                    .min((now + VLH_SMOOTH_TARGET_OW_SPEED_STEP_MM_S).floor())
                    .max((now - VLH_SMOOTH_TARGET_OW_SPEED_STEP_MM_S).ceil())
                    .min(ow_caps[i]);
                b.inner_wall_speed_mm_s = b
                    .inner_wall_speed_mm_s
                    .min((niw + VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S).floor())
                    .max((niw - VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S).ceil())
                    .min(ciw);
                b.internal_solid_infill_speed_mm_s = b
                    .internal_solid_infill_speed_mm_s
                    .min((nsol + VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S).floor())
                    .max((nsol - VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S).ceil())
                    .min(csol);
                b.sparse_infill_speed_mm_s = b
                    .sparse_infill_speed_mm_s
                    .min((nsp + VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S).floor())
                    .max((nsp - VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S).ceil())
                    .min(csp);
                b.gap_infill_speed_mm_s = b
                    .gap_infill_speed_mm_s
                    .min((ngap + VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S).floor())
                    .max((ngap - VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S).ceil())
                    .min(cgap);
            }
            nz = b.min_z_mm;
            if b.locked {
                now = v_base_ow;
                niw = v_base_iw;
                nsol = v_base_sol;
                nsp = v_base_sp;
                ngap = v_base_gap;
            } else {
                now = b.outer_wall_speed_mm_s;
                niw = b.inner_wall_speed_mm_s;
                nsol = b.internal_solid_infill_speed_mm_s;
                nsp = b.sparse_infill_speed_mm_s;
                ngap = b.gap_infill_speed_mm_s;
            }
        }
    }

    // Bidirectional Lipschitz clamp on outer_wall_line_width scaled by nozzle diameter
    // (<= 0.045 mm for 0.40 mm, <= 0.022 mm for 0.20 mm) so 0.14->0.12 never triggers VLH-SMOOTH-02
    // while keeping 0.45 at H=0.16/0.18 for STR-01.
    let max_dw = (0.045 * (d_noz / 0.40)).clamp(0.020, 0.080);
    for _ in 0..4 {
        for i in 1..out_bands.len() {
            if out_bands[i].min_z_mm - out_bands[i - 1].max_z_mm <= 0.15 {
                let prev_w = out_bands[i - 1].outer_wall_line_width_mm;
                if !out_bands[i].locked && out_bands[i].outer_wall_line_width_mm > prev_w + max_dw {
                    out_bands[i].outer_wall_line_width_mm = round_n(prev_w + max_dw, 3);
                }
            }
        }
        for i in (0..out_bands.len().saturating_sub(1)).rev() {
            if out_bands[i + 1].min_z_mm - out_bands[i].max_z_mm <= 0.15 {
                let next_w = out_bands[i + 1].outer_wall_line_width_mm;
                if !out_bands[i].locked && out_bands[i].outer_wall_line_width_mm > next_w + max_dw {
                    out_bands[i].outer_wall_line_width_mm = round_n(next_w + max_dw, 3);
                }
            }
        }
    }

    // Ensure clean entry from global base speeds (no |ΔV| > 18 mm/s jump on ultra-fine nozzles like 0.20 mm)
    let mut tapered: Vec<VlhSmoothBand> = Vec::with_capacity(out_bands.len() + 2);
    let mut prev_z_t = init_h;
    for (idx_b, b) in out_bands.into_iter().enumerate() {
        let gap = b.min_z_mm - prev_z_t;
        let span = b.max_z_mm - b.min_z_mm;
        let (ciw, csol, csp, cgap) = int_caps.get(idx_b).copied().unwrap_or((
            b.inner_wall_speed_mm_s,
            b.internal_solid_infill_speed_mm_s,
            b.sparse_infill_speed_mm_s,
            b.gap_infill_speed_mm_s,
        ));
        let need_taper = !b.locked
            && gap > 0.15
            && span >= (4.0 * b.layer_height_mm).max(0.36)
            && ((v_base_iw - b.inner_wall_speed_mm_s) > VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S
                || (v_base_sol - b.internal_solid_infill_speed_mm_s)
                    > VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S
                || (v_base_sp - b.sparse_infill_speed_mm_s)
                    > VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S
                || (v_base_gap - b.gap_infill_speed_mm_s) > VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S);
        if need_taper {
            let mut lead = b.clone();
            let split_z = round_n(b.min_z_mm + span * 0.5, 2);
            lead.max_z_mm = split_z;
            let step = VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S;
            lead.inner_wall_speed_mm_s = lead
                .inner_wall_speed_mm_s
                .max((v_base_iw - step).ceil())
                .min(ciw);
            lead.internal_solid_infill_speed_mm_s = lead
                .internal_solid_infill_speed_mm_s
                .max((v_base_sol - step).ceil())
                .min(csol);
            lead.sparse_infill_speed_mm_s = lead
                .sparse_infill_speed_mm_s
                .max((v_base_sp - step).ceil())
                .min(csp);
            lead.gap_infill_speed_mm_s = lead
                .gap_infill_speed_mm_s
                .max((v_base_gap - step).ceil())
                .min(cgap);
            let mut tail = b;
            tail.min_z_mm = split_z;
            prev_z_t = tail.max_z_mm;
            tapered.push(lead);
            tapered.push(tail);
        } else {
            prev_z_t = b.max_z_mm;
            tapered.push(b);
        }
    }
    out_bands = tapered;

    for b in &out_bands {
        max_iw_spd = max_iw_spd.max(b.inner_wall_speed_mm_s);
        max_iw_shear = max_iw_shear.max(b.inner_wall_speed_mm_s / b.layer_height_mm.max(1e-6));
    }
    let min_bh = out_bands
        .iter()
        .map(|b| b.layer_height_mm)
        .fold(base_h, f64::min);
    let max_bh = out_bands
        .iter()
        .map(|b| b.layer_height_mm)
        .fold(base_h, f64::max);

    let mut adv_notes = Vec::new();
    let forbid_no_slow = is_high_sticky && total_ov_gt30 >= 100.0;
    let rec_ov14 = if forbid_no_slow {
        adv_notes.push(format!(
            "OHC-06: >30° 悬垂面积 {total_ov_gt30:.1} mm² >= 100 mm², 建议 overhang_1_4_speed=35 mm/s 且关闭 no_slow_down_for_cooling_on_outwalls"
        ));
        Some(35.0)
    } else {
        None
    };
    let wl_warn = if is_high_sticky && p.wall_loops.is_some_and(|w| w >= 5) && z_max >= 80.0 {
        Some(format!(
            "高粘附高件 (Z={z_max:.1} mm) 建议 wall_loops<=3 + 25% Gyroid + wall_distribution_count=1 + detect_narrow_internal_solid_infill=0 以抑制长时热端粘料累积"
        ))
    } else {
        None
    };

    Ok(VlhDecisionReport {
        material_id: mat.material_id,
        nozzle_diameter_mm: d_noz,
        base_layer_height_mm: base_h,
        z_buffer_mm: z_buf,
        z_max_mm: z_max,
        detail_speed_quality: q,
        smooth_radius_mm: smooth_r,
        keep_min: p.keep_min,
        emit_mode: p.emit_mode,
        bucket_dz_mm: dz,
        bucket_count: n_bins,
        min_band_h_mm: round_n(min_bh, 2),
        max_band_h_mm: round_n(max_bh, 2),
        max_adjacent_step_ratio: round_n(max_ratio, 4),
        max_adjacent_delta_mm: round_n(max_delta, 4),
        max_inner_wall_speed_mm_s: round_n(max_iw_spd, 1),
        max_inner_wall_shear_s_inv: round_n(max_iw_shear, 1),
        detected_zones,
        bands: out_bands,
        profile_knots,
        process_advisories: VlhProcessAdvisories {
            recommended_overhang_1_4_speed_mm_s: rec_ov14,
            forbid_no_slow_down_outwalls: forbid_no_slow,
            total_overhang_area_gt30_mm2: round_n(total_ov_gt30, 1),
            total_overhang_area_gt40_mm2: round_n(total_ov_gt40, 1),
            high_wall_loop_warning: wl_warn,
            notes: adv_notes,
        },
    })
}
