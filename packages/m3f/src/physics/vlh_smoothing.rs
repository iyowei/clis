//! Envelope-preserving cosine Variable Layer Height (VLH) curve smoothing &
//! coupled process continuity solver (`VLH-SMOOTH-01/02/03`).
//!
//! Eliminates abrupt layer-height cliffs (e.g., `0.20 mm <-> 0.12 mm` = `1.67x`)
//! that cause visible horizontal gloss/texture bands and transition-zone nozzle
//! scraping/buildup, while strictly preserving fine-feature target bands,
//! hard-locked bridge sandwich bands, and bottom adhesion buffers (`VLH-BUF-01`).

use serde::{Deserialize, Serialize};

use crate::archive::mesh_3mf::MeshData;
use crate::geometry::geom_common::{cross3, norm3, sub3};
use crate::physics::materials::{
    MetalStickiness, calc_rounded_rect_spacing, classify_material_metal_stickiness,
    get_material_profile,
};
use crate::physics::mechanics_speed::{
    SafeSpeedParams, calc_continuous_squeeze_speed_cap, calc_vlh_min_safe_layer_height_mm,
    calc_vlh_scarf_clearance_override, calc_vlh_thin_layer_widths, get_safe_speed_material_spec,
    solve_safe_speed_budget,
};
use crate::physics::{
    SCARF_NOZZLE_FLAT_WIDTH_04MM_MM, SEAM_SCARF_MIN_STEP_LENGTH_MM, require_finite, round_n,
};

/// Maximum smooth adjacent Z-band height ratio (`max(H_a, H_b) / min(H_a, H_b)`) for locked/bridge boundaries.
pub const VLH_SMOOTH_MAX_STEP_RATIO: f64 = 1.28;
/// Maximum smooth adjacent Z-band height delta at 0.40 mm nozzle (`0.10 * D_n`, scales with `D_n / 0.40`).
/// Allows locked `0.20 <-> 0.24 mm` bridge sandwiches (`1.20x`, `0.040 mm`) while strictly rejecting
/// abrupt `0.20 <-> 0.12 mm` (`1.67x`, `0.080 mm`) and `0.16 <-> 0.12 mm` (`1.33x`) cliffs.
pub const VLH_SMOOTH_MAX_STEP_DELTA_04MM: f64 = 0.040;
/// Stricter maximum step ratio for unlocked interior VLH transitions (above `z_buf`),
/// forcing `0.20 <-> 0.16 mm` (`1.25x`, `0.040 mm`) to ease smoothly through `0.18 mm`.
pub const VLH_SMOOTH_MAX_UNLOCKED_STEP_RATIO: f64 = 1.18;
/// Stricter maximum step delta (at 0.40 mm nozzle) for unlocked interior VLH transitions (`<= 0.025 mm`).
pub const VLH_SMOOTH_MAX_UNLOCKED_STEP_DELTA_04MM: f64 = 0.025;
/// Maximum smooth adjacent outer-wall speed jump (mm/s) across VLH boundaries (hard gate limit).
pub const VLH_SMOOTH_MAX_OW_SPEED_STEP_MM_S: f64 = 16.0;
/// Solver target maximum adjacent outer-wall speed jump (mm/s) for silky gloss transitions.
pub const VLH_SMOOTH_TARGET_OW_SPEED_STEP_MM_S: f64 = 12.0;
/// Solver target maximum adjacent internal feature speed jump (mm/s).
pub const VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S: f64 = 18.0;
/// Maximum smooth adjacent outer-wall line width jump (mm) across VLH boundaries.
pub const VLH_SMOOTH_MAX_OW_WIDTH_STEP_MM: f64 = 0.050;
/// Default minimum printed layers per intermediate transition step so melt pressure stabilizes.
pub const VLH_SMOOTH_DEFAULT_MIN_BAND_LAYERS: usize = 2;
/// Minimum per-step Z rise (µm) along a CF scarf ramp to prevent fiber shaving crumbs.
pub const CF_SCARF_MIN_STEP_DZ_UM: f64 = 7.5;
/// Target per-step Z rise (µm) when deriving CF-safe adaptive `seam_slope_steps`.
pub const CF_SCARF_TARGET_STEP_DZ_UM: f64 = 8.5;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VlhTargetBand {
    pub min_z_mm: f64,
    pub max_z_mm: f64,
    pub target_layer_height_mm: f64,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub label: String,
}

#[derive(Debug, Clone)]
pub struct VlhSmoothingParams<'a> {
    pub material_id: &'a str,
    pub bed_type: &'a str,
    pub nozzle_diameter_mm: f64,
    pub base_layer_height_mm: f64,
    pub initial_layer_height_mm: f64,
    pub z_max_mm: f64,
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
    pub max_step_ratio: f64,
    pub max_step_delta_mm: f64,
    pub min_band_layers: usize,
    pub bands: Vec<VlhTargetBand>,
}

