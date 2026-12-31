//! Pure-Rust Stage-2 G-code text parser & telemetry kernel (zero `unsafe`, zero PyO3).
//!
//! 1-to-1 faithful port of `solidware/packages/hardware-kit-rs/src/gcode_text.rs`.

use std::collections::BTreeMap;
use std::f64::consts::PI;

use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

#[inline]
fn round_ties_even(v: f64) -> f64 {
    v.round_ties_even()
}

#[inline]
fn round_ndigits(v: f64, scale: f64) -> f64 {
    (v * scale).round_ties_even() / scale
}

#[inline]
pub(crate) fn parse_f64_trim(s: &str) -> Option<f64> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    match fast_float2::parse::<f64, _>(trimmed) {
        Ok(v) if v.is_finite() => Some(v),
        _ => None,
    }
}

pub(crate) fn weighted_quantile(samples: &mut [(f64, f64)], q: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    samples.sort_by(|a, b| a.0.total_cmp(&b.0));
    let total_w: f64 = samples.iter().map(|p| p.1).sum();
    if total_w <= 0.0 {
        let max_i = samples.len() - 1;
        let idx = (round_ties_even(q * (max_i as f64)) as isize).clamp(0, max_i as isize) as usize;
        return samples[idx].0;
    }
    let target = q.clamp(0.0, 1.0) * total_w;
    let mut acc = 0.0;
    for &(val, w) in samples.iter() {
        acc += w;
        if acc >= target {
            return val;
        }
    }
    samples.last().unwrap().0
}

#[inline]
fn pack_cell_1mm(x: f64, y: f64) -> i64 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    ((ix as i64) << 32) | ((iy as u32) as i64)
}

#[inline]
fn is_bridge_feat(feat: &str) -> bool {
    matches!(feat, "Bridge" | "Internal bridge")
}

#[inline]
fn is_sealing_feat(feat: &str) -> bool {
    matches!(feat, "Internal solid infill" | "Top surface")
}

struct SealingSeg {
    speed_mm_s: f64,
    width_mm: f64,
    seg_len_mm: f64,
    de: f64,
    is_top: bool,
    cells: [i64; 3],
}

struct ObjLayerBridgeRecord {
    z_mm: f64,
    z_key: i64,
    obj_layer_seq_idx: usize,
    obj_dz: f64,
    bridge_e_mm: f64,
    bridge_max_seg_mm: f64,
    bridge_internal_e_mm: f64,
    bridge_speeds: Vec<(f64, f64)>,
    bridge_widths: Vec<(f64, f64)>,
    bridge_cells: FxHashSet<i64>,
    sealing_segs: Vec<SealingSeg>,
}