impl<'a> VlhSmoothingParams<'a> {
    #[must_use]
    pub fn defaults_for(material_id: &'a str, nozzle_diameter_mm: f64, z_max_mm: f64) -> Self {
        let d = nozzle_diameter_mm.max(0.20);
        let base_h = round_n(0.50 * d, 2);
        Self {
            material_id,
            bed_type: "Engineering Plate",
            nozzle_diameter_mm: d,
            base_layer_height_mm: base_h,
            initial_layer_height_mm: base_h,
            z_max_mm,
            base_outer_wall_speed_mm_s: 45.0,
            base_inner_wall_speed_mm_s: None,
            base_solid_infill_speed_mm_s: None,
            base_sparse_infill_speed_mm_s: None,
            base_gap_infill_speed_mm_s: None,
            base_outer_wall_width_mm: round_n(1.125 * d, 3),
            base_inner_wall_width_mm: round_n(1.25 * d, 3),
            base_solid_infill_width_mm: round_n(1.20 * d, 3),
            base_sparse_infill_width_mm: round_n(1.125 * d, 3),
            base_scarf_steps: 15,
            scarf_min_length_mm: 20.0,
            max_volumetric_speed_mm3s: None,
            max_step_ratio: VLH_SMOOTH_MAX_STEP_RATIO,
            max_step_delta_mm: round_n(VLH_SMOOTH_MAX_STEP_DELTA_04MM * (d / 0.40), 4),
            min_band_layers: VLH_SMOOTH_DEFAULT_MIN_BAND_LAYERS,
            bands: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VlhSmoothBand {
    pub min_z_mm: f64,
    pub max_z_mm: f64,
    pub layer_height_mm: f64,
    pub is_transition: bool,
    pub locked: bool,
    pub outer_wall_line_width_mm: f64,
    pub inner_wall_line_width_mm: f64,
    pub internal_solid_infill_line_width_mm: f64,
    pub sparse_infill_line_width_mm: f64,
    pub outer_wall_speed_mm_s: f64,
    pub inner_wall_speed_mm_s: f64,
    pub internal_solid_infill_speed_mm_s: f64,
    pub sparse_infill_speed_mm_s: f64,
    pub gap_infill_speed_mm_s: f64,
    pub seam_slope_inner_walls: Option<bool>,
    pub seam_slope_start_height_pct: Option<i32>,
    pub seam_slope_steps: Option<i32>,
    pub scarf_step_dz_um: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VlhSmoothCurveReport {
    pub material_id: String,
    pub nozzle_diameter_mm: f64,
    pub base_layer_height_mm: f64,
    pub z_buffer_mm: f64,
    pub z_max_mm: f64,
    pub max_step_ratio_limit: f64,
    pub max_step_delta_mm_limit: f64,
    pub raw_max_step_ratio: f64,
    pub raw_max_step_delta_mm: f64,
    pub smoothed_max_step_ratio: f64,
    pub smoothed_max_step_delta_mm: f64,
    pub transition_bands_inserted: usize,
    pub bands: Vec<VlhSmoothBand>,
    pub rationale: Vec<String>,
}

#[derive(Debug, Clone)]
struct ZSegment {
    z0: f64,
    z1: f64,
    h: f64,
    locked: bool,
    is_transition: bool,
}

fn step_metrics(h_a: f64, h_b: f64) -> (f64, f64) {
    let hi = h_a.max(h_b);
    let lo = h_a.min(h_b).max(1e-9);
    (hi / lo, (hi - lo).abs())
}

fn measure_segments_worst_jump(segs: &[ZSegment], base_h: f64) -> (f64, f64) {
    let mut worst_ratio = 1.0_f64;
    let mut worst_delta = 0.0_f64;
    if segs.is_empty() {
        return (1.0, 0.0);
    }
    let mut upd = |a: f64, b: f64| {
        let (r, d) = step_metrics(a, b);
        if r > worst_ratio {
            worst_ratio = r;
        }
        if d > worst_delta {
            worst_delta = d;
        }
    };
    // Transition from initial/base buffer into first segment
    upd(base_h, segs[0].h);
    for w in segs.windows(2) {
        upd(w[0].h, w[1].h);
    }
    (round_n(worst_ratio, 4), round_n(worst_delta, 4))
}

/// Generate cosine-eased intermediate layer heights strictly between `h_from` and `h_to`
/// such that EVERY consecutive pair satisfies `ratio <= max_ratio` and `|dH| <= max_delta`.
fn cosine_intermediate_heights(h_from: f64, h_to: f64, max_ratio: f64, max_delta: f64) -> Vec<f64> {
    let (r, d) = step_metrics(h_from, h_to);
    if r <= max_ratio + 1e-6 && d <= max_delta + 1e-6 {
        return Vec::new();
    }
    let n_by_delta = (d / max_delta.max(0.01)).ceil() as usize;
    let n_by_ratio = (r.ln() / max_ratio.ln().max(0.05)).ceil() as usize;
    let start_n = n_by_delta.max(n_by_ratio).clamp(2, 12);
    for n_intervals in start_n..=14 {
        let mut out = Vec::with_capacity(n_intervals.saturating_sub(1));
        for j in 1..n_intervals {
            let t = (j as f64) / (n_intervals as f64);
            let u_cos = 0.5 * (1.0 - (std::f64::consts::PI * t).cos());
            let u = 0.65 * t + 0.35 * u_cos;
            let h_j = round_n(h_from + (h_to - h_from) * u, 2);
            if (h_j - h_from).abs() >= 0.008
                && (h_j - h_to).abs() >= 0.008
                && out
                    .last()
                    .is_none_or(|&prev: &f64| (prev - h_j).abs() >= 0.008)
            {
                out.push(h_j);
            }
        }
        // Verify every consecutive step in [h_from, out..., h_to] obeys both limits
        let mut prev = h_from;
        let mut ok = !out.is_empty();
        for &cur in &out {
            let (sr, sd) = step_metrics(prev, cur);
            if sr > max_ratio + 1e-4 || sd > max_delta + 1e-4 {
                ok = false;
                break;
            }
            prev = cur;
        }
        if ok {
            let (sr, sd) = step_metrics(prev, h_to);
            if sr <= max_ratio + 1e-4 && sd <= max_delta + 1e-4 {
                return out;
            }
        }
    }
    // Linear fallback guaranteed to converge
    let mid = round_n(0.5 * (h_from + h_to), 2);
    if (mid - h_from).abs() >= 0.005 && (mid - h_to).abs() >= 0.005 {
        vec![mid]
    } else {
        Vec::new()
    }
}

/// Compute CF-safe scarf step count for layer height `h_mm` and start height `start_pct`
/// so each vertical scarf step rises by at least `CF_SCARF_TARGET_STEP_DZ_UM` (preventing
/// micro-step carbon-fiber shaving crumbs on thin VLH layers).
#[must_use]
pub fn calc_cf_safe_scarf_steps(
    h_mm: f64,
    start_height_pct: i32,
    base_steps: i32,
    is_cf: bool,
) -> (i32, f64) {
    calc_cf_safe_scarf_steps_with_length(h_mm, start_height_pct, base_steps, 20.0, 0.40, is_cf)
}

/// Compute CF-safe scarf step count enforcing BOTH vertical clearance `Δz_step >= 8.5 µm`
/// (CF target, above `7.5 µm` hard floor) AND horizontal step length
/// `ΔL_step = scarf_min_length_mm / steps >= max(1.0 mm, 1.15 * nozzle_flat_w)`.
#[must_use]
pub fn calc_cf_safe_scarf_steps_with_length(
    h_mm: f64,
    start_height_pct: i32,
    base_steps: i32,
    scarf_min_length_mm: f64,
    nozzle_diameter_mm: f64,
    is_cf: bool,
) -> (i32, f64) {
    let eff_rise_um = (h_mm * (1.0 - (start_height_pct as f64) / 100.0) * 1000.0).max(1.0);
    let base_s = base_steps.clamp(8, 30);
    let flat_w = SCARF_NOZZLE_FLAT_WIDTH_04MM_MM * (nozzle_diameter_mm.max(0.20) / 0.40);
    let min_dl = SEAM_SCARF_MIN_STEP_LENGTH_MM.max(1.15 * flat_w);
    let max_steps_by_len = if scarf_min_length_mm > 0.0 {
        let raw_cap = ((scarf_min_length_mm / min_dl + 1e-9).floor() as i32).clamp(8, 30);
        // Preserve SC-04's >= 15 step floor on non-thin layers for wide (0.60/0.80 mm) nozzles
        // whenever ΔL = scarf_min_length_mm / 15 >= SEAM_SCARF_MIN_STEP_LENGTH_MM (1.0 mm).
        if h_mm > 0.145 && (scarf_min_length_mm / 15.0) >= SEAM_SCARF_MIN_STEP_LENGTH_MM - 1e-6 {
            raw_cap.max(15)
        } else {
            raw_cap
        }
    } else {
        30
    };
    if !is_cf {
        let len_floor = if (scarf_min_length_mm / 15.0) >= SEAM_SCARF_MIN_STEP_LENGTH_MM - 1e-6 {
            15
        } else {
            8
        };
        let steps = base_s.min(max_steps_by_len.max(len_floor)).max(len_floor);
        return (steps, round_n(eff_rise_um / (steps as f64), 2));
    }
    let max_safe_steps = ((eff_rise_um / CF_SCARF_TARGET_STEP_DZ_UM).floor() as i32).clamp(8, 30);
    let steps = base_s.min(max_safe_steps).min(max_steps_by_len);
    (steps, round_n(eff_rise_um / (steps as f64), 2))
}

fn merge_adjacent_segments(segs: Vec<ZSegment>) -> Vec<ZSegment> {
    let mut out: Vec<ZSegment> = Vec::with_capacity(segs.len());
    for s in segs {
        if s.z1 - s.z0 < 0.04 {
            continue;
        }
        if let Some(last) = out.last_mut()
            && (last.z1 - s.z0).abs() <= 0.02
            && (last.h - s.h).abs() <= 0.003
            && last.locked == s.locked
        {
            last.z1 = s.z1;
            last.is_transition = last.is_transition && s.is_transition;
            continue;
        }
        out.push(s);
    }
    out
}

fn absorb_sublayer_slivers(mut segs: Vec<ZSegment>) -> Vec<ZSegment> {
    // Eliminate unlocked sub-layer gaps (< 0.12 mm, physically thinner than a single layer)
    // that otherwise act as tiny walls blocking cosine ramps into locked bridge bands.
    for _ in 0..4 {
        let mut changed = false;
        let mut i = 0usize;
        while i < segs.len() {
            let span = segs[i].z1 - segs[i].z0;
            if !segs[i].locked && span < 0.12 && segs.len() > 1 {
                let left_unlocked = i > 0 && !segs[i - 1].locked;
                let right_unlocked = i + 1 < segs.len() && !segs[i + 1].locked;
                if left_unlocked && (!right_unlocked || segs[i - 1].h <= segs[i + 1].h) {
                    segs[i - 1].z1 = segs[i].z1;
                    segs.remove(i);
                    changed = true;
                    continue;
                } else if right_unlocked {
                    segs[i + 1].z0 = segs[i].z0;
                    segs.remove(i);
                    changed = true;
                    continue;
                }
            }
            i += 1;
        }
        if !changed {
            break;
        }
        segs = merge_adjacent_segments(segs);
    }
    segs
}

/// Solve an envelope-preserving cosine-smoothed Variable Layer Height curve and derive
/// fully coupled line widths, speeds, and CF-safe scarf overrides for every band.
pub fn solve_vlh_smooth_curve(p: &VlhSmoothingParams<'_>) -> Result<VlhSmoothCurveReport, String> {
    let d_noz = require_finite("nozzle_diameter_mm", p.nozzle_diameter_mm)?;
    let base_h = require_finite("base_layer_height_mm", p.base_layer_height_mm)?;
    let init_h = require_finite("initial_layer_height_mm", p.initial_layer_height_mm)?;
    let z_max = require_finite("z_max_mm", p.z_max_mm)?;
    if d_noz <= 0.0 || base_h <= 0.0 || init_h <= 0.0 || z_max <= 0.0 {
        return Err("nozzle_diameter_mm / base_layer_height_mm / initial_layer_height_mm / z_max_mm 必须严格 > 0".into());
    }
    let max_ratio = p.max_step_ratio.clamp(1.08, 2.00);
    let max_delta = p.max_step_delta_mm.clamp(0.01, 0.20);
    let min_layers = p.min_band_layers.max(1);

    let mat = get_material_profile(p.material_id)?;
    let is_cf =
        mat.fiber_volume_fraction > 0.0 || mat.material_id.to_ascii_uppercase().contains("-CF");
    let h_min_safe = calc_vlh_min_safe_layer_height_mm(p.material_id, d_noz)?;
    let h_max_safe = round_n(0.75 * d_noz, 3);
    let z_buf = round_n(init_h + 2.0 * base_h.min(0.20), 2);

    if p.bands.is_empty() || z_max <= z_buf + 0.05 {
        return Ok(VlhSmoothCurveReport {
            material_id: mat.material_id,
            nozzle_diameter_mm: d_noz,
            base_layer_height_mm: base_h,
            z_buffer_mm: z_buf,
            z_max_mm: z_max,
            max_step_ratio_limit: max_ratio,
            max_step_delta_mm_limit: max_delta,
            raw_max_step_ratio: 1.0,
            raw_max_step_delta_mm: 0.0,
            smoothed_max_step_ratio: 1.0,
            smoothed_max_step_delta_mm: 0.0,
            transition_bands_inserted: 0,
            bands: Vec::new(),
            rationale: vec!["无变层高目标区间, 保持全局恒定层高".into()],
        });
    }

    // Step 1: Collect unique sorted Z cut points across [z_start, z_max].
    // Explicit >= 0.16 mm buffer bands (VLH-BUF-01 compliant) are preserved down to init_h,
    // while thin (< 0.16 mm) unlocked bands remain protected above z_buf.
    let mut z_cuts: Vec<f64> = vec![z_buf, z_max];
    let mut sanitized_targets: Vec<VlhTargetBand> = Vec::with_capacity(p.bands.len());
    for b in &p.bands {
        let lo = require_finite("min_z_mm", b.min_z_mm)?;
        let hi = require_finite("max_z_mm", b.max_z_mm)?;
        let th = require_finite("target_layer_height_mm", b.target_layer_height_mm)?;
        let eff_lo = if b.locked || th >= 0.16 - 1e-6 {
            lo.max(init_h)
        } else {
            lo.max(z_buf)
        };
        let eff_hi = hi.min(z_max);
        if eff_hi - eff_lo < 0.05 {
            continue;
        }
        let eff_h = round_n(th.clamp(h_min_safe, h_max_safe), 2);
        if eff_lo < z_buf - 0.02 {
            z_cuts.push(round_n(init_h, 2));
        }
        z_cuts.push(round_n(eff_lo, 2));
        z_cuts.push(round_n(eff_hi, 2));
        sanitized_targets.push(VlhTargetBand {
            min_z_mm: round_n(eff_lo, 2),
            max_z_mm: round_n(eff_hi, 2),
            target_layer_height_mm: eff_h,
            locked: b.locked,
            label: b.label.clone(),
        });
    }
    z_cuts.sort_by(f64::total_cmp);
    z_cuts.dedup_by(|a, b| (*a - *b).abs() <= 0.015);

    // Build initial atomic Z partition
    let mut segs: Vec<ZSegment> = Vec::new();
    for w in z_cuts.windows(2) {
        let z0 = w[0];
        let z1 = w[1];
        if z1 - z0 < 0.04 {
            continue;
        }
        let zm = 0.5 * (z0 + z1);
        let mut h_sel = base_h;
        let mut locked = false;
        let mut locked_h: Option<f64> = None;
        let mut unlocked_min_h: Option<f64> = None;
        for tb in &sanitized_targets {
            if zm >= tb.min_z_mm - 1e-6 && zm <= tb.max_z_mm + 1e-6 {
                if tb.locked {
                    locked = true;
                    locked_h = Some(locked_h.map_or(tb.target_layer_height_mm, |prev| {
                        prev.max(tb.target_layer_height_mm)
                    }));
                } else {
                    unlocked_min_h =
                        Some(unlocked_min_h.map_or(tb.target_layer_height_mm, |prev| {
                            prev.min(tb.target_layer_height_mm)
                        }));
                }
            }
        }
        if let Some(lh) = locked_h {
            h_sel = lh;
        } else if let Some(uh) = unlocked_min_h {
            h_sel = uh;
        }
        segs.push(ZSegment {
            z0,
            z1,
            h: h_sel,
            locked,
            is_transition: false,
        });
    }
    segs = absorb_sublayer_slivers(merge_adjacent_segments(segs));
    let (raw_max_ratio, raw_max_delta) = measure_segments_worst_jump(&segs, base_h);

    // Step 2: Envelope-preserving cosine ramp insertion from bottom buffer and across all boundaries
    let mut rationale: Vec<String> = Vec::new();
    let mut inserted_count = 0usize;

    // Bottom entry ramp if the very first segment at z_buf starts with a sharp drop from base_h
    if let Some(first) = segs.first().cloned() {
        let (r0, d0) = step_metrics(base_h, first.h);
        if (r0 > max_ratio + 1e-6 || d0 > max_delta + 1e-6) && !first.locked {
            let steps = cosine_intermediate_heights(base_h, first.h, max_ratio, max_delta);
            let span = first.z1 - first.z0;
            if !steps.is_empty() && span >= (steps.len() as f64) * first.h * 1.5 {
                let desired: f64 = steps.iter().map(|&hs| (min_layers as f64) * hs).sum();
                let budget = (span * 0.45).min(desired);
                let scale = if desired > 1e-6 {
                    (budget / desired).min(1.0)
                } else {
                    1.0
                };
                let mut cur_z = first.z0;
                let mut prefix: Vec<ZSegment> = Vec::new();
                for hs in steps {
                    let dz = round_n(((min_layers as f64) * hs * scale).max(hs), 2);
                    if cur_z + dz >= first.z1 - first.h {
                        break;
                    }
                    prefix.push(ZSegment {
                        z0: cur_z,
                        z1: round_n(cur_z + dz, 2),
                        h: hs,
                        locked: false,
                        is_transition: true,
                    });
                    cur_z = round_n(cur_z + dz, 2);
                    inserted_count += 1;
                }
                if !prefix.is_empty() {
                    let rem = ZSegment {
                        z0: cur_z,
                        z1: first.z1,
                        h: first.h,
                        locked: first.locked,
                        is_transition: first.is_transition,
                    };
                    prefix.push(rem);
                    prefix.extend(segs.into_iter().skip(1));
                    segs = merge_adjacent_segments(prefix);
                }
            }
        }
    }

    // Internal boundary cosine ramps (carving out of the COARSER unlocked segment first,
    // falling back to the opposite unlocked side when one side is locked or too narrow).
    // Unlocked interior transitions (above z_buf) obey stricter limits (0.025 mm / 1.18x)
    // so 0.20 <-> 0.16 mm eases smoothly through 0.18 mm with >= 2 printed layers per step.
    let unlocked_max_ratio = max_ratio.min(VLH_SMOOTH_MAX_UNLOCKED_STEP_RATIO);
    let unlocked_max_delta = max_delta.min(round_n(
        VLH_SMOOTH_MAX_UNLOCKED_STEP_DELTA_04MM * (d_noz / 0.40),
        4,
    ));
    let step_dz_for = |hs: f64, scale: f64| -> f64 {
        // Add +0.04 mm phase-rounding headroom so Bambu Studio slices >= min_layers real layers.
        round_n((((min_layers as f64) * hs + 0.04) * scale).max(hs * 1.6), 2)
    };
    for _pass in 0..6 {
        let mut changed = false;
        let mut next_segs: Vec<ZSegment> = Vec::with_capacity(segs.len() * 2);
        let mut i = 0usize;
        while i < segs.len() {
            let cur = segs[i].clone();
            if i + 1 >= segs.len() {
                next_segs.push(cur);
                break;
            }
            let nxt = segs[i + 1].clone();
            let (r, d) = step_metrics(cur.h, nxt.h);
            let interior_unlocked = cur.z1 > z_buf + 0.05
                && ((!cur.locked && !nxt.locked)
                    || (cur.locked
                        && !nxt.locked
                        && cur.h < base_h - 0.005
                        && nxt.h >= base_h - 0.005)
                    || (!cur.locked
                        && nxt.locked
                        && nxt.h < base_h - 0.005
                        && cur.h >= base_h - 0.005)
                    || (!cur.locked
                        && nxt.locked
                        && cur.h < base_h - 0.005
                        && nxt.h >= base_h - 0.005
                        && (cur.z1 - cur.z0) >= 0.80)
                    || (cur.locked
                        && !nxt.locked
                        && cur.h >= base_h - 0.005
                        && nxt.h < base_h - 0.005
                        && (nxt.z1 - nxt.z0) >= 0.80));
            let eff_r_lim = if interior_unlocked {
                unlocked_max_ratio
            } else {
                max_ratio
            };
            let eff_d_lim = if interior_unlocked {
                unlocked_max_delta
            } else {
                max_delta
            };
            if r <= eff_r_lim + 1e-6 && d <= eff_d_lim + 1e-6 {
                next_segs.push(cur);
                i += 1;
                continue;
            }

            // Decide which side absorbs the cosine transition ramp: prefer the COARSER unlocked side
            // that has enough span, falling back to the opposite unlocked side if needed.
            let left_ok = !cur.locked && (cur.z1 - cur.z0) >= 0.16;
            let right_ok = !nxt.locked && (nxt.z1 - nxt.z0) >= 0.16;
            let carve_left = left_ok && (cur.h >= nxt.h || !right_ok);
            let carve_right = !carve_left && right_ok;

            if carve_left {
                let steps = cosine_intermediate_heights(cur.h, nxt.h, eff_r_lim, eff_d_lim);
                let span = cur.z1 - cur.z0;
                let desired: f64 = steps
                    .iter()
                    .map(|&hs| (min_layers as f64) * hs + 0.04)
                    .sum();
                if !steps.is_empty() && span >= 0.16 {
                    if span <= desired * 1.15 && steps.len() == 1 {
                        // Narrow coarse gap: lower its height smoothly to the bridge step
                        next_segs.push(ZSegment {
                            z0: cur.z0,
                            z1: cur.z1,
                            h: steps[0],
                            locked: false,
                            is_transition: true,
                        });
                        inserted_count += 1;
                        changed = true;
                        i += 1;
                        continue;
                    }
                    let budget = (span * 0.65).min(desired);
                    let scale = if desired > 1e-6 {
                        (budget / desired).min(1.0)
                    } else {
                        1.0
                    };
                    let mut ramp_segs: Vec<ZSegment> = Vec::new();
                    let mut total_dz = 0.0;
                    for &hs in &steps {
                        total_dz += step_dz_for(hs, scale);
                    }
                    if total_dz < span - 0.08 {
                        let split_z = round_n(cur.z1 - total_dz, 2);
                        next_segs.push(ZSegment {
                            z0: cur.z0,
                            z1: split_z,
                            h: cur.h,
                            locked: cur.locked,
                            is_transition: cur.is_transition,
                        });
                        let mut cz = split_z;
                        for (idx_s, &hs) in steps.iter().enumerate() {
                            let dz = step_dz_for(hs, scale);
                            let nz = if idx_s + 1 == steps.len() {
                                cur.z1
                            } else {
                                round_n((cz + dz).min(cur.z1), 2)
                            };
                            if nz - cz >= 0.05 {
                                ramp_segs.push(ZSegment {
                                    z0: cz,
                                    z1: nz,
                                    h: hs,
                                    locked: false,
                                    is_transition: true,
                                });
                                cz = nz;
                                inserted_count += 1;
                            }
                        }
                        next_segs.extend(ramp_segs);
                        changed = true;
                        i += 1;
                        continue;
                    } else {
                        // Span is tighter than full ramp: replace coarse span with smooth stepped descent
                        let step_span = span / (steps.len() as f64);
                        let mut cz = cur.z0;
                        for (idx_s, &hs) in steps.iter().enumerate() {
                            let nz = if idx_s + 1 == steps.len() {
                                cur.z1
                            } else {
                                round_n(cz + step_span, 2)
                            };
                            if nz - cz >= 0.05 {
                                next_segs.push(ZSegment {
                                    z0: cz,
                                    z1: nz,
                                    h: hs,
                                    locked: false,
                                    is_transition: true,
                                });
                                cz = nz;
                                inserted_count += 1;
                            }
                        }
                        changed = true;
                        i += 1;
                        continue;
                    }
                }
            } else if carve_right {
                let steps = cosine_intermediate_heights(cur.h, nxt.h, eff_r_lim, eff_d_lim);
                let span = nxt.z1 - nxt.z0;
                let desired: f64 = steps
                    .iter()
                    .map(|&hs| (min_layers as f64) * hs + 0.04)
                    .sum();
                next_segs.push(cur);
                if !steps.is_empty() && span >= 0.16 {
                    let budget = (span * 0.65).min(desired);
                    let scale = if desired > 1e-6 {
                        (budget / desired).min(1.0)
                    } else {
                        1.0
                    };
                    let mut total_dz = 0.0;
                    for &hs in &steps {
                        total_dz += step_dz_for(hs, scale);
                    }
                    if total_dz < span - 0.08 {
                        let mut cz = nxt.z0;
                        for (idx_s, &hs) in steps.iter().enumerate() {
                            let dz = step_dz_for(hs, scale);
                            let nz = if idx_s + 1 == steps.len() {
                                round_n((cz + dz).min(nxt.z1 - 0.04).min(nxt.z1), 2)
                            } else {
                                round_n((cz + dz).min(nxt.z1), 2)
                            };
                            if nz - cz >= 0.04 {
                                next_segs.push(ZSegment {
                                    z0: cz,
                                    z1: nz,
                                    h: hs,
                                    locked: false,
                                    is_transition: true,
                                });
                                cz = nz;
                                inserted_count += 1;
                            }
                        }
                        if nxt.z1 - cz >= 0.04 {
                            segs[i + 1].z0 = cz;
                        } else if let Some(last_p) = next_segs.last_mut() {
                            last_p.z1 = nxt.z1;
                            segs[i + 1] = last_p.clone();
                            next_segs.pop();
                        }
                        changed = true;
                        i += 1;
                        continue;
                    } else {
                        // Span too short for multi-step + remainder: subdivide entire nxt into steps
                        let step_span = span / (steps.len() as f64);
                        let mut cz2 = nxt.z0;
                        let mut sub = Vec::new();
                        for (idx_s, &hs) in steps.iter().enumerate() {
                            let nz = if idx_s + 1 == steps.len() {
                                nxt.z1
                            } else {
                                round_n(cz2 + step_span, 2)
                            };
                            if nz - cz2 >= 0.05 {
                                sub.push(ZSegment {
                                    z0: cz2,
                                    z1: nz,
                                    h: hs,
                                    locked: false,
                                    is_transition: true,
                                });
                                cz2 = nz;
                                inserted_count += 1;
                            }
                        }
                        if !sub.is_empty() {
                            let last_sub = sub.pop().unwrap();
                            next_segs.extend(sub);
                            segs[i + 1] = last_sub;
                            changed = true;
                            i += 1;
                            continue;
                        }
                    }
                }
                i += 1;
                continue;
            }
            next_segs.push(cur);
            i += 1;
        }
        segs = merge_adjacent_segments(next_segs);
        if !changed {
            break;
        }
    }

    // Step 2b: Absorb ONLY non-transition sub-layer / minimum-dwell slivers (< max(min_layers * H, 0.36 mm))
    // BEFORE cosine ramps are protected, so we never re-introduce a steep cliff after ramp insertion.
    for _ in 0..4 {
        let mut changed = false;
        let mut idx = 0usize;
        while idx < segs.len() {
            let span = segs[idx].z1 - segs[idx].z0;
            let min_dwell = ((min_layers as f64) * segs[idx].h).max(0.36);
            if !segs[idx].locked
                && !segs[idx].is_transition
                && segs[idx].h < base_h - 0.004
                && span < min_dwell
                && segs.len() > 1
            {
                let left_ok = idx > 0 && !segs[idx - 1].locked && !segs[idx - 1].is_transition;
                let right_ok =
                    idx + 1 < segs.len() && !segs[idx + 1].locked && !segs[idx + 1].is_transition;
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
                }
            }
            idx += 1;
        }
        if !changed {
            break;
        }
        segs = merge_adjacent_segments(segs);
    }
    if segs.len() >= 2 {
        let last_i = segs.len() - 1;
        let prev_i = segs.len() - 2;
        if !segs[last_i].locked && !segs[prev_i].locked && segs[prev_i].h < segs[last_i].h - 0.004 {
            let tail_span = segs[last_i].z1 - segs[last_i].z0;
            let ext_lim = (6.0 * segs[prev_i].h).max(1.0);
            if tail_span <= ext_lim + 1e-6 {
                let z_end = segs[last_i].z1;
                segs[prev_i].z1 = z_end;
                segs.pop();
            }
        }
    }
    segs = merge_adjacent_segments(segs);

    let (smoothed_max_ratio, smoothed_max_delta) = measure_segments_worst_jump(&segs, base_h);

    // Step 3: Derive fully coupled process parameters (continuous squeeze caps, monotonic
    // base envelope, continuous line widths, CF-safe scarf steps across ALL heights)
    let is_high_sticky = classify_material_metal_stickiness(p.material_id) == MetalStickiness::High;
    let min_fine_h = segs
        .iter()
        .map(|s| s.h)
        .fold(base_h, f64::min)
        .min(base_h - 0.02);
    let thin_widths_map = calc_vlh_thin_layer_widths(
        p.material_id,
        min_fine_h.max(h_min_safe),
        d_noz,
        p.base_outer_wall_width_mm,
        p.base_inner_wall_width_mm,
        p.base_solid_infill_width_mm,
        p.base_sparse_infill_width_mm,
    )
    .unwrap_or_default();
    let thin_widths_ref = (
        thin_widths_map
            .get("outer_wall_line_width")
            .copied()
            .unwrap_or_else(|| round_n(0.95 * d_noz, 3)),
        thin_widths_map
            .get("inner_wall_line_width")
            .copied()
            .unwrap_or_else(|| round_n(0.90 * d_noz, 3)),
        thin_widths_map
            .get("internal_solid_infill_line_width")
            .copied()
            .unwrap_or_else(|| round_n(0.90 * d_noz, 3)),
        thin_widths_map
            .get("sparse_infill_line_width")
            .copied()
            .unwrap_or_else(|| round_n(0.90 * d_noz, 3)),
    );

    let speed_spec = get_safe_speed_material_spec(p.material_id).ok();
    let v_nonthin_cap = speed_spec.map_or(60.0, |sp| sp.v_outer_max_mm_s).min(60.0);
    let bore_mvs_default =
        speed_spec.map_or(mat.max_volumetric_speed_04mm, |sp| sp.mvs_mm3s) * (d_noz / 0.40).powi(2);
    let mvs_eff = p
        .max_volumetric_speed_mm3s
        .filter(|v| v.is_finite() && *v > 0.0)
        .map_or(bore_mvs_default, |v| v.min(bore_mvs_default));

    // Solve monotonic baseline speed envelope at base_h so NO thinner/transition band
    // can ever run faster than the base layer!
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
    let base_spd_rep = solve_safe_speed_budget(&base_sp_p).ok();

    let v_base_iw = p
        .base_inner_wall_speed_mm_s
        .unwrap_or_else(|| {
            base_spd_rep
                .as_ref()
                .map_or(95.0, |b| b.inner_wall_speed_mm_s)
        })
        .floor()
        .max(25.0);
    let v_base_sol = p
        .base_solid_infill_speed_mm_s
        .unwrap_or_else(|| {
            base_spd_rep
                .as_ref()
                .map_or(90.0, |b| b.internal_solid_infill_speed_mm_s)
        })
        .floor()
        .max(25.0);
    let v_base_sp = p
        .base_sparse_infill_speed_mm_s
        .unwrap_or_else(|| {
            base_spd_rep
                .as_ref()
                .map_or(110.0, |b| b.sparse_infill_speed_mm_s)
        })
        .floor()
        .max(30.0);
    let v_base_gap = p
        .base_gap_infill_speed_mm_s
        .unwrap_or_else(|| {
            base_spd_rep
                .as_ref()
                .map_or(85.0, |b| b.gap_infill_speed_mm_s)
        })
        .floor()
        .max(25.0);

    let s_base = calc_rounded_rect_spacing(p.base_outer_wall_width_mm, base_h)
        .unwrap_or(p.base_outer_wall_width_mm);
    let q_base = s_base * base_h * p.base_outer_wall_speed_mm_s;
    let v_thin_target_ceil = if v_nonthin_cap >= 50.0 && !mat.is_elastomer {
        let h_ref = min_fine_h.max(h_min_safe);
        let sqz_min = calc_continuous_squeeze_speed_cap(p.material_id, h_ref, d_noz, "outer_wall")
            .unwrap_or(66.0);
        75.0_f64
            .min(v_nonthin_cap * (base_h / h_ref.max(0.06)))
            .min(sqz_min)
    } else {
        v_nonthin_cap
    };

    let mut out_bands: Vec<VlhSmoothBand> = Vec::new();
    let mut band_ow_caps: Vec<f64> = Vec::new();
    let mut band_int_caps: Vec<(f64, f64, f64, f64)> = Vec::new();
    let quant_005 = |v: f64| -> f64 { round_n((v * 200.0).floor() / 200.0, 3) };

    for s in &segs {
        // Omit unmodified base-height spans (handled by global project_settings)
        if !s.locked && !s.is_transition && (s.h - base_h).abs() <= 0.004 {
            continue;
        }
        let h = s.h;
        let is_below_base = h < base_h - 0.004;

        // Smoothly interpolate line widths continuously between base_h and min_fine_h (0.005 mm quantized)
        // while strictly respecting High-stickiness W/H limits for all H <= 0.45 * D_n.
        let t_fine = if base_h > min_fine_h + 1e-6 && h < base_h {
            ((base_h - h) / (base_h - min_fine_h)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mut w_ow = quant_005(
            p.base_outer_wall_width_mm + t_fine * (thin_widths_ref.0 - p.base_outer_wall_width_mm),
        );
        let mut w_iw = quant_005(
            p.base_inner_wall_width_mm + t_fine * (thin_widths_ref.1 - p.base_inner_wall_width_mm),
        );
        let sol_range_cap = round_n(1.125 * d_noz, 3);
        let mut w_sol = quant_005(
            p.base_solid_infill_width_mm.min(sol_range_cap)
                + t_fine
                    * (thin_widths_ref.2.min(sol_range_cap)
                        - p.base_solid_infill_width_mm.min(sol_range_cap)),
        );
        let mut w_sp = quant_005(
            p.base_sparse_infill_width_mm
                + t_fine * (thin_widths_ref.3 - p.base_sparse_infill_width_mm),
        );

        if is_below_base
            && let Ok(wmap) =
                calc_vlh_thin_layer_widths(p.material_id, h, d_noz, w_ow, w_iw, w_sol, w_sp)
        {
            if let Some(&c_ow) = wmap.get("outer_wall_line_width") {
                w_ow = w_ow.min(c_ow);
            }
            if let Some(&c_iw) = wmap.get("inner_wall_line_width") {
                w_iw = w_iw.min(c_iw);
            }
            if let Some(&c_sol) = wmap.get("internal_solid_infill_line_width") {
                w_sol = w_sol.min(c_sol);
            }
            if let Some(&c_sp) = wmap.get("sparse_infill_line_width") {
                w_sp = w_sp.min(c_sp);
            }
        }
        // Global solid width floor for non-thin bands (no narrow-width leakage)
        if h > 0.36 * d_noz + 1e-6 {
            w_sol = w_sol.max(round_n(1.00 * d_noz, 3));
        }

        // Continuous squeeze caps + monotonic baseline envelope (no thin/transition band faster than base!)
        let mut sp_p = SafeSpeedParams::defaults_for(p.material_id);
        sp_p.bed_type = p.bed_type;
        sp_p.nozzle_diameter_mm = d_noz;
        sp_p.layer_height_mm = h;
        sp_p.max_volumetric_speed_mm3s = Some(mvs_eff);
        sp_p.outer_wall_line_width_mm = w_ow;
        sp_p.inner_wall_line_width_mm = Some(w_iw);
        sp_p.internal_solid_infill_line_width_mm = w_sol;
        sp_p.sparse_infill_line_width_mm = w_sp;
        sp_p.max_internal_mvs_ratio = Some(0.75);

        let spd = solve_safe_speed_budget(&sp_p).ok();
        let sqz_ow = is_below_base
            .then(|| calc_continuous_squeeze_speed_cap(p.material_id, h, d_noz, "outer_wall").ok())
            .flatten();
        let sqz_iw = is_below_base
            .then(|| calc_continuous_squeeze_speed_cap(p.material_id, h, d_noz, "inner_wall").ok())
            .flatten();
        let sqz_sol = is_below_base
            .then(|| {
                calc_continuous_squeeze_speed_cap(p.material_id, h, d_noz, "internal_solid").ok()
            })
            .flatten();
        let sqz_sp = is_below_base
            .then(|| {
                calc_continuous_squeeze_speed_cap(p.material_id, h, d_noz, "sparse_infill").ok()
            })
            .flatten();
        let sqz_gap = is_below_base
            .then(|| calc_continuous_squeeze_speed_cap(p.material_id, h, d_noz, "gap_infill").ok())
            .flatten();

        let s_h = calc_rounded_rect_spacing(w_ow, h).unwrap_or(w_ow);
        let area_h = (s_h * h).max(1e-9);
        let v_mvs_ow = (0.65 * mvs_eff) / area_h;
        let v_iso = q_base / area_h;
        // Continuous outer-wall target between base_outer_wall_speed and thin iso ceiling (no 53->63->54 spike)
        let v_ow_interp = p.base_outer_wall_speed_mm_s
            + t_fine * (v_thin_target_ceil - p.base_outer_wall_speed_mm_s);
        let band_ow_ceil = if is_below_base {
            if v_nonthin_cap >= 50.0 && !mat.is_elastomer {
                v_ow_interp
                    .max(p.base_outer_wall_speed_mm_s)
                    .min(75.0)
                    .min(v_nonthin_cap * (base_h / h.max(0.06)))
                    .min(sqz_ow.unwrap_or(75.0))
                    .min(v_thin_target_ceil)
            } else {
                v_nonthin_cap.min(sqz_ow.unwrap_or(v_nonthin_cap))
            }
        } else {
            v_nonthin_cap
        };
        let v_ow_floor = p.base_outer_wall_speed_mm_s.clamp(10.0, 20.0);
        let eff_ow_cap = band_ow_ceil
            .min(v_mvs_ow)
            .min(
                if h > crate::physics::VLH_THIN_LAYER_MAX_H_NOZZLE_RATIO * d_noz + 1e-6 {
                    v_nonthin_cap
                } else {
                    f64::INFINITY
                },
            )
            .floor()
            .max(v_ow_floor);
        let v_ow = if is_below_base {
            v_iso.min(eff_ow_cap).floor().max(v_ow_floor)
        } else {
            p.base_outer_wall_speed_mm_s
                .min(eff_ow_cap)
                .floor()
                .max(v_ow_floor)
        };

        let iw_cap = v_base_iw
            .min(spd.as_ref().map_or(65.0, |b| b.inner_wall_speed_mm_s))
            .min(sqz_iw.unwrap_or(1e6))
            .floor()
            .max(25.0);
        let sol_cap = v_base_sol
            .min(
                spd.as_ref()
                    .map_or(60.0, |b| b.internal_solid_infill_speed_mm_s),
            )
            .min(sqz_sol.unwrap_or(1e6))
            .floor()
            .max(25.0);
        let sp_cap = v_base_sp
            .min(spd.as_ref().map_or(75.0, |b| b.sparse_infill_speed_mm_s))
            .min(sqz_sp.unwrap_or(1e6))
            .floor()
            .max(30.0);
        let gap_cap = v_base_gap
            .min(spd.as_ref().map_or(60.0, |b| b.gap_infill_speed_mm_s))
            .min(sqz_gap.unwrap_or(1e6))
            .floor()
            .max(25.0);

        // Scarf clearance across ALL layer heights: High stickiness ALWAYS disables inner-wall scarf
        // (SCARF-STICKY-IW-01); CF enforces Δz>=8.5 μm & ΔL>=max(1.0, 1.15*flat_w) on ALL bands.
        let (sc_inner, sc_start_pct, sc_steps, dz_um) = if is_high_sticky {
            let (inner_on, start_str) = calc_vlh_scarf_clearance_override(p.material_id, h, d_noz)
                .ok()
                .flatten()
                .unwrap_or((false, if is_cf { "15%".into() } else { "8%".into() }));
            let start_pct = start_str.trim_end_matches('%').parse::<i32>().unwrap_or(15);
            let (safe_steps, step_dz) = calc_cf_safe_scarf_steps_with_length(
                h,
                start_pct,
                p.base_scarf_steps,
                p.scarf_min_length_mm,
                d_noz,
                is_cf,
            );
            (Some(inner_on), Some(start_pct), Some(safe_steps), step_dz)
        } else {
            let default_start = if is_cf { 15 } else { 8 };
            let cf_need_pct = if is_cf && h * (default_start as f64) * 10.0 < 24.0 - 1e-6 {
                Some(((24.0 / (h * 10.0)).ceil() as i32).clamp(default_start, 35))
            } else {
                None
            };
            let eff_start = cf_need_pct.unwrap_or(default_start);
            let (safe_steps, step_dz) = calc_cf_safe_scarf_steps_with_length(
                h,
                eff_start,
                p.base_scarf_steps,
                p.scarf_min_length_mm,
                d_noz,
                is_cf,
            );
            (
                None,
                cf_need_pct,
                (safe_steps != p.base_scarf_steps).then_some(safe_steps),
                step_dz,
            )
        };

        band_ow_caps.push(eff_ow_cap);
        band_int_caps.push((iw_cap, sol_cap, sp_cap, gap_cap));
        out_bands.push(VlhSmoothBand {
            min_z_mm: round_n(s.z0, 2),
            max_z_mm: round_n(s.z1, 2),
            layer_height_mm: h,
            is_transition: s.is_transition,
            locked: s.locked,
            outer_wall_line_width_mm: w_ow,
            inner_wall_line_width_mm: w_iw,
            internal_solid_infill_line_width_mm: w_sol,
            sparse_infill_line_width_mm: w_sp,
            outer_wall_speed_mm_s: v_ow,
            inner_wall_speed_mm_s: iw_cap,
            internal_solid_infill_speed_mm_s: sol_cap,
            sparse_infill_speed_mm_s: sp_cap,
            gap_infill_speed_mm_s: gap_cap,
            seam_slope_inner_walls: sc_inner,
            seam_slope_start_height_pct: sc_start_pct,
            seam_slope_steps: sc_steps,
            scarf_step_dz_um: dz_um,
        });
    }

    // Bidirectional Lipschitz smoothing across ALL 5 speeds (|ΔV_ow| <= 12, |ΔV_int| <= 18 mm/s),
    // never exceeding any band's continuous squeeze / MVS / base cap.
    let max_dv_ow = VLH_SMOOTH_TARGET_OW_SPEED_STEP_MM_S;
    let max_dv_int = VLH_SMOOTH_TARGET_INT_SPEED_STEP_MM_S;
    let base_v = p.base_outer_wall_speed_mm_s;
    let n_bands = out_bands.len();
    for _ in 0..6 {
        // Forward pass
        let mut prev_z = init_h;
        let mut prev_ow = base_v;
        let mut prev_iw = v_base_iw;
        let mut prev_sol = v_base_sol;
        let mut prev_sp = v_base_sp;
        let mut prev_gap = v_base_gap;
        for idx in 0..n_bands {
            let b = &mut out_bands[idx];
            let gap = b.min_z_mm - prev_z > 0.15;
            let (r_ow, r_iw, r_sol, r_sp, r_gap) = if gap {
                (base_v, v_base_iw, v_base_sol, v_base_sp, v_base_gap)
            } else {
                (prev_ow, prev_iw, prev_sol, prev_sp, prev_gap)
            };
            if !b.locked {
                let (c_iw, c_sol, c_sp, c_gap) = band_int_caps[idx];
                b.outer_wall_speed_mm_s = b
                    .outer_wall_speed_mm_s
                    .min((r_ow + max_dv_ow).floor())
                    .max((r_ow - max_dv_ow).ceil().min(band_ow_caps[idx]));
                b.inner_wall_speed_mm_s = b
                    .inner_wall_speed_mm_s
                    .min((r_iw + max_dv_int).floor())
                    .max((r_iw - max_dv_int).ceil().min(c_iw));
                b.internal_solid_infill_speed_mm_s = b
                    .internal_solid_infill_speed_mm_s
                    .min((r_sol + max_dv_int).floor())
                    .max((r_sol - max_dv_int).ceil().min(c_sol));
                b.sparse_infill_speed_mm_s = b
                    .sparse_infill_speed_mm_s
                    .min((r_sp + max_dv_int).floor())
                    .max((r_sp - max_dv_int).ceil().min(c_sp));
                b.gap_infill_speed_mm_s = b
                    .gap_infill_speed_mm_s
                    .min((r_gap + max_dv_int).floor())
                    .max((r_gap - max_dv_int).ceil().min(c_gap));
                // Strictly clamp below physical caps after bidirectional relaxation
                b.outer_wall_speed_mm_s = b.outer_wall_speed_mm_s.min(band_ow_caps[idx]);
                b.inner_wall_speed_mm_s = b.inner_wall_speed_mm_s.min(c_iw);
                b.internal_solid_infill_speed_mm_s = b.internal_solid_infill_speed_mm_s.min(c_sol);
                b.sparse_infill_speed_mm_s = b.sparse_infill_speed_mm_s.min(c_sp);
                b.gap_infill_speed_mm_s = b.gap_infill_speed_mm_s.min(c_gap);
            }
            prev_z = b.max_z_mm;
            if b.locked {
                prev_ow = base_v;
                prev_iw = v_base_iw;
                prev_sol = v_base_sol;
                prev_sp = v_base_sp;
                prev_gap = v_base_gap;
            } else {
                prev_ow = b.outer_wall_speed_mm_s;
                prev_iw = b.inner_wall_speed_mm_s;
                prev_sol = b.internal_solid_infill_speed_mm_s;
                prev_sp = b.sparse_infill_speed_mm_s;
                prev_gap = b.gap_infill_speed_mm_s;
            }
        }
        // Backward pass (anchor to last band when it extends to z_max, so top fine sections don't drop to base+12=52)
        let (mut next_z, mut next_ow, mut next_iw, mut next_sol, mut next_sp, mut next_gap) =
            if let Some(last) = out_bands.last()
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
                (z_max, base_v, v_base_iw, v_base_sol, v_base_sp, v_base_gap)
            };
        for idx in (0..n_bands).rev() {
            let b = &mut out_bands[idx];
            let gap = next_z - b.max_z_mm > 0.15;
            let (r_ow, r_iw, r_sol, r_sp, r_gap) = if gap {
                (base_v, v_base_iw, v_base_sol, v_base_sp, v_base_gap)
            } else {
                (next_ow, next_iw, next_sol, next_sp, next_gap)
            };
            if !b.locked {
                let (c_iw, c_sol, c_sp, c_gap) = band_int_caps[idx];
                b.outer_wall_speed_mm_s = b
                    .outer_wall_speed_mm_s
                    .min((r_ow + max_dv_ow).floor())
                    .max((r_ow - max_dv_ow).ceil().min(band_ow_caps[idx]));
                b.inner_wall_speed_mm_s = b
                    .inner_wall_speed_mm_s
                    .min((r_iw + max_dv_int).floor())
                    .max((r_iw - max_dv_int).ceil().min(c_iw));
                b.internal_solid_infill_speed_mm_s = b
                    .internal_solid_infill_speed_mm_s
                    .min((r_sol + max_dv_int).floor())
                    .max((r_sol - max_dv_int).ceil().min(c_sol));
                b.sparse_infill_speed_mm_s = b
                    .sparse_infill_speed_mm_s
                    .min((r_sp + max_dv_int).floor())
                    .max((r_sp - max_dv_int).ceil().min(c_sp));
                b.gap_infill_speed_mm_s = b
                    .gap_infill_speed_mm_s
                    .min((r_gap + max_dv_int).floor())
                    .max((r_gap - max_dv_int).ceil().min(c_gap));
                b.outer_wall_speed_mm_s = b.outer_wall_speed_mm_s.min(band_ow_caps[idx]);
                b.inner_wall_speed_mm_s = b.inner_wall_speed_mm_s.min(c_iw);
                b.internal_solid_infill_speed_mm_s = b.internal_solid_infill_speed_mm_s.min(c_sol);
                b.sparse_infill_speed_mm_s = b.sparse_infill_speed_mm_s.min(c_sp);
                b.gap_infill_speed_mm_s = b.gap_infill_speed_mm_s.min(c_gap);
            }
            next_z = b.min_z_mm;
            if b.locked {
                next_ow = base_v;
                next_iw = v_base_iw;
                next_sol = v_base_sol;
                next_sp = v_base_sp;
                next_gap = v_base_gap;
            } else {
                next_ow = b.outer_wall_speed_mm_s;
                next_iw = b.inner_wall_speed_mm_s;
                next_sol = b.internal_solid_infill_speed_mm_s;
                next_sp = b.sparse_infill_speed_mm_s;
                next_gap = b.gap_infill_speed_mm_s;
            }
        }
    }

    if inserted_count > 0 {
        rationale.push(format!(
            "插入 {inserted_count} 段余弦过渡变层高区间: 相邻最大跳变比由 {raw_max_ratio:.2}x ({raw_max_delta:.3} mm) 收敛至 {smoothed_max_ratio:.2}x ({smoothed_max_delta:.3} mm)"
        ));
    } else {
        rationale.push(format!(
            "原始区间已满足平滑阈值 (最大比 {raw_max_ratio:.2}x <= {max_ratio:.2}x, 最大差 {raw_max_delta:.3} mm <= {max_delta:.3} mm)"
        ));
    }

    Ok(VlhSmoothCurveReport {
        material_id: mat.material_id,
        nozzle_diameter_mm: d_noz,
        base_layer_height_mm: base_h,
        z_buffer_mm: z_buf,
        z_max_mm: z_max,
        max_step_ratio_limit: max_ratio,
        max_step_delta_mm_limit: max_delta,
        raw_max_step_ratio: raw_max_ratio,
        raw_max_step_delta_mm: raw_max_delta,
        smoothed_max_step_ratio: smoothed_max_ratio,
        smoothed_max_step_delta_mm: smoothed_max_delta,
        transition_bands_inserted: inserted_count,
        bands: out_bands,
        rationale,
    })
}

/// Detect sloped/overhang/curved-chamfer Z-bands directly from a bed-aligned mesh
/// where fine variable layer height prevents stair-stepping and overhang curl.
#[must_use]
pub fn detect_mesh_vlh_target_bands(
    mesh: &MeshData,
    base_lh: f64,
    nozzle_diameter_mm: f64,
    material_id: &str,
) -> Vec<VlhTargetBand> {
    let Some((mn, mx)) = mesh.bbox() else {
        return Vec::new();
    };
    let z_min = mn[2];
    let z_max = mx[2] - z_min;
    let z_buf = round_n(base_lh + 2.0 * base_lh.min(0.20), 2);
    if z_max < z_buf + 2.0 {
        return Vec::new();
    }
    let h_min_safe = calc_vlh_min_safe_layer_height_mm(material_id, nozzle_diameter_mm)
        .unwrap_or(0.30 * nozzle_diameter_mm);
    let fine_h = round_n((0.60 * base_lh).max(h_min_safe), 2);
    if base_lh - fine_h < 0.03 {
        return Vec::new();
    }

    let bin_h = 1.0_f64;
    let n_bins = ((z_max / bin_h).ceil() as usize).clamp(1, 2000);
    let mut sloped_area = vec![0.0_f64; n_bins];
    let mut total_area = vec![0.0_f64; n_bins];

    for &[i0, i1, i2] in &mesh.tris {
        let p0 = mesh.verts[i0 as usize];
        let p1 = mesh.verts[i1 as usize];
        let p2 = mesh.verts[i2 as usize];
        let c = cross3(sub3(p1, p0), sub3(p2, p0));
        let len = norm3(c);
        if len <= 1e-9 {
            continue;
        }
        let area = 0.5 * len;
        let nz = c[2] / len;
        let abs_nz = nz.abs();
        let cz = ((p0[2] + p1[2] + p2[2]) / 3.0) - z_min;
        let bi = ((cz / bin_h).floor() as isize).clamp(0, (n_bins - 1) as isize) as usize;
        total_area[bi] += area;
        // Shallow/curved domes, chamfers, and >35 deg overhangs (0.20 <= |nz| <= 0.88)
        if (0.20..=0.88).contains(&abs_nz) {
            sloped_area[bi] += area;
        }
    }

    let mut raw_bands: Vec<(f64, f64)> = Vec::new();
    let mut open_start: Option<f64> = None;
    for bi in 0..n_bins {
        let zb0 = (bi as f64) * bin_h;
        let zb1 = ((bi + 1) as f64 * bin_h).min(z_max);
        let needs_fine = zb0 >= z_buf - 0.05
            && sloped_area[bi] >= 12.0
            && total_area[bi] > 1e-6
            && (sloped_area[bi] / total_area[bi]) >= 0.18;
        match (open_start, needs_fine) {
            (None, true) => open_start = Some(zb0.max(z_buf)),
            (Some(s), false) => {
                raw_bands.push((s, zb0));
                open_start = None;
            }
            (Some(s), true) if bi + 1 == n_bins => raw_bands.push((s, zb1)),
            _ => {}
        }
    }

    // Merge tiny gaps (< 2.5 mm) between consecutive fine bands to prevent oscillation
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (a, b) in raw_bands {
        if let Some(last) = merged.last_mut()
            && a - last.1 < 2.5
        {
            last.1 = b;
            continue;
        }
        if b - a >= 0.8 {
            merged.push((round_n(a, 2), round_n(b, 2)));
        }
    }

    merged
        .into_iter()
        .map(|(min_z_mm, max_z_mm)| VlhTargetBand {
            min_z_mm,
            max_z_mm,
            target_layer_height_mm: fine_h,
            locked: false,
            label: "auto_curved_overhang".into(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cosine_vlh_smoother_eliminates_020_to_012_cliff_and_guards_cf_scarf_steps() {
        let mut p = VlhSmoothingParams::defaults_for("bambu_petg_cf", 0.40, 60.0);
        p.bands.push(VlhTargetBand {
            min_z_mm: 8.0,
            max_z_mm: 30.0,
            target_layer_height_mm: 0.12,
            locked: false,
            label: "armor_rib".into(),
        });
        let rep = solve_vlh_smooth_curve(&p).expect("vlh smooth");
        assert!(
            rep.raw_max_step_ratio > 1.60,
            "raw jump should be ~1.67x, got {}",
            rep.raw_max_step_ratio
        );
        assert!(
            rep.smoothed_max_step_ratio <= VLH_SMOOTH_MAX_STEP_RATIO + 1e-4,
            "smoothed ratio {} > {}",
            rep.smoothed_max_step_ratio,
            VLH_SMOOTH_MAX_STEP_RATIO
        );
        assert!(
            rep.smoothed_max_step_delta_mm <= VLH_SMOOTH_MAX_STEP_DELTA_04MM + 1e-4,
            "smoothed delta {} > {}",
            rep.smoothed_max_step_delta_mm,
            VLH_SMOOTH_MAX_STEP_DELTA_04MM
        );
        assert!(rep.transition_bands_inserted >= 4);
        // Core fine band [8.0..30.0] preserved at 0.12 mm with CF-safe scarf step >= 7.5 um
        let fine = rep
            .bands
            .iter()
            .find(|b| (b.layer_height_mm - 0.12).abs() < 1e-4)
            .expect("core 0.12 band");
        assert!(fine.min_z_mm <= 8.01 && fine.max_z_mm >= 29.99);
        assert_eq!(fine.seam_slope_inner_walls, Some(false));
        assert!(
            fine.scarf_step_dz_um >= CF_SCARF_MIN_STEP_DZ_UM,
            "CF scarf dz_step {} < {}",
            fine.scarf_step_dz_um,
            CF_SCARF_MIN_STEP_DZ_UM
        );
        assert!(fine.seam_slope_steps.unwrap_or(15) <= 11);
        // Iso-volumetric outer-wall speed must stay near VLH squeeze cap (65..67 mm/s) so owQ <= 1.35x
        assert!(
            fine.outer_wall_speed_mm_s >= 65.0 && fine.outer_wall_speed_mm_s <= 67.2,
            "0.12mm iso-volumetric outer_wall_speed should be in [65, 67.2], got {}",
            fine.outer_wall_speed_mm_s
        );
        let q_base = calc_rounded_rect_spacing(p.base_outer_wall_width_mm, p.base_layer_height_mm)
            .unwrap()
            * p.base_layer_height_mm
            * p.base_outer_wall_speed_mm_s;
        let q_fine = calc_rounded_rect_spacing(fine.outer_wall_line_width_mm, fine.layer_height_mm)
            .unwrap()
            * fine.layer_height_mm
            * fine.outer_wall_speed_mm_s;
        assert!(
            q_base / q_fine <= 1.35,
            "iso-volumetric owQ ratio exceeded 1.35x: {:.3} ({q_base:.3} / {q_fine:.3})",
            q_base / q_fine
        );
        // Every adjacent transition must obey VLH-SMOOTH-02 speed & width continuity
        let mut prev_v = p.base_outer_wall_speed_mm_s;
        let mut prev_w = p.base_outer_wall_width_mm;
        for b in &rep.bands {
            assert!(
                (b.outer_wall_speed_mm_s - prev_v).abs() <= VLH_SMOOTH_MAX_OW_SPEED_STEP_MM_S,
                "adjacent speed jump too large: {prev_v} -> {}",
                b.outer_wall_speed_mm_s
            );
            assert!(
                (b.outer_wall_line_width_mm - prev_w).abs() <= VLH_SMOOTH_MAX_OW_WIDTH_STEP_MM,
                "adjacent width jump too large: {prev_w} -> {}",
                b.outer_wall_line_width_mm
            );
            prev_v = b.outer_wall_speed_mm_s;
            prev_w = b.outer_wall_line_width_mm;
        }
    }

    #[test]
    fn cosine_vlh_smoother_handles_016_buffer_and_sublayer_sliver_before_locked_bridge() {
        let mut p = VlhSmoothingParams::defaults_for("PLA", 0.40, 20.0);
        p.base_outer_wall_speed_mm_s = 38.0;
        p.bands.push(VlhTargetBand {
            min_z_mm: 0.20,
            max_z_mm: 0.68,
            target_layer_height_mm: 0.16,
            locked: false,
            label: "bottom_buffer".into(),
        });
        p.bands.push(VlhTargetBand {
            min_z_mm: 0.68,
            max_z_mm: 1.00,
            target_layer_height_mm: 0.12,
            locked: false,
            label: "fine_chamfer".into(),
        });
        p.bands.push(VlhTargetBand {
            min_z_mm: 1.05,
            max_z_mm: 1.75,
            target_layer_height_mm: 0.20,
            locked: true,
            label: "bridge".into(),
        });
        let rep = solve_vlh_smooth_curve(&p).expect("vlh smooth tight bridge");
        assert!(
            rep.smoothed_max_step_ratio <= VLH_SMOOTH_MAX_STEP_RATIO + 1e-4,
            "smoothed ratio {} > {} (bands={:?})",
            rep.smoothed_max_step_ratio,
            VLH_SMOOTH_MAX_STEP_RATIO,
            rep.bands
                .iter()
                .map(|b| (b.min_z_mm, b.max_z_mm, b.layer_height_mm))
                .collect::<Vec<_>>()
        );
        assert!(
            rep.smoothed_max_step_delta_mm <= VLH_SMOOTH_MAX_STEP_DELTA_04MM + 1e-4,
            "smoothed delta {} > {}",
            rep.smoothed_max_step_delta_mm,
            VLH_SMOOTH_MAX_STEP_DELTA_04MM
        );
    }

    #[test]
    fn vlh_smoothing_respects_pla_scarf_bounds_and_hotend_mvs_cap_on_large_nozzles() {
        // Low-stickiness PLA must never disable seam_slope_inner_walls or push start_height > 15%
        let mut pla = VlhSmoothingParams::defaults_for("PLA", 0.40, 35.0);
        pla.base_outer_wall_speed_mm_s = 55.0;
        pla.bands.push(VlhTargetBand {
            min_z_mm: 10.0,
            max_z_mm: 30.0,
            target_layer_height_mm: 0.12,
            locked: false,
            label: "dome".into(),
        });
        let pla_rep = solve_vlh_smooth_curve(&pla).expect("pla vlh smooth");
        for b in &pla_rep.bands {
            assert_eq!(
                b.seam_slope_inner_walls, None,
                "PLA thin band must not disable inner-wall scarf (SC-05)"
            );
            assert_eq!(
                b.seam_slope_start_height_pct, None,
                "PLA thin band must not override start_height beyond SC-09h"
            );
        }

        // 0.8 mm PLA capped by 65 mm^3/s hotend MVS must keep inner-wall speed under hotend SPD-04 cap
        let mut p08 = VlhSmoothingParams::defaults_for("PLA", 0.80, 40.0);
        p08.base_outer_wall_speed_mm_s = 55.0;
        p08.max_volumetric_speed_mm3s = Some(65.0);
        p08.bands.push(VlhTargetBand {
            min_z_mm: 16.0,
            max_z_mm: 35.0,
            target_layer_height_mm: 0.24,
            locked: false,
            label: "dome_08".into(),
        });
        let rep08 = solve_vlh_smooth_curve(&p08).expect("0.8mm pla vlh smooth");
        let mut prev_v = p08.base_outer_wall_speed_mm_s;
        for b in &rep08.bands {
            assert!(
                (b.outer_wall_speed_mm_s - prev_v).abs() <= VLH_SMOOTH_MAX_OW_SPEED_STEP_MM_S,
                "0.8mm adjacent outer-wall speed jump too large: {prev_v} -> {}",
                b.outer_wall_speed_mm_s
            );
            // Hotend MVS=65 mm^3/s with 0.75 internal margin caps 0.35mm inner wall <= 180 mm/s
            if b.layer_height_mm >= 0.34 {
                assert!(
                    b.inner_wall_speed_mm_s <= 178.0,
                    "0.8mm inner_wall_speed {} exceeded 65 mm^3/s hotend cap",
                    b.inner_wall_speed_mm_s
                );
            }
            prev_v = b.outer_wall_speed_mm_s;
        }
        assert!(
            (p08.base_outer_wall_speed_mm_s - prev_v).abs() <= VLH_SMOOTH_MAX_OW_SPEED_STEP_MM_S,
            "0.8mm exit outer-wall speed jump too large: {prev_v} -> {}",
            p08.base_outer_wall_speed_mm_s
        );
    }
}