fn sample_seg_cells_1mm(x0: f64, y0: f64, x1: f64, y1: f64, out: &mut FxHashSet<i64>) {
    let ds = (x1 - x0).hypot(y1 - y0);
    let steps = (ds.ceil() as usize).clamp(1, 256);
    let inv = 1.0 / (steps as f64);
    for k in 0..=steps {
        let t = (k as f64) * inv;
        out.insert(pack_cell_1mm(x0 + (x1 - x0) * t, y0 + (y1 - y0) * t));
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BridgePostLayerEvent {
    pub offset: usize,
    pub z_mm: f64,
    pub layer_height_mm: f64,
    pub sealing_e_mm: f64,
    pub internal_solid_e_mm: f64,
    pub p95_speed_mm_s: f64,
    pub overspeed_e_pct: f64,
    pub mean_line_width_mm: f64,
    pub p95_line_width_mm: f64,
    pub internal_solid_mean_line_width_mm: f64,
    pub internal_solid_p90_line_width_mm: f64,
    pub has_top_surface: bool,
    #[serde(default)]
    pub plate_layer_seal_len_mm: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BridgeEventRecord {
    pub object_id: String,
    pub object_name: String,
    pub z_mm: f64,
    pub layer_height_mm: f64,
    pub bridge_kind: String,
    pub bridge_e_mm: f64,
    pub bridge_max_seg_mm: f64,
    pub bridge_p95_speed_mm_s: f64,
    pub bridge_mean_line_width_mm: f64,
    pub post_layers: Vec<BridgePostLayerEvent>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawGcodeTextMetrics {
    pub filament_diameter_mm: f64,
    pub layer_count: usize,
    pub pause_count_gcode: usize,
    pub filament_change_count: usize,
    pub total_e: f64,
    pub feat_e: BTreeMap<String, f64>,
    pub peak_q: f64,
    pub peak_feat: String,
    pub peak_feed: f64,
    pub p99_q: f64,
    pub overhang_fan_events: usize,
    pub fan_speed_changes: usize,
    pub max_fan_changes_single_layer: usize,
    pub observed_lhs: Vec<f64>,
    pub thin_bridge_cnt: usize,
    pub thin_bridge_e: f64,
    pub thin_bridge_buckets: Vec<(String, f64, f64, f64, usize)>,
    pub bridge_events: Vec<BridgeEventRecord>,
    pub ow_q_p25: f64,
    pub ow_q_p90: f64,
    pub ow_q_ratio: f64,
    pub has_ow_medians: bool,
    pub mean_iw_w: f64,
    pub mean_iw_weld: f64,
    pub inner_w_e_sum: f64,
    pub solid_infill_flow_pack_p95: f64,
    pub solid_infill_overpack_e_pct: f64,
    pub mean_solid_infill_weld_ratio: f64,
    pub solid_infill_e_sum: f64,
    pub thin_p95_aspect: f64,
    pub thin_overwide_pct: f64,
    pub thin_aspect_e_total: f64,
    pub long_travel_count: usize,
    pub long_travel_retracted_count: usize,
    pub long_travel_retraction_coverage_pct: f64,
    pub travel_speed_p50_mm_s: f64,
    pub top_surface_q_p95: f64,
    pub bottom_surface_q_p95: f64,
    pub internal_solid_q_p95: f64,
    pub aux_fan_body_max_pct: f64,
    pub aux_fan_body_events: usize,
    pub airduct_mode_seen: Option<String>,
    pub right_filter_fan_body_max_pct: f64,
    pub left_aux_fan_body_max_pct: f64,
    pub left_aux_fan_body_events: usize,
    pub exhaust_fan_body_max_pct: f64,
    pub m142_commands: Vec<String>,
    pub fake_end_macro_detected: bool,
    pub normal_layer_fan_p50_pct: f64,
    pub normal_layer_fan_p90_pct: f64,
    pub inner_wall_q_p95_mm3_s: f64,
    pub top_surface_shatter_object_id: Option<String>,
    pub top_surface_shatter_layer: usize,
    pub top_surface_shatter_z_mm: f64,
    pub top_surface_shatter_segs: usize,
    pub top_surface_shatter_reversals: usize,
    pub top_surface_shatter_reversal_pct: f64,
    #[serde(default)]
    pub total_extrusion_len_m: f64,
    #[serde(default)]
    pub actual_wh_gt35_len_m: f64,
    #[serde(default)]
    pub actual_wh_gt40_len_m: f64,
    #[serde(default)]
    pub actual_lw_over_126dn_len_m: f64,
    #[serde(default)]
    pub actual_max_wh: f64,
    #[serde(default)]
    pub actual_max_lw_mm: f64,
    #[serde(default)]
    pub inner_wall_scarf_len_m: f64,
    #[serde(default)]
    pub wipe_block_count: usize,
    #[serde(default)]
    pub wipe_per_layer_p95: f64,
    #[serde(default)]
    pub q_gt_82pct_mvs_len_m: f64,
    #[serde(default)]
    pub q_gt_95_len_m: f64,
    #[serde(default)]
    pub max_inner_wall_speed_mm_s: f64,
    #[serde(default)]
    pub inner_wall_shear_p95_s_inv: f64,
    #[serde(default)]
    pub max_inner_wall_shear_s_inv: f64,
    #[serde(default)]
    pub max_iw_speed_jump_mm_s: f64,
    #[serde(default)]
    pub total_retraction_count: usize,
    #[serde(default)]
    pub unwiped_retraction_count: usize,
    #[serde(default)]
    pub unwiped_retraction_pct: f64,
    #[serde(default)]
    pub max_chained_travel_mm: f64,
    #[serde(default)]
    pub chained_travel_gt_40mm_count: usize,
    #[serde(default)]
    pub max_chained_detour_mm: f64,
    #[serde(default)]
    pub chained_detour_gt_80mm_count: usize,
    #[serde(default)]
    pub max_single_layer_crawl_dwell_s: f64,
    #[serde(default)]
    pub worst_crawl_dwell_layer: usize,
    #[serde(default)]
    pub worst_crawl_dwell_z_mm: f64,
    #[serde(default)]
    pub vlh_churn_window_z_start: f64,
    #[serde(default)]
    pub vlh_churn_window_z_end: f64,
    #[serde(default)]
    pub vlh_churn_switches: usize,
    #[serde(default)]
    pub vlh_churn_reversals: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct GcodeTextKernelOptions {
    pub filament_diameter_mm: f64,
    pub normal_fan_max_pct: Option<f64>,
    pub overhang_fan_pct: Option<f64>,
    pub fan_change_min_delta_pct: f64,
    pub min_segment_length_for_flow_mm: f64,
    pub thin_layer_bridge_threshold_mm: f64,
    pub thin_layer_aspect_max_layer_h_mm: f64,
    pub thin_layer_overwide_aspect_threshold: f64,
    pub substantial_bridge_min_e_mm: f64,
    pub substantial_bridge_min_span_mm: f64,
    pub post_bridge_max_layers: usize,
    pub post_bridge_overspeed_mm_s: f64,
    pub nozzle_diameter_mm: f64,
    pub mvs_mm3s_limit: Option<f64>,
}

impl Default for GcodeTextKernelOptions {
    fn default() -> Self {
        Self {
            filament_diameter_mm: 1.75,
            normal_fan_max_pct: None,
            overhang_fan_pct: None,
            fan_change_min_delta_pct: 20.0,
            min_segment_length_for_flow_mm: 0.20,
            thin_layer_bridge_threshold_mm: 0.175,
            thin_layer_aspect_max_layer_h_mm: 0.15,
            thin_layer_overwide_aspect_threshold: 3.85,
            substantial_bridge_min_e_mm: 1.5,
            substantial_bridge_min_span_mm: 4.0,
            post_bridge_max_layers: 4,
            post_bridge_overspeed_mm_s: 15.0,
            nozzle_diameter_mm: 0.40,
            mvs_mm3s_limit: None,
        }
    }
}

pub fn analyze_gcode_text_core(
    gcode_text: &str,
    opts: &GcodeTextKernelOptions,
) -> RawGcodeTextMetrics {
    let mut filament_diameter_mm = opts.filament_diameter_mm;
    for hline in gcode_text.lines().take(80) {
        if let Some(rest) = hline.strip_prefix("; filament_diameter:") {
            if let Some(fd) = parse_f64_trim(rest)
                && (1.0..=3.5).contains(&fd)
            {
                filament_diameter_mm = fd;
            }
            break;
        }
    }

    let a_fil = PI * (filament_diameter_mm * 0.5).powi(2);

    let (detect_overhang_surge, surge_pwm_thresh) =
        match (opts.normal_fan_max_pct, opts.overhang_fan_pct) {
            (Some(nmax), Some(ov)) => {
                if ov <= nmax + 5.0 {
                    (false, 256.0)
                } else {
                    let mid = nmax + 0.5 * (ov - nmax);
                    (true, mid * 2.55)
                }
            }
            _ => (true, 153.0),
        };
    let fan_delta_pwm = opts.fan_change_min_delta_pct * 2.55;

    let mut first_change_layer_line: Option<usize> = None;
    let mut last_end_macro_line: Option<usize> = None;
    let mut pre_in_config_block = false;
    for (line_idx, raw_line) in gcode_text.lines().enumerate() {
        if raw_line.starts_with("; CONFIG_BLOCK_START") {
            pre_in_config_block = true;
            continue;
        }
        if raw_line.starts_with("; CONFIG_BLOCK_END") {
            pre_in_config_block = false;
            continue;
        }
        if pre_in_config_block {
            continue;
        }
        if first_change_layer_line.is_none()
            && (raw_line.starts_with("; CHANGE_LAYER") || raw_line.starts_with("; LAYER_CHANGE"))
        {
            first_change_layer_line = Some(line_idx);
        }
        if first_change_layer_line.is_some()
            && raw_line.starts_with("; MACHINE_END_GCODE")
            && !raw_line.starts_with("; MACHINE_END_GCODE_END")
        {
            last_end_macro_line = Some(line_idx);
        }
    }

    let mut in_body = false;
    let mut in_config_block = false;
    let mut seen_any_end_macro = false;
    let mut fake_end_macro_detected = false;
    let mut extrusion_after_last_end_macro = false;
    let mut cur_m145_mode: Option<i64> = None;
    let mut body_saw_m145_cooling = false;
    let mut body_saw_m145_retention = false;
    let mut cur_p2_fan_pct = 0.0_f64;
    let mut cur_p10_fan_pct = 0.0_f64;
    let mut cur_p3_fan_pct = 0.0_f64;
    let mut aux_episode_counted = false;
    let mut left_aux_episode_counted = false;
    let mut aux_fan_body_max_pct = 0.0_f64;
    let mut aux_fan_body_events: usize = 0;
    let mut right_filter_fan_body_max_pct = 0.0_f64;
    let mut left_aux_fan_body_max_pct = 0.0_f64;
    let mut left_aux_fan_body_events: usize = 0;
    let mut exhaust_fan_body_max_pct = 0.0_f64;
    let mut m142_commands: Vec<String> = Vec::new();
    let mut tail_aux_max_pct = 0.0_f64;
    let mut tail_aux_events: usize = 0;
    let mut tail_left_aux_max_pct = 0.0_f64;
    let mut tail_left_aux_events: usize = 0;
    let mut normal_wall_fan_samples_all: Vec<(f64, f64)> = Vec::with_capacity(16384);
    let mut normal_wall_fan_samples_filtered: Vec<(f64, f64)> = Vec::with_capacity(16384);
    let mut normal_wall_total_ds = 0.0_f64;
    let mut normal_wall_skipped_ohc_ds = 0.0_f64;
    let mut inner_wall_qs: Vec<(f64, f64)> = Vec::with_capacity(16384);
    let mut relative_e = true;
    let mut cur_feat: &str = "";
    let mut x = 0.0_f64;
    let mut y = 0.0_f64;
    let mut zc = 0.0_f64;
    let mut e_abs = 0.0_f64;
    let mut f_mm_min = 0.0_f64;

    let mut feat_e: FxHashMap<String, f64> = FxHashMap::default();
    let mut total_e = 0.0_f64;
    let mut flow_samples: Vec<f64> = Vec::with_capacity(65536);
    let mut peak_q = 0.0_f64;
    let mut peak_feat: String = String::new();
    let mut peak_feed = 0.0_f64;

    let mut overhang_fan_events: usize = 0;
    let mut fan_speed_changes: usize = 0;
    let mut last_fan_pwm: Option<f64> = None;
    let mut pending_fan_pwm: Option<f64> = None;
    let mut cur_layer_fan_changes: usize = 0;
    let mut max_fan_changes_single_layer: usize = 0;

    let flush_pending_fan = |pending: &mut Option<f64>,
                             last: &mut Option<f64>,
                             total_changes: &mut usize,
                             layer_changes: &mut usize,
                             ov_events: &mut usize| {
        if let Some(sv) = pending.take() {
            if let Some(prev) = *last
                && (sv - prev).abs() >= fan_delta_pwm
            {
                *total_changes += 1;
                *layer_changes += 1;
            }
            *last = Some(sv);
            if detect_overhang_surge && sv >= surge_pwm_thresh {
                *ov_events += 1;
            }
        }
    };

    let mut layer_count: usize = 0;
    let mut observed_lhs_i: FxHashSet<i64> = FxHashSet::default();
    let mut pause_count_gcode: usize = 0;
    let mut filament_change_count: usize = 0;

    let mut cur_layer_base_h = 0.0_f64;
    let mut cur_feat_lh = 0.0_f64;
    let mut layer_base_h_set = false;
    let mut cur_z_height: Option<f64> = None;
    let mut cur_obj_id: &str = "";
    let mut obj_last_z: FxHashMap<String, f64> = FxHashMap::default();
    let mut obj_layer_h: FxHashMap<String, f64> = FxHashMap::default();
    let mut cur_line_w = 0.0_f64;

    let mut obj_bridge_layers: FxHashMap<String, Vec<ObjLayerBridgeRecord>> = FxHashMap::default();
    let mut obj_layer_seq: FxHashMap<String, (i64, usize)> = FxHashMap::default();
    let mut obj_last_bridge_seq: FxHashMap<String, usize> = FxHashMap::default();

    let mut thin_bridge_layers: FxHashSet<(String, usize)> = FxHashSet::default();
    let mut thin_bridge_e = 0.0_f64;
    let mut thin_bridge_buckets: FxHashMap<(String, i64, i64), (f64, usize)> = FxHashMap::default();

    let mut cur_layer_outer_qs_steady: Vec<(f64, f64)> = Vec::with_capacity(1024);
    let mut cur_layer_outer_qs_all: Vec<(f64, f64)> = Vec::with_capacity(1024);
    let mut layer_outer_q_medians: Vec<f64> = Vec::with_capacity(2048);
    let mut ow_z_up_len: f64 = 0.0;
    let mut ow_z_eq_tail_len: f64 = 0.0;

    let mut inner_w_weighted_sum = 0.0_f64;
    let mut inner_weld_weighted_sum = 0.0_f64;
    let mut solid_pack_samples: Vec<(f64, f64)> = Vec::with_capacity(16384);
    let mut solid_overpack_e = 0.0_f64;
    let mut solid_weld_weighted_sum = 0.0_f64;
    let mut solid_e_sum = 0.0_f64;

    let mut retracted = false;
    let mut long_travel_count: usize = 0;
    let mut long_travel_retracted_count: usize = 0;
    let mut travel_speeds_mm_s: Vec<(f64, f64)> = Vec::new();
    let mut top_surface_qs: Vec<(f64, f64)> = Vec::new();
    let mut bottom_surface_qs: Vec<(f64, f64)> = Vec::new();
    let mut internal_solid_qs: Vec<(f64, f64)> = Vec::new();
    let mut inner_w_e_sum = 0.0_f64;

    let mut thin_aspect_samples: Vec<(f64, f64)> = Vec::with_capacity(32768);
    let mut thin_aspect_e_total = 0.0_f64;
    let mut thin_aspect_overwide_e = 0.0_f64;
    let mut top_surface_prev_end_tan: Option<(f64, f64, f64)> = None;
    let mut top_surface_layer_stats: FxHashMap<(String, usize), (f64, usize, usize)> =
        FxHashMap::default();
    let lw_126dn_cap = 1.26 * opts.nozzle_diameter_mm.max(0.20);
    let q_82_thresh = opts.mvs_mm3s_limit.filter(|&v| v > 0.0).map(|m| 0.82 * m);
    let mut total_extrusion_len_mm = 0.0_f64;
    let mut actual_wh_gt35_len_mm = 0.0_f64;
    let mut actual_wh_gt40_len_mm = 0.0_f64;
    let mut actual_lw_over_126dn_len_mm = 0.0_f64;
    let mut actual_max_wh = 0.0_f64;
    let mut actual_max_lw_mm = 0.0_f64;
    let mut inner_wall_scarf_len_mm = 0.0_f64;
    let mut wipe_block_count = 0usize;
    let mut cur_layer_wipes = 0usize;
    let mut wipes_per_layer: Vec<(f64, f64)> = Vec::with_capacity(2048);
    let mut q_gt_82pct_mvs_len_mm = 0.0_f64;
    let mut q_gt_95_len_mm = 0.0_f64;
    let mut max_inner_wall_speed_mm_s = 0.0_f64;
    let mut max_inner_wall_shear_s_inv = 0.0_f64;
    let mut iw_shear_samples: Vec<(f64, f64)> = Vec::with_capacity(16384);
    let mut cur_layer_iw_spds_by_obj: std::collections::HashMap<&str, Vec<(f64, f64)>> =
        std::collections::HashMap::new();
    let mut prev_iw_spd_p50_by_obj: std::collections::HashMap<&str, (f64, f64, f64, bool)> =
        std::collections::HashMap::new();
    let mut last_bridge_layer_by_obj: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    let mut max_iw_speed_jump_mm_s = 0.0_f64;
    let mut total_retraction_count: usize = 0;
    let mut unwiped_retraction_count: usize = 0;
    let mut in_wipe_block = false;
    let mut wipe_xy_accum_mm = 0.0_f64;
    let mut cur_retract_wiped = false;
    let mut pending_retract = false;
    let mut in_chained_travel = false;
    let mut chained_travel_mm = 0.0_f64;
    let mut travel_hops: usize = 0;
    let mut travel_start_x = 0.0_f64;
    let mut travel_start_y = 0.0_f64;
    let mut max_chained_travel_mm = 0.0_f64;
    let mut chained_travel_gt_40mm_count: usize = 0;
    let mut max_chained_detour_mm = 0.0_f64;
    let mut chained_detour_gt_80mm_count: usize = 0;
    let mut cur_layer_crawl_dwell_s = 0.0_f64;
    let mut max_single_layer_crawl_dwell_s = 0.0_f64;
    let mut worst_crawl_dwell_layer: usize = 0;
    let mut worst_crawl_dwell_z_mm = 0.0_f64;
    let mut obj_layer_h_seq: FxHashMap<String, Vec<(f64, f64)>> = FxHashMap::default();
    let mut obj_last_non_brg_z: FxHashMap<String, f64> = FxHashMap::default();
    let mut layer_seal_len_by_z: FxHashMap<i32, f64> = FxHashMap::default();
    let one_minus_pi_4 = 1.0 - PI / 4.0;
    let tau = 2.0 * PI;

    for (line_idx, line) in gcode_text.lines().enumerate() {
        let bytes = line.as_bytes();
        if bytes.is_empty() {
            continue;
        }
        let past_last_end_macro = last_end_macro_line.is_some_and(|end_i| line_idx >= end_i);
        if bytes[0] == b';' {
            if line.starts_with("; CONFIG_BLOCK_START") {
                in_body = false;
                in_config_block = true;
            } else if line.starts_with("; CONFIG_BLOCK_END") {
                in_config_block = false;
            } else if line.starts_with("; MACHINE_END_GCODE")
                && !line.starts_with("; MACHINE_END_GCODE_END")
                && !in_config_block
                && first_change_layer_line.is_some_and(|s| line_idx >= s)
            {
                seen_any_end_macro = true;
            } else if line.starts_with("; CHANGE_LAYER") || line.starts_with("; LAYER_CHANGE") {
                flush_pending_fan(
                    &mut pending_fan_pwm,
                    &mut last_fan_pwm,
                    &mut fan_speed_changes,
                    &mut cur_layer_fan_changes,
                    &mut overhang_fan_events,
                );
                in_body = true;
                if cur_layer_fan_changes > max_fan_changes_single_layer {
                    max_fan_changes_single_layer = cur_layer_fan_changes;
                }
                cur_layer_fan_changes = 0;
                if layer_count >= 2 {
                    if cur_layer_outer_qs_steady.len() >= 2 {
                        layer_outer_q_medians
                            .push(weighted_quantile(&mut cur_layer_outer_qs_steady, 0.5));
                    } else if cur_layer_outer_qs_all.len() >= 2 {
                        layer_outer_q_medians
                            .push(weighted_quantile(&mut cur_layer_outer_qs_all, 0.5));
                    }
                    wipes_per_layer.push((cur_layer_wipes as f64, 1.0));
                    for (oid_iw, mut spds_iw) in cur_layer_iw_spds_by_obj.drain() {
                        let iw_tot_len: f64 = spds_iw.iter().map(|&(_, w)| w).sum();
                        if !spds_iw.is_empty() && iw_tot_len >= 10.0 {
                            let oid_h =
                                obj_layer_h.get(oid_iw).copied().unwrap_or(cur_layer_base_h);
                            let cur_is_brg_seal = last_bridge_layer_by_obj
                                .get(oid_iw)
                                .is_some_and(|&bl| layer_count.saturating_sub(bl) <= 3);
                            let p50 = weighted_quantile(&mut spds_iw, 0.50);
                            if let Some(&(prev_p50, prev_len, prev_h, prev_is_brg_seal)) =
                                prev_iw_spd_p50_by_obj.get(oid_iw)
                            {
                                let len_ratio = iw_tot_len / prev_len.max(1e-6);
                                let h_changed = (oid_h - prev_h).abs() > 0.005;
                                let upward = p50 > prev_p50;
                                // Exempt intentional BRG-SEAL-01 bridge/sealing slowdown layers (and their recovery)
                                // as well as explicit >=0.23 mm bridge sandwich layers from VLH-SMOOTH-03 cliff checks.
                                let bridge_exempt = cur_is_brg_seal
                                    || prev_is_brg_seal
                                    || oid_h >= 0.23 - 1e-6
                                    || prev_h >= 0.23 - 1e-6;
                                // Check VLH/band cliffs unconditionally on H change, upward jump, or large layers;
                                // ignore cooling slowdowns on small constant-H pin/collar tips (< 120 mm).
                                if !bridge_exempt
                                    && (0.60..=1.65).contains(&len_ratio)
                                    && (h_changed || upward || iw_tot_len >= 120.0)
                                {
                                    let dj = (p50 - prev_p50).abs();
                                    if dj > max_iw_speed_jump_mm_s {
                                        max_iw_speed_jump_mm_s = dj;
                                    }
                                }
                            }
                            prev_iw_spd_p50_by_obj
                                .insert(oid_iw, (p50, iw_tot_len, oid_h, cur_is_brg_seal));
                        }
                    }
                }
                cur_layer_wipes = 0;
                if pending_retract {
                    total_retraction_count += 1;
                    if !cur_retract_wiped {
                        unwiped_retraction_count += 1;
                    }
                    pending_retract = false;
                    cur_retract_wiped = false;
                }
                if layer_count >= 2 {
                    if cur_layer_crawl_dwell_s > max_single_layer_crawl_dwell_s {
                        max_single_layer_crawl_dwell_s = cur_layer_crawl_dwell_s;
                        worst_crawl_dwell_layer = layer_count;
                        worst_crawl_dwell_z_mm = cur_z_height.unwrap_or(zc);
                    }
                    if in_chained_travel {
                        if chained_travel_mm > max_chained_travel_mm {
                            max_chained_travel_mm = chained_travel_mm;
                        }
                        if chained_travel_mm > 40.0 + 1e-6 {
                            chained_travel_gt_40mm_count += 1;
                        }
                        let straight_mm = (x - travel_start_x).hypot(y - travel_start_y);
                        if travel_hops >= 2
                            && chained_travel_mm > 80.0 + 1e-6
                            && (straight_mm <= 1.0 || chained_travel_mm > 1.35 * straight_mm)
                        {
                            if chained_travel_mm > max_chained_detour_mm {
                                max_chained_detour_mm = chained_travel_mm;
                            }
                            chained_detour_gt_80mm_count += 1;
                        }
                        in_chained_travel = false;
                        chained_travel_mm = 0.0;
                        travel_hops = 0;
                    }
                }
                cur_layer_crawl_dwell_s = 0.0;
                cur_layer_iw_spds_by_obj.clear();
                cur_layer_outer_qs_steady.clear();
                cur_layer_outer_qs_all.clear();
                ow_z_up_len = 0.0;
                ow_z_eq_tail_len = 0.0;
                top_surface_prev_end_tan = None;
                layer_count += 1;
                layer_base_h_set = false;
                cur_feat_lh = 0.0;
            } else if line.starts_with("; EXECUTABLE_BLOCK_END") {
                in_body = false;
            } else if in_body && line.starts_with("; Z_HEIGHT:") {
                if let Some(zh) = parse_f64_trim(&line["; Z_HEIGHT:".len()..]) {
                    cur_z_height = Some(zh);
                }
            } else if in_body && line.starts_with("; OBJECT_ID:") {
                let oid = line["; OBJECT_ID:".len()..].trim();
                cur_obj_id = oid;
                ow_z_up_len = 0.0;
                ow_z_eq_tail_len = 0.0;
                top_surface_prev_end_tan = None;
                if let Some(zh) = cur_z_height {
                    if let Some(&prev_z) = obj_last_z.get(oid) {
                        if zh > prev_z + 1e-4 {
                            obj_layer_h
                                .insert(oid.to_string(), round_ndigits(zh - prev_z, 10000.0));
                        }
                        obj_last_z.insert(oid.to_string(), zh);
                    } else {
                        let init_h = if zh > 0.0 { zh } else { cur_layer_base_h };
                        obj_layer_h.insert(oid.to_string(), init_h);
                        obj_last_z.insert(oid.to_string(), zh);
                    }
                }
            } else if let Some(rest) = line
                .strip_prefix("; FEATURE:")
                .or_else(|| line.strip_prefix("; TYPE:"))
            {
                cur_feat = rest.trim();
                ow_z_up_len = 0.0;
                ow_z_eq_tail_len = 0.0;
                top_surface_prev_end_tan = None;
            } else if in_body && line.starts_with("; WIPE_START") {
                wipe_block_count += 1;
                cur_layer_wipes += 1;
                in_wipe_block = true;
                wipe_xy_accum_mm = 0.0;
            } else if in_body && line.starts_with("; WIPE_END") {
                if wipe_xy_accum_mm >= 0.4 - 1e-6 {
                    cur_retract_wiped = true;
                }
                in_wipe_block = false;
            } else if in_body && line.starts_with("; LINE_WIDTH:") {
                if let Some(lw) = parse_f64_trim(&line["; LINE_WIDTH:".len()..])
                    && lw > 0.0
                {
                    cur_line_w = lw;
                }
            } else if in_body
                && let Some(rest) = line
                    .strip_prefix("; LAYER_HEIGHT:")
                    .or_else(|| line.strip_prefix("; HEIGHT:"))
                && let Some(lh) = parse_f64_trim(rest)
                && lh > 0.0
            {
                cur_feat_lh = lh;
                if !layer_base_h_set {
                    cur_layer_base_h = lh;
                    layer_base_h_set = true;
                    observed_lhs_i.insert(round_ties_even(lh * 100.0) as i64);
                }
            }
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
                if !in_config_block && first_change_layer_line.is_some_and(|s| line_idx >= s) {
                    for tok in code[3..].split_ascii_whitespace() {
                        let tb = tok.as_bytes();
                        if tb.len() >= 2
                            && tb[0] == b'E'
                            && let Ok(fv) = fast_float2::parse::<f64, _>(&tok[1..])
                            && fv.is_finite()
                        {
                            let de_tail = if relative_e {
                                fv
                            } else {
                                let d = fv - e_abs;
                                e_abs = fv;
                                d
                            };
                            if de_tail > 1e-6 {
                                if past_last_end_macro {
                                    extrusion_after_last_end_macro = true;
                                    fake_end_macro_detected = true;
                                } else {
                                    if seen_any_end_macro {
                                        fake_end_macro_detected = true;
                                    }
                                    if cur_m145_mode == Some(0) {
                                        body_saw_m145_cooling = true;
                                    } else if cur_m145_mode == Some(1) {
                                        body_saw_m145_retention = true;
                                    }
                                    let eff_cooling_aux_pct = if cur_m145_mode == Some(1) {
                                        cur_p10_fan_pct
                                    } else {
                                        cur_p2_fan_pct.max(cur_p10_fan_pct)
                                    };
                                    if cur_m145_mode == Some(1)
                                        && cur_p2_fan_pct > right_filter_fan_body_max_pct
                                        && cur_feat != "Custom"
                                    {
                                        right_filter_fan_body_max_pct = cur_p2_fan_pct;
                                    }
                                    if cur_p3_fan_pct > exhaust_fan_body_max_pct
                                        && cur_feat != "Custom"
                                    {
                                        exhaust_fan_body_max_pct = cur_p3_fan_pct;
                                    }
                                    if cur_p10_fan_pct > 0.0 && cur_feat != "Custom" {
                                        if cur_p10_fan_pct > left_aux_fan_body_max_pct {
                                            left_aux_fan_body_max_pct = cur_p10_fan_pct;
                                        }
                                        if !left_aux_episode_counted {
                                            left_aux_fan_body_events += 1;
                                            left_aux_episode_counted = true;
                                        }
                                    }
                                    if eff_cooling_aux_pct > 0.0 && cur_feat != "Custom" {
                                        if eff_cooling_aux_pct > aux_fan_body_max_pct {
                                            aux_fan_body_max_pct = eff_cooling_aux_pct;
                                        }
                                        if !aux_episode_counted {
                                            aux_fan_body_events += 1;
                                            aux_episode_counted = true;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                continue;
            }

            let g_byte = cb[1];
            let mut nx = x;
            let mut ny = y;
            let mut nz = zc;
            let mut de = 0.0_f64;
            let mut has_e = false;
            let mut has_z_tok = false;
            let mut has_x_or_y = false;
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
                    b'X' => {
                        nx = fv;
                        has_x_or_y = true;
                    }
                    b'Y' => {
                        ny = fv;
                        has_x_or_y = true;
                    }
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

            if has_x_or_y || has_z_tok || has_e {
                flush_pending_fan(
                    &mut pending_fan_pwm,
                    &mut last_fan_pwm,
                    &mut fan_speed_changes,
                    &mut cur_layer_fan_changes,
                    &mut overhang_fan_events,
                );
            }

            if has_e && de < -0.05 {
                retracted = true;
                top_surface_prev_end_tan = None;
                let ds_ret_xy = (nx - x).hypot(ny - y);
                if in_wipe_block && ds_ret_xy > 1e-6 {
                    wipe_xy_accum_mm += ds_ret_xy;
                    if wipe_xy_accum_mm >= 0.4 - 1e-6 {
                        cur_retract_wiped = true;
                    }
                } else if ds_ret_xy >= 0.4 - 1e-6 {
                    cur_retract_wiped = true;
                }
                if layer_count >= 2 && cur_feat != "Custom" && de < -0.3 && !pending_retract {
                    pending_retract = true;
                    in_chained_travel = true;
                    chained_travel_mm = 0.0;
                    travel_hops = 0;
                    travel_start_x = x;
                    travel_start_y = y;
                }
            }
            if has_e && de > 1e-6 && !in_config_block {
                if past_last_end_macro {
                    extrusion_after_last_end_macro = true;
                    fake_end_macro_detected = true;
                } else {
                    if seen_any_end_macro {
                        fake_end_macro_detected = true;
                    }
                    if cur_m145_mode == Some(0) {
                        body_saw_m145_cooling = true;
                    } else if cur_m145_mode == Some(1) {
                        body_saw_m145_retention = true;
                    }
                    let eff_cooling_aux_pct = if cur_m145_mode == Some(1) {
                        cur_p10_fan_pct
                    } else {
                        cur_p2_fan_pct.max(cur_p10_fan_pct)
                    };
                    if cur_m145_mode == Some(1)
                        && cur_p2_fan_pct > right_filter_fan_body_max_pct
                        && cur_feat != "Custom"
                    {
                        right_filter_fan_body_max_pct = cur_p2_fan_pct;
                    }
                    if cur_p3_fan_pct > exhaust_fan_body_max_pct && cur_feat != "Custom" {
                        exhaust_fan_body_max_pct = cur_p3_fan_pct;
                    }
                    if cur_p10_fan_pct > 0.0 && cur_feat != "Custom" {
                        if cur_p10_fan_pct > left_aux_fan_body_max_pct {
                            left_aux_fan_body_max_pct = cur_p10_fan_pct;
                        }
                        if !left_aux_episode_counted {
                            left_aux_fan_body_events += 1;
                            left_aux_episode_counted = true;
                        }
                    }
                    if eff_cooling_aux_pct > 0.0 && cur_feat != "Custom" {
                        if eff_cooling_aux_pct > aux_fan_body_max_pct {
                            aux_fan_body_max_pct = eff_cooling_aux_pct;
                        }
                        if !aux_episode_counted {
                            aux_fan_body_events += 1;
                            aux_episode_counted = true;
                        }
                    }
                }
            }
            if has_e && de > 0.0 && cur_feat != "Custom" {
                retracted = false;
                if de > 0.01 {
                    if pending_retract {
                        total_retraction_count += 1;
                        if !cur_retract_wiped {
                            unwiped_retraction_count += 1;
                        }
                        pending_retract = false;
                    }
                    cur_retract_wiped = false;
                    if in_chained_travel {
                        if chained_travel_mm > max_chained_travel_mm {
                            max_chained_travel_mm = chained_travel_mm;
                        }
                        if chained_travel_mm > 40.0 + 1e-6 {
                            chained_travel_gt_40mm_count += 1;
                        }
                        let straight_mm = (x - travel_start_x).hypot(y - travel_start_y);
                        if travel_hops >= 2
                            && chained_travel_mm > 80.0 + 1e-6
                            && (straight_mm <= 1.0 || chained_travel_mm > 1.35 * straight_mm)
                        {
                            if chained_travel_mm > max_chained_detour_mm {
                                max_chained_detour_mm = chained_travel_mm;
                            }
                            chained_detour_gt_80mm_count += 1;
                        }
                        in_chained_travel = false;
                        chained_travel_mm = 0.0;
                        travel_hops = 0;
                    }
                }
                let ds = if g_byte == b'0' || g_byte == b'1' {
                    (nx - x).hypot(ny - y)
                } else {
                    let cx = x + iv;
                    let cy = y + jv;
                    let rad = iv.hypot(jv);
                    let a0 = (y - cy).atan2(x - cx);
                    let a1 = (ny - cy).atan2(nx - cx);
                    let mut da = if g_byte == b'2' { a0 - a1 } else { a1 - a0 }.rem_euclid(tau);
                    if da < 1e-9 {
                        da = if (nx - x).hypot(ny - y) < 1e-4 {
                            tau
                        } else {
                            0.0
                        };
                    }
                    rad * da
                };

                let mut is_scarf_taper_seg = false;
                if layer_count >= 2 && cur_feat == "Top surface" && ds > 1e-4 {
                    let tangents = if g_byte == b'0' || g_byte == b'1' {
                        let tx = (nx - x) / ds;
                        let ty = (ny - y) / ds;
                        Some(((tx, ty), (tx, ty)))
                    } else {
                        let cx = x + iv;
                        let cy = y + jv;
                        let rx0 = x - cx;
                        let ry0 = y - cy;
                        let rx1 = nx - cx;
                        let ry1 = ny - cy;
                        let r0 = rx0.hypot(ry0);
                        let r1 = rx1.hypot(ry1);
                        if r0 > 1e-6 && r1 > 1e-6 {
                            let (st, et) = if g_byte == b'2' {
                                ((ry0 / r0, -rx0 / r0), (ry1 / r1, -rx1 / r1))
                            } else {
                                ((-ry0 / r0, rx0 / r0), (-ry1 / r1, rx1 / r1))
                            };
                            Some((st, et))
                        } else {
                            None
                        }
                    };
                    if let Some(((sux, suy), (eux, euy))) = tangents {
                        let oid_key = if cur_obj_id.is_empty() {
                            "plate".to_string()
                        } else {
                            cur_obj_id.to_string()
                        };
                        let z_now = cur_z_height.unwrap_or(nz);
                        let entry = top_surface_layer_stats
                            .entry((oid_key, layer_count))
                            .or_insert((z_now, 0, 0));
                        entry.0 = z_now;
                        entry.1 += 1;
                        if let Some((pux, puy, pds)) = top_surface_prev_end_tan {
                            let dot = pux * sux + puy * suy;
                            if dot < -0.35 && pds.min(ds) < 0.85 && pds.max(ds) < 2.0 {
                                entry.2 += 1;
                            }
                        }
                        top_surface_prev_end_tan = Some((eux, euy, ds));
                    }
                }
                if cur_feat == "Outer wall" && ds > 1e-5 {
                    let dz_ow = nz - zc;
                    if has_z_tok && dz_ow > 1e-6 {
                        ow_z_up_len += ds;
                        is_scarf_taper_seg = true;
                    } else if has_z_tok && dz_ow.abs() <= 1e-6 && ow_z_up_len > 1e-4 {
                        if ow_z_eq_tail_len + ds <= ow_z_up_len + 2.0 {
                            ow_z_eq_tail_len += ds;
                            is_scarf_taper_seg = true;
                        } else {
                            ow_z_eq_tail_len += ds;
                        }
                    }
                }

                if ds >= opts.min_segment_length_for_flow_mm && f_mm_min > 0.0 {
                    let q = a_fil * de * (f_mm_min / 60.0) / ds;
                    flow_samples.push(q);
                    if q > peak_q {
                        peak_q = q;
                        peak_feat.clear();
                        if cur_feat.is_empty() {
                            peak_feat.push_str("Unknown");
                        } else {
                            peak_feat.push_str(cur_feat);
                        }
                        peak_feed = f_mm_min;
                    }
                    if cur_feat == "Outer wall" && ds >= 0.5 {
                        cur_layer_outer_qs_all.push((q, ds));
                        if !is_scarf_taper_seg {
                            cur_layer_outer_qs_steady.push((q, ds));
                        }
                    } else if cur_feat == "Inner wall" && ds >= 0.5 {
                        inner_wall_qs.push((q, de));
                    } else if cur_feat == "Top surface" && ds >= 0.5 {
                        top_surface_qs.push((q, de));
                    } else if cur_feat == "Bottom surface" && ds >= 0.5 {
                        bottom_surface_qs.push((q, de));
                    } else if cur_feat == "Internal solid infill" && ds >= 0.5 {
                        internal_solid_qs.push((q, de));
                    }
                    if q > 9.5 {
                        q_gt_95_len_mm += ds;
                    }
                    if let Some(qt) = q_82_thresh
                        && q > qt
                    {
                        q_gt_82pct_mvs_len_mm += ds;
                    }
                }
                if ds > 1e-5 && layer_count >= 2 {
                    total_extrusion_len_mm += ds;
                    if !is_bridge_feat(cur_feat)
                        && matches!(
                            cur_feat,
                            "Internal solid infill" | "Top surface" | "Bottom surface"
                        )
                    {
                        let zk = (cur_z_height.unwrap_or(zc) * 100.0).round() as i32;
                        *layer_seal_len_by_z.entry(zk).or_insert(0.0) += ds;
                    }
                    if !is_bridge_feat(cur_feat)
                        && f_mm_min > 0.0
                        && (f_mm_min / 60.0) <= 15.0 + 1e-6
                    {
                        cur_layer_crawl_dwell_s += ds / (f_mm_min / 60.0);
                    }
                    if !is_bridge_feat(cur_feat)
                        && !cur_obj_id.is_empty()
                        && let Some(zh) = cur_z_height
                    {
                        let last_nb_z = obj_last_non_brg_z.get(cur_obj_id).copied();
                        if last_nb_z.is_none_or(|pz| zh > pz + 0.015) {
                            if let Some(pz) = last_nb_z {
                                let dz_nb = zh - pz;
                                if (0.04..=0.32).contains(&dz_nb) {
                                    obj_layer_h_seq
                                        .entry(cur_obj_id.to_string())
                                        .or_default()
                                        .push((zh, round_ndigits(dz_nb, 1000.0)));
                                }
                            }
                            obj_last_non_brg_z.insert(cur_obj_id.to_string(), zh);
                        }
                    }
                    if cur_feat == "Inner wall" && has_z_tok && (nz - zc).abs() > 1e-6 {
                        inner_wall_scarf_len_mm += ds;
                    }
                    let eff_h_gc = if cur_feat_lh > 0.01 {
                        cur_feat_lh
                    } else if !cur_obj_id.is_empty() {
                        obj_layer_h
                            .get(cur_obj_id)
                            .copied()
                            .unwrap_or(cur_layer_base_h)
                    } else {
                        cur_layer_base_h
                    };
                    if cur_feat == "Inner wall" && f_mm_min > 0.0 {
                        let v_iw = f_mm_min / 60.0;
                        if v_iw > max_inner_wall_speed_mm_s {
                            max_inner_wall_speed_mm_s = v_iw;
                        }
                        if ds >= 0.5 {
                            cur_layer_iw_spds_by_obj
                                .entry(cur_obj_id)
                                .or_default()
                                .push((v_iw, ds));
                        }
                        if eff_h_gc >= 0.05 {
                            let sr = v_iw / eff_h_gc;
                            if sr > max_inner_wall_shear_s_inv {
                                max_inner_wall_shear_s_inv = sr;
                            }
                            if ds >= 0.2 {
                                iw_shear_samples.push((sr, ds));
                            }
                        }
                    }
                    if cur_line_w > 0.0 && !is_bridge_feat(cur_feat) {
                        if cur_line_w > actual_max_lw_mm {
                            actual_max_lw_mm = cur_line_w;
                        }
                        if cur_line_w > lw_126dn_cap + 1e-6 {
                            actual_lw_over_126dn_len_mm += ds;
                        }
                        if eff_h_gc >= 0.05 && eff_h_gc <= 0.45 * opts.nozzle_diameter_mm + 1e-6 {
                            let wh = cur_line_w / eff_h_gc;
                            if wh > actual_max_wh {
                                actual_max_wh = wh;
                            }
                            if wh > 3.5 + 1e-6 {
                                actual_wh_gt35_len_mm += ds;
                            }
                            if wh > 4.0 + 1e-6 {
                                actual_wh_gt40_len_mm += ds;
                            }
                        }
                    }
                }
                if (cur_feat == "Outer wall" || cur_feat == "Inner wall")
                    && ds > 1e-5
                    && !past_last_end_macro
                {
                    let fan_p1_pct = (last_fan_pwm.unwrap_or(0.0) / 2.55).clamp(0.0, 100.0);
                    normal_wall_fan_samples_all.push((fan_p1_pct, ds));
                    normal_wall_total_ds += ds;
                    let is_declared_ohc_wall = detect_overhang_surge
                        && match (opts.normal_fan_max_pct, opts.overhang_fan_pct) {
                            (Some(nmax), Some(ov)) => {
                                ov > nmax + 5.0 && (fan_p1_pct - ov).abs() <= 3.0
                            }
                            _ => false,
                        };
                    if is_declared_ohc_wall {
                        normal_wall_skipped_ohc_ds += ds;
                    } else {
                        normal_wall_fan_samples_filtered.push((fan_p1_pct, ds));
                    }
                }

                let eff_h = if !cur_obj_id.is_empty() {
                    obj_layer_h
                        .get(cur_obj_id)
                        .copied()
                        .unwrap_or(cur_layer_base_h)
                } else {
                    cur_layer_base_h
                };

                if ds > 1e-4 {
                    let oid_str = if cur_obj_id.is_empty() {
                        "plate"
                    } else {
                        cur_obj_id
                    };
                    let z_cur = cur_z_height.unwrap_or(nz);
                    let z_key = if z_cur > 0.0 {
                        round_ties_even(z_cur * 1000.0) as i64
                    } else {
                        (layer_count as i64) * 1000
                    };
                    let cur_obj_seq =
                        if let Some((prev_zk, prev_seq)) = obj_layer_seq.get_mut(oid_str) {
                            if (*prev_zk - z_key).abs() > 1 {
                                *prev_zk = z_key;
                                *prev_seq = prev_seq.saturating_add(1);
                            }
                            *prev_seq
                        } else {
                            obj_layer_seq.insert(oid_str.to_string(), (z_key, 0));
                            0
                        };
                    let is_brg = is_bridge_feat(cur_feat);
                    let is_seal = is_sealing_feat(cur_feat);
                    if is_brg {
                        last_bridge_layer_by_obj.insert(oid_str.to_string(), layer_count);
                    }
                    if is_brg || is_seal {
                        let layers_vec = obj_bridge_layers.entry(oid_str.to_string()).or_default();
                        let is_new_obj_layer = layers_vec
                            .last()
                            .map(|last| (last.z_key - z_key).abs() > 1)
                            .unwrap_or(true);
                        if is_new_obj_layer {
                            layers_vec.push(ObjLayerBridgeRecord {
                                z_mm: z_cur,
                                z_key,
                                obj_layer_seq_idx: cur_obj_seq,
                                obj_dz: eff_h,
                                bridge_e_mm: 0.0,
                                bridge_max_seg_mm: 0.0,
                                bridge_internal_e_mm: 0.0,
                                bridge_speeds: Vec::new(),
                                bridge_widths: Vec::new(),
                                bridge_cells: FxHashSet::default(),
                                sealing_segs: Vec::new(),
                            });
                        }
                        let rec = layers_vec.last_mut().unwrap();
                        if rec.obj_dz <= 0.0 && eff_h > 0.0 {
                            rec.obj_dz = eff_h;
                        }
                        let speed_mm_s = if f_mm_min > 0.0 { f_mm_min / 60.0 } else { 0.0 };
                        if is_brg {
                            rec.bridge_e_mm += de;
                            if ds > rec.bridge_max_seg_mm {
                                rec.bridge_max_seg_mm = ds;
                            }
                            let is_int_brg = cur_feat == "Internal bridge"
                                || (cur_feat_lh > 0.0 && eff_h > 0.0 && cur_feat_lh > eff_h + 0.05);
                            if is_int_brg {
                                rec.bridge_internal_e_mm += de;
                            }
                            if speed_mm_s > 0.0 {
                                rec.bridge_speeds.push((speed_mm_s, de));
                            }
                            if cur_line_w > 0.0 {
                                rec.bridge_widths.push((cur_line_w, de));
                            }
                            sample_seg_cells_1mm(x, y, nx, ny, &mut rec.bridge_cells);
                            obj_last_bridge_seq.insert(oid_str.to_string(), cur_obj_seq);
                        } else if is_seal {
                            let since = obj_last_bridge_seq
                                .get(oid_str)
                                .map(|&b_seq| cur_obj_seq.saturating_sub(b_seq))
                                .unwrap_or(usize::MAX);
                            if since >= 1 && since <= opts.post_bridge_max_layers {
                                let mx = 0.5 * (x + nx);
                                let my = 0.5 * (y + ny);
                                rec.sealing_segs.push(SealingSeg {
                                    speed_mm_s,
                                    width_mm: cur_line_w,
                                    seg_len_mm: ds,
                                    de,
                                    is_top: cur_feat == "Top surface",
                                    cells: [
                                        pack_cell_1mm(x, y),
                                        pack_cell_1mm(mx, my),
                                        pack_cell_1mm(nx, ny),
                                    ],
                                });
                            }
                        }
                    }

                    if is_brg && eff_h > 0.0 && eff_h < opts.thin_layer_bridge_threshold_mm {
                        thin_bridge_layers.insert((cur_obj_id.to_string(), layer_count));
                        thin_bridge_e += de;
                        let oid_key = if cur_obj_id.is_empty() {
                            "plate".to_string()
                        } else {
                            cur_obj_id.to_string()
                        };
                        let z_mm_i = round_ties_even(cur_z_height.unwrap_or(nz) * 1000.0) as i64;
                        let lh_i = round_ties_even(eff_h * 1000.0) as i64;
                        let entry = thin_bridge_buckets
                            .entry((oid_key, z_mm_i, lh_i))
                            .or_insert((0.0, 0));
                        entry.0 += de;
                        entry.1 += 1;
                    } else if cur_feat == "Inner wall" && cur_line_w > 0.0 && eff_h > 0.0 {
                        let sp = (cur_line_w - eff_h * one_minus_pi_4).max(0.01);
                        let weld = ((cur_line_w - eff_h) / sp).clamp(0.0, 1.0);
                        inner_w_weighted_sum += cur_line_w * de;
                        inner_weld_weighted_sum += weld * de;
                        inner_w_e_sum += de;
                    }

                    // NOZ-04: Measure real extruded volumetric packing (E_actual / E_rounded_rect)
                    // and flat weld contact ratio on steady-state 100%-dense solid layers (L >= 2).
                    if layer_count >= 2
                        && (cur_feat == "Internal solid infill" || cur_feat == "Top surface")
                        && cur_line_w > 0.0
                        && eff_h >= 0.08
                        && ds >= 1.5
                    {
                        let sp = (cur_line_w - eff_h * one_minus_pi_4).max(0.01);
                        let a_nom = sp * eff_h;
                        let a_act = (a_fil * de) / ds;
                        let pack_ratio = a_act / a_nom;
                        if pack_ratio.is_finite() && (0.20..=3.00).contains(&pack_ratio) {
                            solid_pack_samples.push((pack_ratio, de));
                            if pack_ratio > 1.06 {
                                solid_overpack_e += de;
                            }
                            let weld_s = ((cur_line_w - eff_h) / sp).clamp(0.0, 1.0);
                            solid_weld_weighted_sum += weld_s * de;
                            solid_e_sum += de;
                        }
                    }

                    if layer_count >= 2
                        && (cur_feat == "Inner wall" || cur_feat == "Internal solid infill")
                        && cur_line_w > 0.0
                        && eff_h >= 0.06
                        && eff_h <= opts.thin_layer_aspect_max_layer_h_mm + 1e-6
                        && ds >= opts.min_segment_length_for_flow_mm
                    {
                        let w_h = cur_line_w / eff_h;
                        thin_aspect_samples.push((w_h, de));
                        thin_aspect_e_total += de;
                        if w_h > opts.thin_layer_overwide_aspect_threshold + 1e-6 {
                            thin_aspect_overwide_e += de;
                        }
                    }
                }

                let fkey = if cur_feat.is_empty() {
                    "Unknown"
                } else {
                    cur_feat
                };
                if let Some(v) = feat_e.get_mut(fkey) {
                    *v += de;
                } else {
                    feat_e.insert(fkey.to_string(), de);
                }
                total_e += de;
            } else if (!has_e || de <= 0.0)
                && (g_byte == b'0' || g_byte == b'1')
                && cur_feat != "Custom"
            {
                let ds_xy = (nx - x).hypot(ny - y);
                if in_wipe_block && ds_xy > 1e-6 {
                    wipe_xy_accum_mm += ds_xy;
                    if wipe_xy_accum_mm >= 0.4 - 1e-6 {
                        cur_retract_wiped = true;
                    }
                }
                if in_chained_travel && !in_wipe_block && ds_xy > 1e-6 && layer_count >= 2 {
                    chained_travel_mm += ds_xy;
                    travel_hops += 1;
                }
                if ds_xy >= 0.05 && !(has_e && de < 0.0) {
                    ow_z_up_len = 0.0;
                    ow_z_eq_tail_len = 0.0;
                    top_surface_prev_end_tan = None;
                }
                if layer_count >= 2 && ds_xy > 2.5 {
                    long_travel_count += 1;
                    if retracted {
                        long_travel_retracted_count += 1;
                    }
                    if f_mm_min > 0.0 {
                        travel_speeds_mm_s.push((f_mm_min / 60.0, ds_xy));
                    }
                }
            }
            x = nx;
            y = ny;
            zc = nz;
            continue;
        }

        if code == "G10" || code.starts_with("G10 ") {
            retracted = true;
            if layer_count >= 2 && cur_feat != "Custom" && !pending_retract {
                pending_retract = true;
                in_chained_travel = true;
                chained_travel_mm = 0.0;
                travel_hops = 0;
                travel_start_x = x;
                travel_start_y = y;
            }
            continue;
        }
        if code == "G11" || code.starts_with("G11 ") {
            retracted = false;
            if pending_retract {
                total_retraction_count += 1;
                if !cur_retract_wiped {
                    unwiped_retraction_count += 1;
                }
                pending_retract = false;
            }
            cur_retract_wiped = false;
            if in_chained_travel {
                if chained_travel_mm > max_chained_travel_mm {
                    max_chained_travel_mm = chained_travel_mm;
                }
                if chained_travel_mm > 40.0 + 1e-6 {
                    chained_travel_gt_40mm_count += 1;
                }
                let straight_mm = (x - travel_start_x).hypot(y - travel_start_y);
                if travel_hops >= 2
                    && chained_travel_mm > 80.0 + 1e-6
                    && (straight_mm <= 1.0 || chained_travel_mm > 1.35 * straight_mm)
                {
                    if chained_travel_mm > max_chained_detour_mm {
                        max_chained_detour_mm = chained_travel_mm;
                    }
                    chained_detour_gt_80mm_count += 1;
                }
                in_chained_travel = false;
                chained_travel_mm = 0.0;
                travel_hops = 0;
            }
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
        if code.starts_with("M145") && !in_config_block && !past_last_end_macro {
            for tok in code.split_ascii_whitespace().skip(1) {
                if let Some(rest) = tok.strip_prefix('P')
                    && let Some(pv) = parse_f64_trim(rest)
                {
                    let mode_p = round_ties_even(pv) as i64;
                    cur_m145_mode = Some(mode_p);
                }
            }
            continue;
        }
        if code.starts_with("M142") && !in_config_block && !past_last_end_macro {
            let trimmed_cmd = code.trim().to_string();
            if !m142_commands.contains(&trimmed_cmd) {
                m142_commands.push(trimmed_cmd);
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
            if p_idx == 2
                && let Some(sv) = s_val
                && !in_config_block
            {
                let pct = if sv > 0.0 {
                    (sv / 2.55).clamp(0.0, 100.0)
                } else {
                    0.0
                };
                cur_p2_fan_pct = pct;
                if cur_m145_mode == Some(1) {
                    // Under M145 P1 (chamber retention), M106 P2 drives internal carbon/HEPA
                    // filtration rather than side part cooling.
                    if pct > 0.0
                        && first_change_layer_line.is_some_and(|start_i| line_idx >= start_i)
                        && !past_last_end_macro
                        && pct > right_filter_fan_body_max_pct
                    {
                        right_filter_fan_body_max_pct = pct;
                    }
                } else {
                    aux_episode_counted = false;
                    if pct > 0.0
                        && first_change_layer_line.is_some_and(|start_i| line_idx >= start_i)
                    {
                        if past_last_end_macro {
                            if pct > tail_aux_max_pct {
                                tail_aux_max_pct = pct;
                            }
                            tail_aux_events += 1;
                        } else {
                            if pct > aux_fan_body_max_pct {
                                aux_fan_body_max_pct = pct;
                            }
                            aux_fan_body_events += 1;
                            aux_episode_counted = true;
                        }
                    }
                }
                continue;
            }
            if p_idx == 10
                && let Some(sv) = s_val
                && !in_config_block
            {
                // Bambu Lab P2S left auxiliary part-cooling fan (`M106 P10`) blows directly
                // across the part even when `M145 P1` chamber-retention mode is active.
                let pct = if sv > 0.0 {
                    (sv / 2.55).clamp(0.0, 100.0)
                } else {
                    0.0
                };
                cur_p10_fan_pct = pct;
                aux_episode_counted = false;
                left_aux_episode_counted = false;
                if pct > 0.0 && first_change_layer_line.is_some_and(|start_i| line_idx >= start_i) {
                    if past_last_end_macro {
                        if pct > tail_left_aux_max_pct {
                            tail_left_aux_max_pct = pct;
                        }
                        tail_left_aux_events += 1;
                        if pct > tail_aux_max_pct {
                            tail_aux_max_pct = pct;
                        }
                        tail_aux_events += 1;
                    } else {
                        if pct > left_aux_fan_body_max_pct {
                            left_aux_fan_body_max_pct = pct;
                        }
                        left_aux_fan_body_events += 1;
                        left_aux_episode_counted = true;
                        if pct > aux_fan_body_max_pct {
                            aux_fan_body_max_pct = pct;
                        }
                        aux_fan_body_events += 1;
                        aux_episode_counted = true;
                    }
                }
                continue;
            }
            if p_idx == 3
                && let Some(sv) = s_val
                && !in_config_block
            {
                let pct = if sv > 0.0 {
                    (sv / 2.55).clamp(0.0, 100.0)
                } else {
                    0.0
                };
                cur_p3_fan_pct = pct;
                if pct > 0.0
                    && first_change_layer_line.is_some_and(|start_i| line_idx >= start_i)
                    && !past_last_end_macro
                    && pct > exhaust_fan_body_max_pct
                {
                    exhaust_fan_body_max_pct = pct;
                }
                continue;
            }
            if !in_body {
                continue;
            }
            if p_idx == 1
                && let Some(sv) = s_val
            {
                // Buffer consecutive zero-motion M106 P1 commands so Bambu Studio's
                // back-to-back normal/overhang emit pairs collapse to their effective PWM.
                pending_fan_pwm = Some(sv);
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
            if p_idx == 2 {
                if !in_config_block {
                    cur_p2_fan_pct = 0.0;
                    aux_episode_counted = false;
                }
                continue;
            }
            if p_idx == 10 {
                if !in_config_block {
                    cur_p10_fan_pct = 0.0;
                    left_aux_episode_counted = false;
                    aux_episode_counted = false;
                }
                continue;
            }
            if p_idx == 3 {
                if !in_config_block {
                    cur_p3_fan_pct = 0.0;
                }
                continue;
            }
            if !in_body {
                continue;
            }
            if p_idx == 1 {
                pending_fan_pwm = Some(0.0);
            }
            continue;
        }
        if !in_body {
            continue;
        }
        if code.starts_with("G4") {
            flush_pending_fan(
                &mut pending_fan_pwm,
                &mut last_fan_pwm,
                &mut fan_speed_changes,
                &mut cur_layer_fan_changes,
                &mut overhang_fan_events,
            );
            continue;
        }
        if cb[0] == b'T'
            && cb.len() >= 2
            && let Ok(tool_num) = code[1..].parse::<u32>()
        {
            flush_pending_fan(
                &mut pending_fan_pwm,
                &mut last_fan_pwm,
                &mut fan_speed_changes,
                &mut cur_layer_fan_changes,
                &mut overhang_fan_events,
            );
            if tool_num < 255 {
                filament_change_count += 1;
            }
            continue;
        }
        if code.starts_with("M400 U1") {
            flush_pending_fan(
                &mut pending_fan_pwm,
                &mut last_fan_pwm,
                &mut fan_speed_changes,
                &mut cur_layer_fan_changes,
                &mut overhang_fan_events,
            );
            pause_count_gcode += 1;
            continue;
        }
    }

    flush_pending_fan(
        &mut pending_fan_pwm,
        &mut last_fan_pwm,
        &mut fan_speed_changes,
        &mut cur_layer_fan_changes,
        &mut overhang_fan_events,
    );
    if cur_layer_fan_changes > max_fan_changes_single_layer {
        max_fan_changes_single_layer = cur_layer_fan_changes;
    }
    if pending_retract {
        total_retraction_count += 1;
        if !cur_retract_wiped {
            unwiped_retraction_count += 1;
        }
    }
    if layer_count >= 2 {
        if cur_layer_crawl_dwell_s > max_single_layer_crawl_dwell_s {
            max_single_layer_crawl_dwell_s = cur_layer_crawl_dwell_s;
            worst_crawl_dwell_layer = layer_count;
            worst_crawl_dwell_z_mm = cur_z_height.unwrap_or(zc);
        }
        if in_chained_travel {
            if chained_travel_mm > max_chained_travel_mm {
                max_chained_travel_mm = chained_travel_mm;
            }
            if chained_travel_mm > 40.0 + 1e-6 {
                chained_travel_gt_40mm_count += 1;
            }
            let straight_mm = (x - travel_start_x).hypot(y - travel_start_y);
            if travel_hops >= 2
                && chained_travel_mm > 80.0 + 1e-6
                && (straight_mm <= 1.0 || chained_travel_mm > 1.35 * straight_mm)
            {
                if chained_travel_mm > max_chained_detour_mm {
                    max_chained_detour_mm = chained_travel_mm;
                }
                chained_detour_gt_80mm_count += 1;
            }
        }
        if cur_layer_outer_qs_steady.len() >= 2 {
            layer_outer_q_medians.push(weighted_quantile(&mut cur_layer_outer_qs_steady, 0.5));
        } else if cur_layer_outer_qs_all.len() >= 2 {
            layer_outer_q_medians.push(weighted_quantile(&mut cur_layer_outer_qs_all, 0.5));
        }
        wipes_per_layer.push((cur_layer_wipes as f64, 1.0));
        for (oid_iw, mut spds_iw) in cur_layer_iw_spds_by_obj.drain() {
            let iw_tot_len: f64 = spds_iw.iter().map(|&(_, w)| w).sum();
            if !spds_iw.is_empty() && iw_tot_len >= 10.0 {
                let oid_h = obj_layer_h.get(oid_iw).copied().unwrap_or(cur_layer_base_h);
                let cur_is_brg_seal = last_bridge_layer_by_obj
                    .get(oid_iw)
                    .is_some_and(|&bl| layer_count.saturating_sub(bl) <= 3);
                let p50 = weighted_quantile(&mut spds_iw, 0.50);
                if let Some(&(prev_p50, prev_len, prev_h, prev_is_brg_seal)) =
                    prev_iw_spd_p50_by_obj.get(oid_iw)
                {
                    let len_ratio = iw_tot_len / prev_len.max(1e-6);
                    let h_changed = (oid_h - prev_h).abs() > 0.005;
                    let upward = p50 > prev_p50;
                    let bridge_exempt = cur_is_brg_seal
                        || prev_is_brg_seal
                        || oid_h >= 0.23 - 1e-6
                        || prev_h >= 0.23 - 1e-6;
                    if !bridge_exempt
                        && (0.60..=1.65).contains(&len_ratio)
                        && (h_changed || upward || iw_tot_len >= 120.0)
                    {
                        let dj = (p50 - prev_p50).abs();
                        if dj > max_iw_speed_jump_mm_s {
                            max_iw_speed_jump_mm_s = dj;
                        }
                    }
                }
                prev_iw_spd_p50_by_obj.insert(oid_iw, (p50, iw_tot_len, oid_h, cur_is_brg_seal));
            }
        }
    }

    let (ow_q_p25, ow_q_p90, ow_q_ratio, has_ow_medians) = if !layer_outer_q_medians.is_empty() {
        layer_outer_q_medians.sort_by(|a, b| a.total_cmp(b));
        let n_om = layer_outer_q_medians.len();
        let i25 = round_ties_even(0.25 * ((n_om - 1) as f64)) as usize;
        let i90 = round_ties_even(0.90 * ((n_om - 1) as f64)) as usize;
        let p25 = layer_outer_q_medians[i25];
        let p90 = layer_outer_q_medians[i90];
        let ratio = if p25 > 1e-6 { p90 / p25 } else { 1.0 };
        (p25, p90, ratio, true)
    } else {
        (0.0, 0.0, 1.0, false)
    };

    let mean_iw_w = if inner_w_e_sum > 1e-9 {
        inner_w_weighted_sum / inner_w_e_sum
    } else {
        0.0
    };
    let mean_iw_weld = if inner_w_e_sum > 1e-9 {
        inner_weld_weighted_sum / inner_w_e_sum
    } else {
        0.0
    };
    let solid_infill_flow_pack_p95 = if !solid_pack_samples.is_empty() {
        round_ndigits(weighted_quantile(&mut solid_pack_samples, 0.95), 10000.0)
    } else {
        0.0
    };
    let solid_infill_overpack_e_pct = if solid_e_sum > 1e-9 {
        round_ndigits(100.0 * solid_overpack_e / solid_e_sum, 100.0)
    } else {
        0.0
    };
    let mean_solid_infill_weld_ratio = if solid_e_sum > 1e-9 {
        round_ndigits(solid_weld_weighted_sum / solid_e_sum, 10000.0)
    } else {
        0.0
    };
    let thin_bridge_cnt = thin_bridge_layers.len();
    let thin_p95_aspect = if !thin_aspect_samples.is_empty() {
        weighted_quantile(&mut thin_aspect_samples, 0.95)
    } else {
        0.0
    };
    let thin_overwide_pct = if thin_aspect_e_total > 1e-9 {
        100.0 * thin_aspect_overwide_e / thin_aspect_e_total
    } else {
        0.0
    };

    let p99_q = if !flow_samples.is_empty() {
        flow_samples.sort_by(|a, b| a.total_cmp(b));
        let p99_idx = ((0.99 * (flow_samples.len() as f64)) as usize).min(flow_samples.len() - 1);
        flow_samples[p99_idx]
    } else {
        0.0
    };

    let mut obs_lhs: Vec<f64> = observed_lhs_i
        .into_iter()
        .map(|v| (v as f64) / 100.0)
        .collect();
    obs_lhs.sort_by(|a, b| a.total_cmp(b));

    let mut tb_vec: Vec<(String, f64, f64, f64, usize)> = thin_bridge_buckets
        .into_iter()
        .map(|((oid, z_i, lh_i), (e_sum, cnt))| {
            (
                oid,
                (z_i as f64) / 1000.0,
                (lh_i as f64) / 1000.0,
                e_sum,
                cnt,
            )
        })
        .collect();
    tb_vec.sort_by(|a, b| b.3.total_cmp(&a.3).then_with(|| a.1.total_cmp(&b.1)));
    tb_vec.truncate(16);

    let mut oid_keys: Vec<String> = obj_bridge_layers.keys().cloned().collect();
    oid_keys.sort();
    let mut bridge_events = Vec::new();
    for oid in oid_keys {
        let Some(layers_vec) = obj_bridge_layers.get_mut(&oid) else {
            continue;
        };
        let n_layers = layers_vec.len();
        for i in 0..n_layers {
            let is_substantial = layers_vec[i].bridge_e_mm
                >= opts.substantial_bridge_min_e_mm - 1e-9
                || layers_vec[i].bridge_max_seg_mm >= opts.substantial_bridge_min_span_mm - 1e-9;
            if !is_substantial {
                continue;
            }
            let z_mm = layers_vec[i].z_mm;
            let obj_dz = layers_vec[i].obj_dz;
            let brg_e = layers_vec[i].bridge_e_mm;
            let brg_max_seg = layers_vec[i].bridge_max_seg_mm;
            let brg_kind = if layers_vec[i].bridge_internal_e_mm >= 0.5 * brg_e && brg_e > 0.0 {
                "internal"
            } else {
                "external"
            };
            let brg_p95_speed = if !layers_vec[i].bridge_speeds.is_empty() {
                let mut sp = layers_vec[i].bridge_speeds.clone();
                weighted_quantile(&mut sp, 0.95)
            } else {
                0.0
            };
            let brg_mean_w = if !layers_vec[i].bridge_widths.is_empty() {
                let w_e: f64 = layers_vec[i].bridge_widths.iter().map(|p| p.1).sum();
                if w_e > 1e-9 {
                    layers_vec[i]
                        .bridge_widths
                        .iter()
                        .map(|p| p.0 * p.1)
                        .sum::<f64>()
                        / w_e
                } else {
                    0.0
                }
            } else {
                0.0
            };
            let mut dilated: FxHashSet<i64> = FxHashSet::default();
            dilated.reserve(layers_vec[i].bridge_cells.len().saturating_mul(9));
            for &packed in layers_vec[i].bridge_cells.iter() {
                let ix = (packed >> 32) as i32;
                let iy = (packed as u32) as i32;
                for dx in -1..=1 {
                    for dy in -1..=1 {
                        dilated.insert((((ix + dx) as i64) << 32) | (((iy + dy) as u32) as i64));
                    }
                }
            }

            let mut post_layers = Vec::new();
            let b_seq = layers_vec[i].obj_layer_seq_idx;
            let max_dz_mm = (opts.post_bridge_max_layers as f64) * 0.35 + 0.15;
            for nxt in layers_vec.iter().skip(i + 1) {
                let off = nxt.obj_layer_seq_idx.saturating_sub(b_seq);
                if off == 0 {
                    continue;
                }
                if off > opts.post_bridge_max_layers {
                    break;
                }
                let dz_mm = nxt.z_mm - z_mm;
                if dz_mm <= 0.01 || dz_mm > max_dz_mm {
                    continue;
                }
                let mut speed_samples: Vec<(f64, f64)> = Vec::new();
                let mut width_samples: Vec<(f64, f64)> = Vec::new();
                let mut solid_width_long: Vec<(f64, f64)> = Vec::new();
                let mut solid_width_all: Vec<(f64, f64)> = Vec::new();
                let mut seal_e = 0.0_f64;
                let mut solid_e = 0.0_f64;
                let mut overspeed_e = 0.0_f64;
                let mut has_top = false;
                for seg in nxt.sealing_segs.iter() {
                    let hits = dilated.is_empty() || seg.cells.iter().any(|c| dilated.contains(c));
                    if !hits {
                        continue;
                    }
                    seal_e += seg.de;
                    if seg.is_top {
                        has_top = true;
                    } else {
                        solid_e += seg.de;
                        if seg.width_mm > 0.0 {
                            solid_width_all.push((seg.width_mm, seg.de));
                            if seg.seg_len_mm >= 1.0 {
                                solid_width_long.push((seg.width_mm, seg.de));
                            }
                        }
                    }
                    if seg.speed_mm_s > 0.0 {
                        speed_samples.push((seg.speed_mm_s, seg.de));
                        if seg.speed_mm_s > opts.post_bridge_overspeed_mm_s + 1e-6 {
                            overspeed_e += seg.de;
                        }
                    }
                    if seg.width_mm > 0.0 {
                        width_samples.push((seg.width_mm, seg.de));
                    }
                }
                if seal_e <= 1e-6 {
                    continue;
                }
                let p95_sp = if !speed_samples.is_empty() {
                    weighted_quantile(&mut speed_samples, 0.95)
                } else {
                    0.0
                };
                let overspeed_pct = 100.0 * overspeed_e / seal_e;
                let (mean_w, p95_w) = if !width_samples.is_empty() {
                    let w_e: f64 = width_samples.iter().map(|p| p.1).sum();
                    let mw = if w_e > 1e-9 {
                        width_samples.iter().map(|p| p.0 * p.1).sum::<f64>() / w_e
                    } else {
                        0.0
                    };
                    let pw = weighted_quantile(&mut width_samples, 0.95);
                    (mw, pw)
                } else {
                    (0.0, 0.0)
                };
                let solid_src = if !solid_width_long.is_empty() {
                    &mut solid_width_long
                } else {
                    &mut solid_width_all
                };
                let (solid_mean_w, solid_p90_w) = if !solid_src.is_empty() {
                    let sw_e: f64 = solid_src.iter().map(|p| p.1).sum();
                    let smw = if sw_e > 1e-9 {
                        solid_src.iter().map(|p| p.0 * p.1).sum::<f64>() / sw_e
                    } else {
                        0.0
                    };
                    let sp90 = weighted_quantile(solid_src, 0.90);
                    (smw, sp90)
                } else {
                    (0.0, 0.0)
                };
                let nxt_zk = (nxt.z_mm * 100.0).round() as i32;
                let plate_layer_seal_len_mm = [nxt_zk - 1, nxt_zk, nxt_zk + 1]
                    .into_iter()
                    .filter_map(|k| layer_seal_len_by_z.get(&k).copied())
                    .fold(0.0_f64, f64::max);
                post_layers.push(BridgePostLayerEvent {
                    offset: off,
                    z_mm: round_ndigits(nxt.z_mm, 1000.0),
                    layer_height_mm: round_ndigits(nxt.obj_dz, 10000.0),
                    sealing_e_mm: round_ndigits(seal_e, 10000.0),
                    internal_solid_e_mm: round_ndigits(solid_e, 10000.0),
                    p95_speed_mm_s: round_ndigits(p95_sp, 100.0),
                    overspeed_e_pct: round_ndigits(overspeed_pct, 100.0),
                    mean_line_width_mm: round_ndigits(mean_w, 1000.0),
                    p95_line_width_mm: round_ndigits(p95_w, 1000.0),
                    internal_solid_mean_line_width_mm: round_ndigits(solid_mean_w, 1000.0),
                    internal_solid_p90_line_width_mm: round_ndigits(solid_p90_w, 1000.0),
                    has_top_surface: has_top,
                    plate_layer_seal_len_mm: round_ndigits(plate_layer_seal_len_mm, 100.0),
                });
            }

            bridge_events.push(BridgeEventRecord {
                object_id: oid.clone(),
                object_name: oid.clone(),
                z_mm: round_ndigits(z_mm, 1000.0),
                layer_height_mm: round_ndigits(obj_dz, 10000.0),
                bridge_kind: brg_kind.to_string(),
                bridge_e_mm: round_ndigits(brg_e, 10000.0),
                bridge_max_seg_mm: round_ndigits(brg_max_seg, 1000.0),
                bridge_p95_speed_mm_s: round_ndigits(brg_p95_speed, 100.0),
                bridge_mean_line_width_mm: round_ndigits(brg_mean_w, 1000.0),
                post_layers,
            });
        }
    }

    let long_travel_retraction_coverage_pct = if long_travel_count > 0 {
        round_ndigits(
            100.0 * (long_travel_retracted_count as f64) / (long_travel_count as f64),
            100.0,
        )
    } else {
        100.0
    };
    let travel_speed_p50_mm_s = if !travel_speeds_mm_s.is_empty() {
        round_ndigits(weighted_quantile(&mut travel_speeds_mm_s, 0.50), 100.0)
    } else {
        0.0
    };
    let top_surface_q_p95 = if !top_surface_qs.is_empty() {
        round_ndigits(weighted_quantile(&mut top_surface_qs, 0.95), 10000.0)
    } else {
        0.0
    };
    let bottom_surface_q_p95 = if !bottom_surface_qs.is_empty() {
        round_ndigits(weighted_quantile(&mut bottom_surface_qs, 0.95), 10000.0)
    } else {
        0.0
    };
    let internal_solid_q_p95 = if !internal_solid_qs.is_empty() {
        round_ndigits(weighted_quantile(&mut internal_solid_qs, 0.95), 10000.0)
    } else {
        0.0
    };

    if extrusion_after_last_end_macro {
        if tail_aux_max_pct > aux_fan_body_max_pct {
            aux_fan_body_max_pct = tail_aux_max_pct;
        }
        aux_fan_body_events += tail_aux_events;
        if tail_left_aux_max_pct > left_aux_fan_body_max_pct {
            left_aux_fan_body_max_pct = tail_left_aux_max_pct;
        }
        left_aux_fan_body_events += tail_left_aux_events;
    }
    let aux_fan_body_max_pct = round_ndigits(aux_fan_body_max_pct, 100.0);
    let right_filter_fan_body_max_pct = round_ndigits(right_filter_fan_body_max_pct, 100.0);
    let left_aux_fan_body_max_pct = round_ndigits(left_aux_fan_body_max_pct, 100.0);
    let exhaust_fan_body_max_pct = round_ndigits(exhaust_fan_body_max_pct, 100.0);
    let airduct_mode_seen = match (body_saw_m145_cooling, body_saw_m145_retention) {
        (true, true) => Some("mixed".to_string()),
        (true, false) => Some("cooling".to_string()),
        (false, true) => Some("chamber_retention".to_string()),
        (false, false) => match cur_m145_mode {
            Some(0) => Some("cooling".to_string()),
            Some(1) => Some("chamber_retention".to_string()),
            _ => None,
        },
    };
    let use_filtered_normal_fan = !normal_wall_fan_samples_filtered.is_empty()
        && normal_wall_total_ds > 1e-9
        && (normal_wall_skipped_ohc_ds / normal_wall_total_ds) <= 0.50 + 1e-9;
    let normal_fan_src = if use_filtered_normal_fan {
        &mut normal_wall_fan_samples_filtered
    } else {
        &mut normal_wall_fan_samples_all
    };
    let normal_layer_fan_p50_pct = if !normal_fan_src.is_empty() {
        round_ndigits(weighted_quantile(normal_fan_src, 0.50), 100.0)
    } else {
        0.0
    };
    let normal_layer_fan_p90_pct = if !normal_fan_src.is_empty() {
        round_ndigits(weighted_quantile(normal_fan_src, 0.90), 100.0)
    } else {
        0.0
    };
    let inner_wall_q_p95_mm3_s = if !inner_wall_qs.is_empty() {
        round_ndigits(weighted_quantile(&mut inner_wall_qs, 0.95), 10000.0)
    } else {
        0.0
    };
    let wipe_per_layer_p95 = if !wipes_per_layer.is_empty() {
        round_ndigits(weighted_quantile(&mut wipes_per_layer, 0.95), 100.0)
    } else {
        0.0
    };
    let inner_wall_shear_p95_s_inv = if !iw_shear_samples.is_empty() {
        round_ndigits(weighted_quantile(&mut iw_shear_samples, 0.95), 10.0)
    } else {
        0.0
    };

    let mut top_surface_shatter_object_id: Option<String> = None;
    let mut top_surface_shatter_layer = 0usize;
    let mut top_surface_shatter_z_mm = 0.0_f64;
    let mut top_surface_shatter_segs = 0usize;
    let mut top_surface_shatter_reversals = 0usize;
    let mut top_surface_shatter_reversal_pct = 0.0_f64;
    for ((oid, lay), (zm, segs, revs)) in top_surface_layer_stats {
        if segs < 20 {
            continue;
        }
        let pct = 100.0 * (revs as f64) / (segs as f64);
        if revs > top_surface_shatter_reversals
            || (revs == top_surface_shatter_reversals && pct > top_surface_shatter_reversal_pct)
        {
            top_surface_shatter_object_id = Some(oid);
            top_surface_shatter_layer = lay;
            top_surface_shatter_z_mm = zm;
            top_surface_shatter_segs = segs;
            top_surface_shatter_reversals = revs;
            top_surface_shatter_reversal_pct = pct;
        }
    }
    let top_surface_shatter_z_mm = round_ndigits(top_surface_shatter_z_mm, 1000.0);
    let top_surface_shatter_reversal_pct = round_ndigits(top_surface_shatter_reversal_pct, 100.0);

    let feat_e_sorted: BTreeMap<String, f64> = feat_e.into_iter().collect();

    let unwiped_retraction_pct = if total_retraction_count > 0 {
        round_ndigits(
            100.0 * (unwiped_retraction_count as f64) / (total_retraction_count as f64),
            100.0,
        )
    } else {
        0.0
    };
    let mut vlh_churn_window_z_start = 0.0_f64;
    let mut vlh_churn_window_z_end = 0.0_f64;
    let mut vlh_churn_switches = 0usize;
    let mut vlh_churn_reversals = 0usize;
    for seq in obj_layer_h_seq.values() {
        if seq.len() < 7 {
            continue;
        }
        for i in 0..seq.len() {
            let z0 = seq[i].0;
            let mut switches = 0usize;
            let mut rev = 0usize;
            let mut last_dir: i32 = 0;
            let mut prev_hw = seq[i].1;
            let mut z_end = z0;
            for &(zj, hj) in seq.iter().skip(i + 1) {
                if zj - z0 > 5.0 + 1e-6 {
                    break;
                }
                let dh = hj - prev_hw;
                if dh.abs() >= 0.008 {
                    switches += 1;
                    let dir = if dh > 0.0 { 1 } else { -1 };
                    if last_dir != 0 && dir != last_dir {
                        rev += 1;
                    }
                    last_dir = dir;
                    prev_hw = hj;
                    z_end = zj;
                }
            }
            if switches >= 6 && rev >= 2 && switches > vlh_churn_switches {
                vlh_churn_switches = switches;
                vlh_churn_reversals = rev;
                vlh_churn_window_z_start = round_ndigits(z0, 100.0);
                vlh_churn_window_z_end = round_ndigits(z_end, 100.0);
            }
        }
    }

    RawGcodeTextMetrics {
        filament_diameter_mm,
        layer_count,
        pause_count_gcode,
        filament_change_count,
        total_e,
        feat_e: feat_e_sorted,
        peak_q,
        peak_feat,
        peak_feed,
        p99_q,
        overhang_fan_events,
        fan_speed_changes,
        max_fan_changes_single_layer,
        observed_lhs: obs_lhs,
        thin_bridge_cnt,
        thin_bridge_e,
        thin_bridge_buckets: tb_vec,
        bridge_events,
        ow_q_p25,
        ow_q_p90,
        ow_q_ratio,
        has_ow_medians,
        mean_iw_w,
        mean_iw_weld,
        inner_w_e_sum,
        solid_infill_flow_pack_p95,
        solid_infill_overpack_e_pct,
        mean_solid_infill_weld_ratio,
        solid_infill_e_sum: solid_e_sum,
        thin_p95_aspect,
        thin_overwide_pct,
        thin_aspect_e_total,
        long_travel_count,
        long_travel_retracted_count,
        long_travel_retraction_coverage_pct,
        travel_speed_p50_mm_s,
        top_surface_q_p95,
        bottom_surface_q_p95,
        internal_solid_q_p95,
        aux_fan_body_max_pct,
        aux_fan_body_events,
        airduct_mode_seen,
        right_filter_fan_body_max_pct,
        left_aux_fan_body_max_pct,
        left_aux_fan_body_events,
        exhaust_fan_body_max_pct,
        m142_commands,
        fake_end_macro_detected,
        normal_layer_fan_p50_pct,
        normal_layer_fan_p90_pct,
        inner_wall_q_p95_mm3_s,
        top_surface_shatter_object_id,
        top_surface_shatter_layer,
        top_surface_shatter_z_mm,
        top_surface_shatter_segs,
        top_surface_shatter_reversals,
        top_surface_shatter_reversal_pct,
        total_extrusion_len_m: round_ndigits(total_extrusion_len_mm / 1000.0, 10000.0),
        actual_wh_gt35_len_m: round_ndigits(actual_wh_gt35_len_mm / 1000.0, 10000.0),
        actual_wh_gt40_len_m: round_ndigits(actual_wh_gt40_len_mm / 1000.0, 10000.0),
        actual_lw_over_126dn_len_m: round_ndigits(actual_lw_over_126dn_len_mm / 1000.0, 10000.0),
        actual_max_wh: round_ndigits(actual_max_wh, 1000.0),
        actual_max_lw_mm: round_ndigits(actual_max_lw_mm, 1000.0),
        inner_wall_scarf_len_m: round_ndigits(inner_wall_scarf_len_mm / 1000.0, 10000.0),
        wipe_block_count,
        wipe_per_layer_p95,
        q_gt_82pct_mvs_len_m: round_ndigits(q_gt_82pct_mvs_len_mm / 1000.0, 10000.0),
        q_gt_95_len_m: round_ndigits(q_gt_95_len_mm / 1000.0, 10000.0),
        max_inner_wall_speed_mm_s: round_ndigits(max_inner_wall_speed_mm_s, 100.0),
        inner_wall_shear_p95_s_inv,
        max_inner_wall_shear_s_inv: round_ndigits(max_inner_wall_shear_s_inv, 10.0),
        max_iw_speed_jump_mm_s: round_ndigits(max_iw_speed_jump_mm_s, 100.0),
        total_retraction_count,
        unwiped_retraction_count,
        unwiped_retraction_pct,
        max_chained_travel_mm: round_ndigits(max_chained_travel_mm, 100.0),
        chained_travel_gt_40mm_count,
        max_chained_detour_mm: round_ndigits(max_chained_detour_mm, 100.0),
        chained_detour_gt_80mm_count,
        max_single_layer_crawl_dwell_s: round_ndigits(max_single_layer_crawl_dwell_s, 100.0),
        worst_crawl_dwell_layer,
        worst_crawl_dwell_z_mm: round_ndigits(worst_crawl_dwell_z_mm, 1000.0),
        vlh_churn_window_z_start,
        vlh_churn_window_z_end,
        vlh_churn_switches,
        vlh_churn_reversals,
    }
}
