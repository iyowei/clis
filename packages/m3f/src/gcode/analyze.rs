//! Stage-2 G-code full policy evaluator (`analyze_gcode_text`), `slice_info.config` parser,
//! and Bambu Studio CLI warning extractor.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::archive::xml::parse_safe_xml;
use crate::gcode::geom_core::{
    GcodeGeometryAuditPolicy, GcodeGeometryReport, analyze_gcode_geometry,
};
use crate::gcode::panoramic::{
    analyze_benchy_hull_line_gcode_default, audit_gcode_pressure_advance_window,
};
use crate::gcode::text_core::{BridgeEventRecord, GcodeTextKernelOptions, analyze_gcode_text_core};
use crate::physics::interlayer_adhesion::{
    GRAETZ_DEFAULT_MELT_ZONE_HF_MM, GRAETZ_INLET_TEMP_C, InterlayerAdhesionWindowParams,
    calc_graetz_core_temp_drop_c, get_interlayer_adhesion_spec, solve_interlayer_adhesion_window,
};
use crate::physics::materials::{
    MetalStickiness, classify_material_metal_stickiness, get_material_profile,
};
use crate::physics::mechanics_speed::solve_concave_chord_pulling_margin;
use crate::physics::thermal_bridge::{FlowRatioMode, solve_optimal_bridge_band_width};
use crate::physics::{OVERHANG_FAN_TAU_S, round_n};
use crate::rules::profiles::BambuAuditPolicy;
use crate::rules::six_pillars::DeclaredThreadBand;
use crate::rules::stock_catalog::parse_float_str;

pub const SCARF_SLOPE_MAX_ANGLE_CF_DEG: f64 = 0.75;
pub const THIN_LAYER_BRIDGE_MAX_E_MM: f64 = 1.0;

pub const BENIGN_CLI_LOG_SUBSTRINGS: &[&str] = &[
    "no filament colors found in projects",
    "building nozzle list from filament map",
    "tree support default to organic support",
    "Invalid T command (T65535)",
    "ZFiller: encounter idx from clip",
    "glfw_callback",
    "glfwInit return error",
    "Failed to connect to display",
];

pub const SLICER_WARNING_KEYWORDS: &[&str] = &[
    "floating",
    "overhang",
    "cantilever",
    "outside the print volume",
    "gcode path conflict",
    "collision",
    "empty layer",
    "non-manifold",
    "open edges",
    "support is needed",
    "unsupported",
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SliceInfoPlate {
    pub weight_g: Option<f64>,
    pub prediction_s: Option<i64>,
    pub support_used: bool,
    pub outside: bool,
    pub pause_count: usize,
    pub filament_types: Vec<String>,
    pub filament_ids: Vec<usize>,
    pub filament_used_g: BTreeMap<String, f64>,
    pub object_id_names: BTreeMap<String, String>,
    pub slicer_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThinLayerBridgeHotspot {
    pub object_id: String,
    pub object_name: String,
    pub z_mm: f64,
    pub layer_height_mm: f64,
    pub extrusion_mm: f64,
    pub move_count: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlateGcodeMetrics {
    pub plate_id: i32,
    pub plate_title: String,
    pub slice_returncode: i32,
    pub layer_count: usize,
    pub weight_g: Option<f64>,
    pub prediction_s: Option<i64>,
    pub filament_types_used: Vec<String>,
    pub filament_ids_used: Vec<usize>,
    pub filament_used_g: BTreeMap<String, f64>,
    pub declared_volumetric_limit_mm3s: Option<f64>,
    pub effective_volumetric_limit_mm3s: Option<f64>,
    pub total_extrusion_mm: f64,
    pub feature_extrusion_mm: BTreeMap<String, f64>,
    pub gap_infill_pct: f64,
    pub brim_extrusion_mm: f64,
    pub support_extrusion_mm: f64,
    pub support_used_meta: bool,
    pub outside_bed_meta: bool,
    pub peak_volumetric_flow_mm3s: f64,
    pub p99_volumetric_flow_mm3s: f64,
    pub peak_flow_feature: String,
    pub peak_flow_feedrate_mm_min: f64,
    pub overhang_fan_events: usize,
    pub overhang_fan_per_layer: f64,
    pub fan_speed_changes: usize,
    pub fan_changes_per_layer: f64,
    pub max_fan_changes_single_layer: usize,
    pub observed_layer_heights: Vec<f64>,
    pub has_variable_layer_height: bool,
    #[serde(default)]
    pub vlh_max_adjacent_step_ratio: f64,
    #[serde(default)]
    pub vlh_max_adjacent_delta_mm: f64,
    #[serde(default)]
    pub vlh_cliff_count: usize,
    #[serde(default)]
    pub gcode_observed_object_count: usize,
    #[serde(default)]
    pub expected_plate_object_count: usize,
    #[serde(default)]
    pub outer_wall_spiral_overshoot_count: usize,
    #[serde(default)]
    pub outer_wall_spiral_max_overshoot_mm: f64,
    pub pause_count: usize,
    pub slicer_warnings: Vec<String>,
    pub failures: Vec<String>,
    pub passed: bool,
    pub thin_layer_bridge_count: usize,
    pub thin_layer_bridge_e_mm: f64,
    pub thin_layer_bridge_hotspots: Vec<ThinLayerBridgeHotspot>,
    pub outer_wall_q_p25_mm3s: f64,
    pub outer_wall_q_p90_mm3s: f64,
    pub outer_wall_q_ratio: f64,
    pub mean_inner_wall_width_mm: f64,
    pub mean_inner_wall_weld_ratio: f64,
    #[serde(default)]
    pub solid_infill_flow_pack_p95: f64,
    #[serde(default)]
    pub solid_infill_overpack_e_pct: f64,
    #[serde(default)]
    pub mean_solid_infill_weld_ratio: f64,
    pub thin_layer_p95_aspect_w_h: f64,
    pub thin_layer_overwide_e_pct: f64,
    pub seam_point_count: usize,
    pub seam_violation_count: usize,
    pub min_layer_time_s: Option<f64>,
    pub short_layer_count: usize,
    pub mid_air_segment_count: usize,
    pub mid_air_extrusion_mm: f64,
    pub unhopped_outer_wall_crossings: usize,
    #[serde(default)]
    pub unhopped_solid_surface_scrapes: usize,
    #[serde(default)]
    pub unhopped_solid_scrape_length_mm: f64,
    #[serde(default)]
    pub slope_prefix_solid_scrapes: usize,
    #[serde(default)]
    pub slope_prefix_solid_scrape_length_mm: f64,
    pub qualifying_outer_wall_loops: usize,
    pub scarf_active_outer_loop_pct: f64,
    pub wipe_active_outer_loop_pct: f64,
    pub corner_tucked_outer_loops: usize,
    pub scarf_required_outer_loops: usize,
    pub scarf_required_active_pct: f64,
    pub inner_wall_scarf_active_pct: f64,
    pub outer_scarf_median_step_mm: f64,
    #[serde(default)]
    pub outer_scarf_straight_median_step_mm: f64,
    #[serde(default)]
    pub outer_scarf_straight_step_count: usize,
    pub entire_loop_misuse_count: usize,
    pub scarf_slope_large_loop_count: usize,
    pub scarf_actual_length_p10_mm: f64,
    pub scarf_actual_length_median_mm: f64,
    pub scarf_slope_angle_median_deg: f64,
    pub scarf_slope_angle_p90_deg: f64,
    pub filament_change_count: usize,
    pub slicer_version: String,
    pub geometry_audit: Option<GcodeGeometryReport>,
    pub bridge_events: Vec<BridgeEventRecord>,
    pub long_travel_count: usize,
    pub long_travel_retraction_coverage_pct: f64,
    pub travel_speed_p50_mm_s: f64,
    pub top_surface_q_p95_mm3s: f64,
    #[serde(default)]
    pub top_surface_shatter_object_id: Option<String>,
    #[serde(default)]
    pub top_surface_shatter_layer: usize,
    #[serde(default)]
    pub top_surface_shatter_z_mm: f64,
    #[serde(default)]
    pub top_surface_shatter_segs: usize,
    #[serde(default)]
    pub top_surface_shatter_reversals: usize,
    #[serde(default)]
    pub top_surface_shatter_reversal_pct: f64,
    pub bottom_surface_q_p95_mm3s: f64,
    pub internal_solid_q_p95_mm3s: f64,
    pub concave_hole_count: usize,
    pub min_chord_pulling_sf: Option<f64>,
    pub aux_fan_body_max_pct: f64,
    pub aux_fan_body_events: usize,
    #[serde(default)]
    pub airduct_mode_seen: Option<String>,
    #[serde(default)]
    pub right_filter_fan_body_max_pct: f64,
    #[serde(default)]
    pub left_aux_fan_body_max_pct: f64,
    #[serde(default)]
    pub left_aux_fan_body_events: usize,
    #[serde(default)]
    pub exhaust_fan_body_max_pct: f64,
    #[serde(default)]
    pub m142_commands: Vec<String>,
    pub fake_end_macro_detected: bool,
    pub normal_layer_fan_p50_pct: f64,
    pub normal_layer_fan_p90_pct: f64,
    pub inner_wall_q_p95_mm3_s: f64,
    pub inner_wall_dt_core_c: f64,
    pub ila_as_printed_ratio: Option<f64>,
    pub hull_line_max_jump_ratio: f64,
    pub panoramic_advisories: Vec<String>,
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
    pub max_single_layer_crawl_dwell_s: f64,
    #[serde(default)]
    pub worst_crawl_dwell_layer: usize,
    #[serde(default)]
    pub worst_crawl_dwell_z_mm: f64,
    #[serde(default)]
    pub vlh_churn_switches: usize,
    #[serde(default)]
    pub vlh_churn_reversals: usize,
    #[serde(default)]
    pub scarf_mid_shock_count: usize,
}

pub fn extract_slicer_warnings(
    slice_info_xml: Option<&[u8]>,
    cli_stdout: &str,
    cli_stderr: &str,
) -> Vec<String> {
    let mut warnings = Vec::new();
    if let Some(xml_bytes) = slice_info_xml
        && let Ok(root) = parse_safe_xml(xml_bytes, "Metadata/slice_info.config")
    {
        for w in root.descendants_by_local("warning") {
            let msg = w.attr("msg").unwrap_or("").trim();
            let lvl = w.attr("level").unwrap_or("").trim();
            let code = w.attr("error_code").unwrap_or("").trim();
            if !msg.is_empty() {
                let lvl_s = if lvl.is_empty() { "warn" } else { lvl };
                warnings.push(format!("slice_info[{lvl_s}/{code}]: {msg}"));
            }
        }
    }

    for line in cli_stdout.lines().chain(cli_stderr.lines()) {
        let s = line.trim();
        if s.is_empty() {
            continue;
        }
        if BENIGN_CLI_LOG_SUBSTRINGS.iter().any(|b| s.contains(b)) {
            continue;
        }
        let low = s.to_ascii_lowercase();
        if low.contains("[fatal]") {
            warnings.push(format!("cli: {s}"));
            continue;
        }
        if (low.contains("[warning]") || low.contains("[error]"))
            && (SLICER_WARNING_KEYWORDS.iter().any(|kw| low.contains(kw))
                || low.contains("can not found filament_settings_id")
                || low.contains("load_filaments"))
        {
            warnings.push(format!("cli: {s}"));
        }
    }
    warnings
}

pub fn parse_slice_info_plate(slice_info_xml: Option<&[u8]>) -> SliceInfoPlate {
    let mut info = SliceInfoPlate::default();
    let Some(xml_bytes) = slice_info_xml else {
        return info;
    };
    let Ok(root) = parse_safe_xml(xml_bytes, "Metadata/slice_info.config") else {
        return info;
    };
    for hi in root.descendants_by_local("header_item") {
        if hi.attr("key") == Some("X-BBL-Client-Version") {
            info.slicer_version = hi.attr("value").unwrap_or("").trim().to_string();
        }
    }
    let Some(plate_el) = root.children_by_local("plate").next() else {
        return info;
    };
    for m in plate_el.children_by_local("metadata") {
        let k = m.attr("key").unwrap_or("");
        let v = m.attr("value").unwrap_or("");
        match k {
            "weight" => info.weight_g = parse_float_str(v),
            "prediction" => {
                info.prediction_s = parse_float_str(v).map(|pv| pv.round_ties_even() as i64);
            }
            "support_used" => info.support_used = v.eq_ignore_ascii_case("true"),
            "outside" => info.outside = v.eq_ignore_ascii_case("true"),
            "pause_count" => {
                info.pause_count = parse_float_str(v)
                    .map(|pv| pv.round_ties_even().max(0.0) as usize)
                    .unwrap_or(0);
            }
            _ => {}
        }
    }
    for f_el in plate_el.children_by_local("filament") {
        let ftype = f_el.attr("type").unwrap_or("UNKNOWN").to_string();
        let fid: usize = f_el
            .attr("id")
            .and_then(|s| s.trim().parse::<usize>().ok())
            .filter(|&v| v >= 1)
            .unwrap_or(1);
        let used_g = f_el.attr("used_g").and_then(parse_float_str).unwrap_or(0.0);
        info.filament_used_g
            .insert(format!("slot{fid}:{ftype}"), used_g);
        info.filament_types.push(ftype);
        info.filament_ids.push(fid);
    }
    for o_el in plate_el.children_by_local("object") {
        let oid = o_el.attr("identify_id").unwrap_or("").trim();
        let oname = o_el.attr("name").unwrap_or("").trim();
        if !oid.is_empty() && !oname.is_empty() {
            info.object_id_names
                .insert(oid.to_string(), oname.to_string());
        }
    }
    info
}

#[derive(Debug, Clone)]
pub struct AnalyzeGcodeInput<'a> {
    pub plate_id: i32,
    pub plate_title: String,
    pub filament_diameter_mm: f64,
    pub normal_fan_max_pct: Option<f64>,
    pub overhang_fan_pct: Option<f64>,
    pub declared_volumetric_limit_mm3s: Option<f64>,
    pub effective_volumetric_limit_mm3s: Option<f64>,
    pub volumetric_flow_calibration_scale: f64,
    pub material_volumetric_cap_mm3s: Option<f64>,
    pub policy: &'a BambuAuditPolicy,
    pub slice_info: Option<&'a SliceInfoPlate>,
    pub slicer_warnings: Vec<String>,
    pub slice_returncode: i32,
    pub object_id_names: BTreeMap<String, String>,
    pub bridge_material: Option<String>,
    pub nozzle_diameter_mm: f64,
    pub scarf_angle_threshold_deg: f64,
    pub seam_slope_conditional: bool,
    pub plate_material_id: Option<String>,
    pub bed_type: String,
    pub wall_sequence: String,
    pub precise_outer_wall: bool,
    pub elefant_foot_compensation_mm: f64,
    pub initial_layer_flow_ratio: Option<f64>,
    pub nozzle_temp_c: Option<f64>,
    pub bed_temp_c: Option<f64>,
    pub outer_wall_line_width_mm: f64,
    pub initial_layer_line_width_mm: f64,
    pub entire_loop_enabled: bool,
    pub entire_loop_object_ids: Option<Vec<String>>,
    pub brim_exempt_for_plate: bool,
    pub declared_thread_bands: Vec<DeclaredThreadBand>,
    pub expected_scarf_length_mm: Option<f64>,
    pub expected_plate_object_count: usize,
    pub require_explicit_m900: bool,
}

impl<'a> AnalyzeGcodeInput<'a> {
    pub fn with_policy(plate_id: i32, policy: &'a BambuAuditPolicy) -> Self {
        Self {
            plate_id,
            plate_title: String::new(),
            filament_diameter_mm: 1.75,
            normal_fan_max_pct: None,
            overhang_fan_pct: None,
            declared_volumetric_limit_mm3s: None,
            effective_volumetric_limit_mm3s: None,
            volumetric_flow_calibration_scale: 1.0,
            material_volumetric_cap_mm3s: None,
            policy,
            slice_info: None,
            slicer_warnings: Vec::new(),
            slice_returncode: 0,
            object_id_names: BTreeMap::new(),
            bridge_material: None,
            nozzle_diameter_mm: 0.40,
            scarf_angle_threshold_deg: 120.0,
            seam_slope_conditional: false,
            plate_material_id: None,
            bed_type: "Engineering Plate".to_string(),
            wall_sequence: "inner-outer-inner wall".to_string(),
            precise_outer_wall: false,
            elefant_foot_compensation_mm: 0.0,
            initial_layer_flow_ratio: None,
            nozzle_temp_c: None,
            bed_temp_c: None,
            outer_wall_line_width_mm: 0.45,
            initial_layer_line_width_mm: 0.50,
            entire_loop_enabled: true,
            entire_loop_object_ids: None,
            brim_exempt_for_plate: false,
            declared_thread_bands: Vec::new(),
            expected_scarf_length_mm: None,
            expected_plate_object_count: 0,
            require_explicit_m900: false,
        }
    }
}

pub fn analyze_gcode_text(gcode_text: &str, inp: &AnalyzeGcodeInput<'_>) -> PlateGcodeMetrics {
    let pol = inp.policy;
    let default_sinfo = SliceInfoPlate::default();
    let sinfo = inp.slice_info.unwrap_or(&default_sinfo);

    let mut obj_name_map = sinfo.object_id_names.clone();
    for (k, v) in &inp.object_id_names {
        obj_name_map.insert(k.clone(), v.clone());
    }

    let kernel_opts = GcodeTextKernelOptions {
        filament_diameter_mm: inp.filament_diameter_mm,
        normal_fan_max_pct: inp.normal_fan_max_pct,
        overhang_fan_pct: inp.overhang_fan_pct,
        fan_change_min_delta_pct: pol.fan_change_min_delta_pct,
        min_segment_length_for_flow_mm: pol.min_segment_length_for_flow_mm,
        thin_layer_bridge_threshold_mm: pol.thin_layer_bridge_threshold_mm,
        thin_layer_aspect_max_layer_h_mm: pol.thin_layer_aspect_max_layer_h_mm,
        thin_layer_overwide_aspect_threshold: pol.thin_layer_overwide_aspect_threshold,
        substantial_bridge_min_e_mm: 1.5,
        substantial_bridge_min_span_mm: 4.0,
        post_bridge_max_layers: 4,
        post_bridge_overspeed_mm_s: pol.max_post_bridge_sealing_p95_speed_mm_s,
        nozzle_diameter_mm: if inp.nozzle_diameter_mm > 0.0 {
            inp.nozzle_diameter_mm
        } else {
            0.40
        },
        mvs_mm3s_limit: inp
            .effective_volumetric_limit_mm3s
            .or(inp.declared_volumetric_limit_mm3s)
            .or(inp.material_volumetric_cap_mm3s),
    };
    // Pre-compute G-code geometry policy & kick off text + geometry scans concurrently across cores.
    let eff_plate_mat_early = inp
        .plate_material_id
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| inp.bridge_material.as_deref().filter(|s| !s.is_empty()))
        .or_else(|| {
            sinfo
                .filament_types
                .first()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("PETG-CF");
    let eff_upper_early = eff_plate_mat_early.to_ascii_uppercase();
    let is_cf_or_gf_early = eff_upper_early.contains("-CF") || eff_upper_early.contains("-GF");
    let eff_max_scarf_angle_early = pol.max_scarf_slope_angle_deg.map(|v| {
        if is_cf_or_gf_early {
            v.min(SCARF_SLOPE_MAX_ANGLE_CF_DEG)
        } else {
            v
        }
    });
    let geom_pol_early = GcodeGeometryAuditPolicy {
        seam_forbidden_zones: pol.seam_forbidden_zones.clone(),
        max_seam_violations: pol.max_seam_violations,
        min_layer_time_s: pol.min_layer_time_s,
        max_short_layers: pol.max_short_layers,
        forbid_mid_air_extrusion: pol.forbid_mid_air_extrusion,
        max_mid_air_extrusion_mm: pol.max_mid_air_extrusion_mm,
        max_unhopped_outer_wall_crossings: pol.max_unhopped_outer_wall_crossings,
        max_unhopped_solid_surface_scrapes: if pol.enforce_anti_buildup_budget
            && pol.max_unhopped_outer_wall_crossings.is_some()
        {
            Some(2)
        } else {
            None
        },
        z_hop_safe_mm: pol.z_hop_safe_mm,
        min_travel_length_mm: if is_cf_or_gf_early
            || classify_material_metal_stickiness(eff_plate_mat_early) == MetalStickiness::High
        {
            0.8
        } else {
            2.0
        },
        min_scarf_active_outer_loop_pct: pol.min_scarf_active_outer_loop_pct,
        scarf_min_loop_length_mm: pol.scarf_min_loop_length_mm,
        scarf_angle_threshold_deg: inp.scarf_angle_threshold_deg,
        use_corner_aware_scarf_denominator: inp.seam_slope_conditional,
        forbid_entire_loop_misuse: pol.forbid_entire_loop_gcode_misuse && inp.entire_loop_enabled,
        entire_loop_object_ids: inp.entire_loop_object_ids.clone(),
        max_scarf_slope_angle_deg: eff_max_scarf_angle_early,
        min_scarf_actual_length_ratio: pol.min_scarf_actual_length_ratio,
        expected_scarf_length_mm: inp.expected_scarf_length_mm,
        scarf_slope_min_perimeter_mm: pol.scarf_slope_min_perimeter_mm,
        ..GcodeGeometryAuditPolicy::default()
    };
    let need_geom_early = !pol.seam_forbidden_zones.is_empty()
        || pol.min_layer_time_s.is_some()
        || pol.forbid_mid_air_extrusion
        || pol.max_unhopped_outer_wall_crossings.is_some()
        || pol.min_scarf_active_outer_loop_pct.is_some()
        || pol.forbid_entire_loop_gcode_misuse
        || pol.max_scarf_slope_angle_deg.is_some()
        || pol.min_scarf_actual_length_ratio.is_some()
        || pol.enforce_anti_chord_pulling
        || pol.min_chord_pulling_sf.is_some();

    let (mut raw, pre_geom_rep) = if !gcode_text.is_empty() {
        let (r, g) = rayon::join(
            || analyze_gcode_text_core(gcode_text, &kernel_opts),
            || {
                analyze_gcode_geometry(
                    gcode_text,
                    &geom_pol_early,
                    inp.plate_id,
                    Some(pol.forbid_mid_air_extrusion),
                    Some(pol.max_unhopped_outer_wall_crossings.is_some()),
                )
            },
        );
        (r, Some(g))
    } else {
        (analyze_gcode_text_core(gcode_text, &kernel_opts), None)
    };
    for ev in &mut raw.bridge_events {
        if let Some(nm) = obj_name_map.get(&ev.object_id) {
            ev.object_name = nm.clone();
        }
    }

    let gap_e = raw.feat_e.get("Gap infill").copied().unwrap_or(0.0);
    let gap_pct = if raw.total_e > 1e-9 {
        100.0 * gap_e / raw.total_e
    } else {
        0.0
    };
    let brim_e = raw.feat_e.get("Brim").copied().unwrap_or(0.0);
    let support_e: f64 = raw
        .feat_e
        .iter()
        .filter(|(k, _)| k.to_ascii_lowercase().contains("support"))
        .map(|(_, &v)| v)
        .sum();

    let denom_layers = raw.layer_count.max(1) as f64;
    let ov_per_layer = (raw.overhang_fan_events as f64) / denom_layers;
    let chg_per_layer = (raw.fan_speed_changes as f64) / denom_layers;
    let obs_lhs_sorted = raw.observed_lhs.clone();
    let has_vlh = obs_lhs_sorted.iter().filter(|&&h| h >= 0.06).count() >= 2;
    let pause_count = sinfo.pause_count.max(raw.pause_count_gcode);
    let plate_id = inp.plate_id;

    let mut failures: Vec<String> = Vec::new();
    if inp.slice_returncode != 0 {
        failures.push(format!(
            "盘 {plate_id}: Bambu Studio CLI 切片失败 (returncode={})",
            inp.slice_returncode
        ));
    }
    if sinfo.outside {
        failures.push(format!(
            "盘 {plate_id}: 零件越出热床打印范围 (outside=true)"
        ));
    }
    let cal_scale = inp.volumetric_flow_calibration_scale.max(1.0);
    let physical_peak_q = raw.peak_q / cal_scale;
    if let Some(eff_lim) = inp.effective_volumetric_limit_mm3s
        && physical_peak_q > eff_lim + pol.volumetric_flow_tolerance_mm3s
    {
        let scale_note = if cal_scale > 1.0 + 1e-6 {
            format!(" (除以标定流量 {cal_scale} 得实际熔融 {physical_peak_q:.2} mm³/s)")
        } else {
            String::new()
        };
        failures.push(format!(
            "盘 {plate_id}: 实测峰值体积流量 {:.2} mm³/s{scale_note} 超出安全上限 {eff_lim:.2} mm³/s (+{:.2} 容差, 峰值特征 {})",
            raw.peak_q, pol.volumetric_flow_tolerance_mm3s, raw.peak_feat
        ));
    }
    if let Some(max_fc) = pol.max_gcode_filament_changes
        && raw.filament_change_count > max_fc
    {
        failures.push(format!(
            "盘 {plate_id}: G-code 实切换料指令 {} 次超出上限 {max_fc} (单盘单色零换料废料门禁)",
            raw.filament_change_count
        ));
    }
    if pol.enforce_material_volumetric_caps
        && let Some(mcap) = inp.material_volumetric_cap_mm3s
        && raw.peak_q > mcap + pol.volumetric_flow_tolerance_mm3s
    {
        failures.push(format!(
            "盘 {plate_id}: 原始步进峰值体积流量 {:.2} mm³/s 超出材料物理上限 {mcap:.2} mm³/s (峰值特征 {})",
            raw.peak_q, raw.peak_feat
        ));
    }
    if gap_pct > pol.max_gap_infill_pct {
        failures.push(format!(
            "盘 {plate_id}: Gap infill 填缝占比 {gap_pct:.2}% 超出上限 {:.2}%",
            pol.max_gap_infill_pct
        ));
    }
    if pol.forbid_brim && brim_e > 0.0 && !inp.brim_exempt_for_plate {
        failures.push(format!(
            "盘 {plate_id}: G-code 检出裙边挤出 ({brim_e:.1} mm), 违反零裙边策略"
        ));
    }

    // DIM-04 Stage-2 thread band check
    if pol.enforce_dimensional_precision
        && !inp.declared_thread_bands.is_empty()
        && !gcode_text.is_empty()
    {
        type TbRow = (f64, f64, f64);
        type NamedTbRow = (String, f64, f64, f64);
        let mut tb_by_name: BTreeMap<String, Vec<TbRow>> = BTreeMap::new();
        let mut tb_by_stem: BTreeMap<String, Vec<NamedTbRow>> = BTreeMap::new();
        let mut tb_by_oid: BTreeMap<String, Vec<NamedTbRow>> = BTreeMap::new();
        for tb in &inp.declared_thread_bands {
            if tb.plate_id as i32 != plate_id {
                continue;
            }
            let h_lim = 0.16_f64.min(tb.pitch_mm / 8.0);
            tb_by_name.entry(tb.object_name.clone()).or_default().push((
                tb.z_min_mm,
                tb.z_max_mm,
                h_lim,
            ));
            let stem = Path::new(&tb.object_name)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&tb.object_name)
                .to_string();
            tb_by_stem.entry(stem).or_default().push((
                tb.object_name.clone(),
                tb.z_min_mm,
                tb.z_max_mm,
                h_lim,
            ));
            tb_by_oid
                .entry(tb.object_id.to_string())
                .or_default()
                .push((tb.object_name.clone(), tb.z_min_mm, tb.z_max_mm, h_lim));
        }

        if !tb_by_name.is_empty() {
            let mut matched_tb_names: BTreeSet<String> = BTreeSet::new();
            let mut band_violations: BTreeMap<String, (f64, f64, f64)> = BTreeMap::new();
            let check_tb_entry =
                |canon: &str,
                 z0: f64,
                 z1: f64,
                 h_lim: f64,
                 z_val: f64,
                 lh_val: f64,
                 matched: &mut BTreeSet<String>,
                 viols: &mut BTreeMap<String, (f64, f64, f64)>| {
                    matched.insert(canon.to_string());
                    if z_val >= z0 + 0.25 && z_val <= z1 - 0.25 && lh_val > h_lim + 0.015 {
                        let should_update =
                            viols.get(canon).map(|prev| lh_val > prev.1).unwrap_or(true);
                        if should_update {
                            viols.insert(canon.to_string(), (z_val, lh_val, h_lim));
                        }
                    }
                };

            let mut cur_z_tb: Option<f64> = None;
            let mut saw_object_id = false;
            let mut obj_last_z_tb: BTreeMap<String, f64> = BTreeMap::new();
            for ln in gcode_text.lines() {
                let ls = ln.trim();
                if let Some(rest) = ls.strip_prefix("; Z_HEIGHT:") {
                    cur_z_tb = parse_float_str(rest);
                } else if let Some(rest) = ls.strip_prefix("; OBJECT_ID:")
                    && let Some(cz) = cur_z_tb
                {
                    saw_object_id = true;
                    let oid_k = rest.trim();
                    let oname_k = obj_name_map.get(oid_k).map(String::as_str).unwrap_or(oid_k);
                    if let Some(&prev_z) = obj_last_z_tb.get(oid_k)
                        && cz > prev_z + 1e-4
                    {
                        let dz_obj = cz - prev_z;
                        let mut hit = false;
                        if let Some(rows) = tb_by_name.get(oname_k) {
                            for &(z0, z1, h_lim) in rows {
                                hit = true;
                                check_tb_entry(
                                    oname_k,
                                    z0,
                                    z1,
                                    h_lim,
                                    cz,
                                    dz_obj,
                                    &mut matched_tb_names,
                                    &mut band_violations,
                                );
                            }
                        }
                        if !hit {
                            let stem_k = Path::new(oname_k)
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or(oname_k);
                            if let Some(rows) = tb_by_stem.get(stem_k) {
                                for (canon, z0, z1, h_lim) in rows {
                                    hit = true;
                                    check_tb_entry(
                                        canon,
                                        *z0,
                                        *z1,
                                        *h_lim,
                                        cz,
                                        dz_obj,
                                        &mut matched_tb_names,
                                        &mut band_violations,
                                    );
                                }
                            }
                        }
                        if !hit
                            && !oid_k.is_empty()
                            && let Some(rows) = tb_by_oid.get(oid_k)
                        {
                            for (canon, z0, z1, h_lim) in rows {
                                check_tb_entry(
                                    canon,
                                    *z0,
                                    *z1,
                                    *h_lim,
                                    cz,
                                    dz_obj,
                                    &mut matched_tb_names,
                                    &mut band_violations,
                                );
                            }
                        }
                    }
                    obj_last_z_tb.insert(oid_k.to_string(), cz);
                }
            }

            if saw_object_id && matched_tb_names.is_empty() {
                let keys: Vec<&String> = tb_by_name.keys().collect();
                failures.push(format!(
                    "盘 {plate_id}: DIM-04 实切 G-code 含 OBJECT_ID 但未命中任何本盘声明螺纹对象 {keys:?} (命名/ID 失配, fail-closed)"
                ));
            }
            if !saw_object_id {
                let mut cur_z_tb2: Option<f64> = None;
                let mut cur_feat_tb = String::new();
                for ln in gcode_text.lines() {
                    let ls = ln.trim();
                    if let Some(rest) = ls
                        .strip_prefix("; FEATURE:")
                        .or_else(|| ls.strip_prefix("; TYPE:"))
                    {
                        cur_feat_tb = rest.trim().to_ascii_lowercase();
                    } else if let Some(rest) = ls.strip_prefix("; Z_HEIGHT:") {
                        cur_z_tb2 = parse_float_str(rest);
                    } else if let Some(rest) = ls.strip_prefix("; LAYER_HEIGHT:")
                        && let Some(cz) = cur_z_tb2
                        && !cur_feat_tb.contains("bridge")
                        && let Some(lh_v) = parse_float_str(rest)
                    {
                        for (tb_name, rows) in &tb_by_name {
                            for &(z0, z1, h_lim) in rows {
                                check_tb_entry(
                                    tb_name,
                                    z0,
                                    z1,
                                    h_lim,
                                    cz,
                                    lh_v,
                                    &mut matched_tb_names,
                                    &mut band_violations,
                                );
                            }
                        }
                    }
                }
            }
            for (tb_name, (bad_z, bad_lh, h_lim)) in band_violations {
                failures.push(format!(
                    "盘 {plate_id}: DIM-04 实切螺纹对象 {tb_name:?} 在 Z={bad_z:.2} mm 层高 {bad_lh:.3} mm > 上限 {h_lim:.3} mm (min(0.16, pitch/8))"
                ));
            }
        }
    }

    if pol.forbid_support && (support_e > 0.0 || sinfo.support_used) {
        failures.push(format!(
            "盘 {plate_id}: G-code/slice_info 检出支撑 (support_used={}, 挤出 {support_e:.1} mm), 违反零支撑策略",
            sinfo.support_used
        ));
    }
    if pol.require_variable_layer_height && !has_vlh {
        failures.push(format!(
            "盘 {plate_id}: 真实 G-code 未观测到变层高生效 (观测层高 {obs_lhs_sorted:?})"
        ));
    }
    for &exp_h in &pol.expected_variable_layer_heights {
        if !obs_lhs_sorted.iter().any(|&h| (h - exp_h).abs() <= 0.015) {
            failures.push(format!(
                "盘 {plate_id}: 期望变层高 {exp_h:.2} mm 未在真实 G-code 中生效 (实测 {obs_lhs_sorted:?})"
            ));
        }
    }

    // VLH-SMOOTH-03 + ENUM-GC-01 + AST-08:
    // - VLH-SMOOTH-03: real G-code per-object consecutive outer-wall layer-height smoothness check
    //   (strictly rejects unlocked fine-band 0.20<->0.16 cliffs > 0.030 mm above Z=0.85 mm AND
    //   isolated 1-layer VLH spikes, while still permitting 0.20<->0.24 locked bridge sandwiches).
    // - ENUM-GC-01: verifies every expected non-modifier plate object appeared in G-code tracking.
    // - AST-08: detects outer-wall helical Spiral Lift (G2/G3 Z-hop) swings extending outside the
    //   printed outer-wall 2D convex hull into free air on high-stickiness / CF materials.
    let mut vlh_max_adjacent_step_ratio = 1.0_f64;
    let mut vlh_max_adjacent_delta_mm = 0.0_f64;
    let mut vlh_cliff_count = 0usize;
    let mut vlh_cliff_sample: Option<(f64, f64, f64)> = None;
    let mut gcode_observed_object_ids: BTreeSet<String> = BTreeSet::new();
    let mut gcode_extruding_object_ids: BTreeSet<String> = BTreeSet::new();
    let mut outer_wall_spiral_overshoot_count = 0usize;
    let mut outer_wall_spiral_max_overshoot_mm = 0.0_f64;
    {
        let smooth_ratio_lim = pol.max_vlh_smooth_step_ratio.clamp(1.08, 2.0);
        let smooth_delta_lim = round_n(
            pol.max_vlh_smooth_step_delta_mm * (inp.nozzle_diameter_mm / 0.40),
            4,
        )
        .max(0.015);
        let fine_delta_lim = round_n(0.030 * (inp.nozzle_diameter_mm / 0.40), 4).max(0.015);
        let fine_ceiling_h = round_n(0.205 * (inp.nozzle_diameter_mm / 0.40), 4);

        let mut per_obj_outer_zs: BTreeMap<String, BTreeMap<i64, f64>> = BTreeMap::new();
        let mut per_obj_bridge_zs: BTreeMap<String, Vec<f64>> = BTreeMap::new();
        let mut header_fallback_layers: BTreeMap<i64, (f64, f64)> = BTreeMap::new();
        let mut cur_z_v: Option<f64> = None;
        let mut cur_obj_id = String::from("__plate__");
        let mut in_layer_header = false;

        let mut cur_feat_gc = String::new();
        let mut last_e_feat_gc = String::new();
        let mut gx = 0.0_f64;
        let mut gy = 0.0_f64;
        let mut gz = 0.0_f64;
        let mut layer_ow_pts: Vec<[f64; 2]> = Vec::new();
        let mut layer_ow_spirals: Vec<(f64, f64, f64, f64)> = Vec::new();

        let flush_layer_spirals = |ow_pts: &mut Vec<[f64; 2]>,
                                   spirals: &mut Vec<(f64, f64, f64, f64)>,
                                   overshoot_cnt: &mut usize,
                                   max_ov_mm: &mut f64| {
            if ow_pts.len() >= 3 && !spirals.is_empty() {
                let mut pts = ow_pts.clone();
                pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then_with(|| a[1].total_cmp(&b[1])));
                pts.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4);
                if pts.len() >= 3 {
                    let cross2 = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| -> f64 {
                        (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
                    };
                    let mut lower: Vec<[f64; 2]> = Vec::new();
                    for &p in &pts {
                        while lower.len() >= 2
                            && cross2(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0
                        {
                            lower.pop();
                        }
                        lower.push(p);
                    }
                    let mut upper: Vec<[f64; 2]> = Vec::new();
                    for &p in pts.iter().rev() {
                        while upper.len() >= 2
                            && cross2(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0
                        {
                            upper.pop();
                        }
                        upper.push(p);
                    }
                    lower.pop();
                    upper.pop();
                    lower.extend(upper);
                    let hull = lower;
                    if hull.len() >= 3 {
                        let hn = hull.len();
                        let edges: Vec<([f64; 2], [f64; 2])> = (0..hn)
                            .filter_map(|k| {
                                let a = hull[k];
                                let b = hull[(k + 1) % hn];
                                let dx = b[0] - a[0];
                                let dy = b[1] - a[1];
                                let len = dx.hypot(dy);
                                if len > 1e-6 {
                                    Some((a, [dy / len, -dx / len]))
                                } else {
                                    None
                                }
                            })
                            .collect();
                        for &(sx, sy, iv, jv) in spirals.iter() {
                            let arc_r = iv.hypot(jv);
                            if !(0.15..=8.0).contains(&arc_r) {
                                continue;
                            }
                            let acx = sx + iv;
                            let acy = sy + jv;
                            let mut worst_out = 0.0_f64;
                            for s_idx in 0..16 {
                                let th = (s_idx as f64) * std::f64::consts::TAU / 16.0;
                                let px = acx + arc_r * th.cos();
                                let py = acy + arc_r * th.sin();
                                let mut min_dist_out = f64::NEG_INFINITY;
                                for &(a, n) in &edges {
                                    let d_out = (px - a[0]) * n[0] + (py - a[1]) * n[1];
                                    if d_out > min_dist_out {
                                        min_dist_out = d_out;
                                    }
                                }
                                if min_dist_out > worst_out {
                                    worst_out = min_dist_out;
                                }
                            }
                            if worst_out > 0.25 {
                                *overshoot_cnt += 1;
                                if worst_out > *max_ov_mm {
                                    *max_ov_mm = worst_out;
                                }
                            }
                        }
                    }
                }
            }
            ow_pts.clear();
            spirals.clear();
        };

        let parse_word = |line_s: &str, ch: char| -> Option<f64> {
            for tok in line_s.split_whitespace().skip(1) {
                if tok.starts_with(';') {
                    break;
                }
                if let Some(rest) = tok.strip_prefix(ch)
                    && let Ok(v) = rest.parse::<f64>()
                    && v.is_finite()
                {
                    return Some(v);
                }
            }
            None
        };

        for line in gcode_text.lines() {
            let ls = line.trim();
            if ls == "; CHANGE_LAYER" {
                flush_layer_spirals(
                    &mut layer_ow_pts,
                    &mut layer_ow_spirals,
                    &mut outer_wall_spiral_overshoot_count,
                    &mut outer_wall_spiral_max_overshoot_mm,
                );
                in_layer_header = true;
            } else if let Some(rest) = ls.strip_prefix("; Z_HEIGHT:") {
                cur_z_v = rest.trim().parse::<f64>().ok();
            } else if let Some(rest) = ls.strip_prefix("; start printing object, unique label id:")
            {
                let oid = rest.trim();
                if !oid.is_empty() {
                    cur_obj_id = oid.to_string();
                    gcode_observed_object_ids.insert(oid.to_string());
                }
                in_layer_header = false;
            } else if let Some(rest) = ls.strip_prefix("; OBJECT_ID:") {
                let oid = rest.trim();
                if !oid.is_empty() {
                    gcode_observed_object_ids.insert(oid.to_string());
                }
            } else if ls.starts_with("; stop printing object") {
                cur_obj_id = String::from("__plate__");
            } else if let Some(rest) = ls.strip_prefix("; LAYER_HEIGHT:")
                && let Ok(lh_v) = rest.trim().parse::<f64>()
                && lh_v > 0.03
            {
                if in_layer_header
                    && let Some(z_v) = cur_z_v
                    && z_v > 0.60
                {
                    let z_key = (z_v * 1000.0).round() as i64;
                    header_fallback_layers.entry(z_key).or_insert((z_v, lh_v));
                }
                in_layer_header = false;
            } else if let Some(rest) = ls.strip_prefix("; FEATURE:") {
                in_layer_header = false;
                let feat = rest.trim();
                cur_feat_gc = feat.to_string();
                let is_part_layer_feat = matches!(
                    feat,
                    "Outer wall"
                        | "Inner wall"
                        | "Overhang wall"
                        | "Top surface"
                        | "Bottom surface"
                        | "Internal solid infill"
                        | "Sparse infill"
                        | "Gap infill"
                );
                if (feat.eq_ignore_ascii_case("Bridge")
                    || feat.eq_ignore_ascii_case("Internal bridge"))
                    && let Some(z_v) = cur_z_v
                    && z_v > 0.03
                {
                    let bvec = per_obj_bridge_zs.entry(cur_obj_id.clone()).or_default();
                    if bvec.last().is_none_or(|&prev| (prev - z_v).abs() > 0.02) {
                        bvec.push(z_v);
                    }
                }
                if is_part_layer_feat
                    && let Some(z_v) = cur_z_v
                    && z_v > 0.03
                {
                    let z_key = (z_v * 1000.0).round() as i64;
                    per_obj_outer_zs
                        .entry(cur_obj_id.clone())
                        .or_default()
                        .entry(z_key)
                        .or_insert(z_v);
                }
            } else if ls.starts_with("G0 ")
                || ls.starts_with("G1 ")
                || ls.starts_with("G2 ")
                || ls.starts_with("G3 ")
            {
                let nx = parse_word(ls, 'X').unwrap_or(gx);
                let ny = parse_word(ls, 'Y').unwrap_or(gy);
                let nz_opt = parse_word(ls, 'Z');
                let nz = nz_opt.unwrap_or(gz);
                let ev = parse_word(ls, 'E').unwrap_or(0.0);
                if ev > 0.0 && ((nx - gx).abs() > 1e-4 || (ny - gy).abs() > 1e-4) {
                    if cur_obj_id != "__plate__" {
                        gcode_extruding_object_ids.insert(cur_obj_id.clone());
                    }
                    last_e_feat_gc = cur_feat_gc.clone();
                    if cur_feat_gc == "Outer wall" {
                        layer_ow_pts.push([nx, ny]);
                    }
                } else if (ls.starts_with("G2 ") || ls.starts_with("G3 "))
                    && let Some(zv) = nz_opt
                    && zv - gz > 0.05
                    && zv - gz < 2.5
                    && ev <= 0.0
                    && last_e_feat_gc == "Outer wall"
                    && let (Some(iv), Some(jv)) = (parse_word(ls, 'I'), parse_word(ls, 'J'))
                {
                    layer_ow_spirals.push((gx, gy, iv, jv));
                }
                gx = nx;
                gy = ny;
                gz = nz;
            }
        }
        flush_layer_spirals(
            &mut layer_ow_pts,
            &mut layer_ow_spirals,
            &mut outer_wall_spiral_overshoot_count,
            &mut outer_wall_spiral_max_overshoot_mm,
        );

        let max_valid_dz = (inp.nozzle_diameter_mm * 0.90).max(0.36);
        let mut eval_heights = |heights: &[(f64, f64)], bridge_zs: &[f64]| {
            let mut prev_h: Option<f64> = None;
            for (idx_h, &(z_v, lh_v)) in heights.iter().enumerate() {
                if let Some(ph) = prev_h {
                    let sr = ph.max(lh_v) / ph.min(lh_v).max(1e-9);
                    let sd = (ph - lh_v).abs();
                    if sr > vlh_max_adjacent_step_ratio {
                        vlh_max_adjacent_step_ratio = sr;
                    }
                    if sd > vlh_max_adjacent_delta_mm {
                        vlh_max_adjacent_delta_mm = sd;
                    }
                    // Mirror VLH-SMOOTH-01 bridge-lock symmetry: a 0.16<->0.20 (<=1.28x, <=0.04mm)
                    // transition inside a real bridge consolidation/sealing sandwich ([bz-1.70..bz+0.90])
                    // is physically locked to 0.20 mm by BRG-01; all unlocked interior boundaries still
                    // require strict <=0.030 mm (e.g. 0.18 mm step between 0.20 and 0.16).
                    let near_bridge = bridge_zs
                        .iter()
                        .any(|&bz| z_v >= bz - 1.70 && z_v <= bz + 0.90);
                    let is_fine_interior =
                        !near_bridge && ph.max(lh_v) <= fine_ceiling_h + 1e-4 && z_v > 0.92;
                    let eff_d_lim = if is_fine_interior {
                        fine_delta_lim
                    } else {
                        smooth_delta_lim
                    };
                    if sr > smooth_ratio_lim + 1e-3 || sd > eff_d_lim + 1e-3 {
                        vlh_cliff_count += 1;
                        if vlh_cliff_sample.is_none() {
                            vlh_cliff_sample = Some((z_v, ph, lh_v));
                        }
                    }
                }
                // Detect isolated 1-layer fine-band VLH orphan spike (e.g. 0.20 -> 0.16 (1L) -> 0.20)
                if idx_h >= 1 && idx_h + 1 < heights.len() && z_v > 0.65 {
                    let h_prev = heights[idx_h - 1].1;
                    let h_next = heights[idx_h + 1].1;
                    if (h_prev - h_next).abs() <= 0.012 && h_prev - lh_v >= fine_delta_lim - 1e-3 {
                        vlh_cliff_count += 1;
                        if vlh_cliff_sample.is_none() {
                            vlh_cliff_sample = Some((z_v, h_prev, lh_v));
                        }
                    }
                }
                prev_h = Some(lh_v);
            }
        };

        if !per_obj_outer_zs.is_empty() {
            for (oid_key, z_map) in &per_obj_outer_zs {
                let zs: Vec<f64> = z_map.values().copied().collect();
                let mut obj_heights: Vec<(f64, f64)> = Vec::with_capacity(zs.len());
                for win in zs.windows(2) {
                    let dz = win[1] - win[0];
                    if win[1] > 0.60 && dz > 0.03 && dz <= max_valid_dz {
                        obj_heights.push((win[1], dz));
                    }
                }
                let bzs = per_obj_bridge_zs
                    .get(oid_key)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                eval_heights(&obj_heights, bzs);
            }
        } else {
            let fallback_vec: Vec<(f64, f64)> = header_fallback_layers.values().copied().collect();
            let all_bzs: Vec<f64> = per_obj_bridge_zs.values().flatten().copied().collect();
            eval_heights(&fallback_vec, &all_bzs);
        }

        if pol.enforce_vlh_curve_smoothing && vlh_cliff_count > 0 {
            let sample = vlh_cliff_sample
                .map(|(z, a, b)| format!(" (如 Z={z:.2} mm: {a:.2}->{b:.2} mm)"))
                .unwrap_or_default();
            let mut reasons = Vec::new();
            if vlh_max_adjacent_step_ratio > smooth_ratio_lim + 1e-4 {
                reasons.push(format!(
                    "最大比 {vlh_max_adjacent_step_ratio:.2}x>{smooth_ratio_lim:.2}x"
                ));
            }
            if vlh_max_adjacent_delta_mm > fine_delta_lim + 1e-4 {
                reasons.push(format!(
                    "ΔH={vlh_max_adjacent_delta_mm:.3}>{fine_delta_lim:.3} mm"
                ));
            }
            let reason_str = if reasons.is_empty() {
                format!(
                    "最大比 {vlh_max_adjacent_step_ratio:.2}x, ΔH={vlh_max_adjacent_delta_mm:.3} mm"
                )
            } else {
                reasons.join(" 且 ")
            };
            failures.push(format!(
                "VLH-SMOOTH-03: 盘 {plate_id}: 实切 G-code 检出 {vlh_cliff_count} 处相邻层高陡崖/单层孤岛跳变 ({reason_str}){sample}, 请使用 `m3f solve vlh-smooth` 平滑变层高曲线"
            ));
        }
        if inp.expected_plate_object_count > 0
            && !gcode_observed_object_ids.is_empty()
            && gcode_observed_object_ids.len() < inp.expected_plate_object_count
        {
            failures.push(format!(
                "ENUM-GC-01: 盘 {plate_id}: 实切 G-code 仅观测到 {} 个对象 ID, 少于本盘声明的 {} 个实体对象 (存在切片丢件或对象漏审)",
                gcode_observed_object_ids.len(),
                inp.expected_plate_object_count
            ));
        }
        let unaudited_gc_objs: Vec<&String> = gcode_extruding_object_ids
            .iter()
            .filter(|oid| !per_obj_outer_zs.contains_key(*oid))
            .collect();
        if !unaudited_gc_objs.is_empty() {
            failures.push(format!(
                "ENUM-GC-01: 盘 {plate_id}: 实切 G-code 中 {} 个挤出对象 ({unaudited_gc_objs:?}) 未进入逐对象层高/外墙追踪, 存在漏审风险",
                unaudited_gc_objs.len()
            ));
        }
        let is_sticky_or_cf_plate = inp.plate_material_id.as_deref().is_some_and(|m| {
            let mu = m.to_ascii_uppercase();
            mu.contains("CF")
                || mu.contains("GF")
                || classify_material_metal_stickiness(m) == MetalStickiness::High
        }) || sinfo.filament_types.iter().any(|ft| {
            let fu = ft.to_ascii_uppercase();
            fu.contains("CF")
                || fu.contains("GF")
                || classify_material_metal_stickiness(ft) == MetalStickiness::High
        });
        if pol.enforce_anti_stringing_controls
            && is_sticky_or_cf_plate
            && outer_wall_spiral_overshoot_count >= 10
            && outer_wall_spiral_max_overshoot_mm > 0.30
        {
            failures.push(format!(
                "AST-08: 盘 {plate_id}: 高粘附/碳纤料实切 G-code 检出 {outer_wall_spiral_overshoot_count} 次外墙 Spiral Lift 螺旋抬刀甩出外壁至空中 (最大外甩 +{outer_wall_spiral_max_overshoot_mm:.2} mm), 极易在外壁拉出硬胡须与积料坨, 请将 filament_z_hop_types 设为 'Slope Lift'"
            ));
        }
    }
    if pol.fail_on_slicer_warnings && !inp.slicer_warnings.is_empty() {
        let preview: Vec<&String> = inp.slicer_warnings.iter().take(3).collect();
        failures.push(format!(
            "盘 {plate_id}: 切片器报告 {} 条告警: {preview:?}",
            inp.slicer_warnings.len()
        ));
    }

    let thin_bridge_hotspots: Vec<ThinLayerBridgeHotspot> = raw
        .thin_bridge_buckets
        .iter()
        .map(|(oid, z_val, lh_val, esum, mcnt)| ThinLayerBridgeHotspot {
            object_id: oid.clone(),
            object_name: obj_name_map
                .get(oid)
                .cloned()
                .unwrap_or_else(|| oid.clone()),
            z_mm: *z_val,
            layer_height_mm: *lh_val,
            extrusion_mm: round_n(*esum, 3),
            move_count: *mcnt,
        })
        .collect();

    if pol.forbid_thin_layer_bridges
        && raw.thin_bridge_cnt > 0
        && raw.thin_bridge_e > THIN_LAYER_BRIDGE_MAX_E_MM
    {
        let hotspot_str = if !thin_bridge_hotspots.is_empty() {
            let desc: Vec<String> = thin_bridge_hotspots
                .iter()
                .take(6)
                .map(|h| {
                    format!(
                        "{}@Z={:.2}mm(H={:.2}, E={:.1}mm)",
                        h.object_name, h.z_mm, h.layer_height_mm, h.extrusion_mm
                    )
                })
                .collect();
            format!(" | 热点定位: {}", desc.join(", "))
        } else {
            String::new()
        };
        failures.push(format!(
            "盘 {plate_id}: 检出 {} 层薄层高 (< {:.3} mm) 桥接 (挤出 {:.1} mm){hotspot_str}, 易诱发折返推泥起球/内部厚桥接撞车, 请经高度范围修改器抬升至 0.20 mm 黄金桥接层高",
            raw.thin_bridge_cnt, pol.thin_layer_bridge_threshold_mm, raw.thin_bridge_e
        ));
    }
    if let Some(max_owq) = pol.max_outer_wall_q_ratio
        && raw.has_ow_medians
        && raw.ow_q_ratio > max_owq
    {
        failures.push(format!(
            "盘 {plate_id}: 外墙层间体积流量 P90/P25 比值 {:.2}x ({:.2}..{:.2} mm³/s) 超出上限 {max_owq:.2}x, 易出现水平光泽色带",
            raw.ow_q_ratio, raw.ow_q_p25, raw.ow_q_p90
        ));
    }
    if let Some(min_iw) = pol.min_inner_wall_weld_ratio
        && raw.inner_w_e_sum > 1e-9
        && raw.mean_iw_weld < min_iw
    {
        failures.push(format!(
            "盘 {plate_id}: 内墙加权平焊颈接触率 {:.3} (均宽 {:.3} mm) 低于强度下限 {min_iw:.3}",
            raw.mean_iw_weld, raw.mean_iw_w
        ));
    }
    if let Some(max_p95) = pol.max_thin_layer_gcode_p95_aspect_w_h
        && raw.thin_aspect_e_total > 1e-9
        && raw.thin_p95_aspect > max_p95
    {
        failures.push(format!(
            "盘 {plate_id}: 薄层 (<= {:.2} mm) 内墙/实心宽扁比 P95={:.2} 超出防刨料上限 {max_p95:.2} (W/H>{:.1} 占比 {:.1}%), 易粘嘴挂料拉毛刺",
            pol.thin_layer_aspect_max_layer_h_mm,
            raw.thin_p95_aspect,
            pol.thin_layer_overwide_aspect_threshold,
            raw.thin_overwide_pct
        ));
    }
    if let Some(max_ovw) = pol.max_thin_layer_overwide_e_pct
        && raw.thin_aspect_e_total > 1e-9
        && raw.thin_overwide_pct > max_ovw
    {
        failures.push(format!(
            "盘 {plate_id}: 薄层超宽挤出占比 {:.1}% (W/H > {:.2}) 超出上限 {max_ovw:.1}%",
            raw.thin_overwide_pct, pol.thin_layer_overwide_aspect_threshold
        ));
    }

    // Bridge + post-bridge sealing protection
    if pol.enforce_bridge_sealing_protection && !raw.bridge_events.is_empty() {
        let mut mat_candidates: Vec<&str> = Vec::new();
        if let Some(ref bm) = inp.bridge_material {
            mat_candidates.push(bm.as_str());
        }
        for ft in &sinfo.filament_types {
            mat_candidates.push(ft.as_str());
        }
        let is_high_stickiness_plate = if mat_candidates.is_empty() {
            true
        } else {
            mat_candidates
                .iter()
                .any(|m| classify_material_metal_stickiness(m) == MetalStickiness::High)
        };
        let eff_brg_mat = mat_candidates.first().copied().unwrap_or("PETG-CF");
        let (eff_brg_mat_key, eff_brg_elastomer) = match get_material_profile(eff_brg_mat) {
            Ok(mp) => (
                mp.brand_key.unwrap_or(mp.material_id).to_string(),
                mp.is_elastomer,
            ),
            Err(_) => ("PETG-CF".to_string(), false),
        };
        let eff_noz_d = if inp.nozzle_diameter_mm > 0.0 {
            inp.nozzle_diameter_mm
        } else {
            0.40
        };
        for ev in &raw.bridge_events {
            if ev.bridge_p95_speed_mm_s > pol.max_gcode_bridge_p95_speed_mm_s + 1e-6 {
                failures.push(format!(
                    "盘 {plate_id}: 对象 {:?}@Z={:.2}mm ({} 桥接, 跨距 {:.1}mm) G-code 桥接速度 P95={:.1} mm/s > 上限 {:.1} mm/s (高速桥接易拉断下垂/修改器 Z 错位)",
                    ev.object_name,
                    ev.z_mm,
                    ev.bridge_kind,
                    ev.bridge_max_seg_mm,
                    ev.bridge_p95_speed_mm_s,
                    pol.max_gcode_bridge_p95_speed_mm_s
                ));
            }
            let n_slow_req = pol.min_bridge_slow_sealing_layers.max(
                if ev.bridge_kind == "external" && ev.bridge_max_seg_mm >= 15.0 {
                    3
                } else {
                    pol.min_bridge_slow_sealing_layers
                },
            );
            let max_narrow_off = if is_high_stickiness_plate && ev.layer_height_mm <= 0.25 {
                2
            } else {
                1
            };
            let dwell_lim_for_brg_s = if is_cf_or_gf_early { 240.0 } else { 180.0 };
            for pl in &ev.post_layers {
                let off = pl.offset;
                let a_fil_mm2 = std::f64::consts::PI * (0.875_f64 * 0.875_f64);
                let est_seal_len_mm = if pl.layer_height_mm > 0.05 && pl.mean_line_width_mm > 0.15 {
                    (pl.sealing_e_mm * a_fil_mm2) / (pl.layer_height_mm * pl.mean_line_width_mm)
                } else {
                    0.0
                };
                // Reconcile BRG-03 & SPD-01 vs BRG-DWELL-02 on solid floors where 10 mm/s (the SPD-01 cap)
                // sealing speed would mathematically exceed the radiant-scorch dwell ceiling (180s neat / 240s CF).
                let scorch_guarded_large_floor = is_high_stickiness_plate
                    && (est_seal_len_mm > 10.0 * dwell_lim_for_brg_s
                        || pl.plate_layer_seal_len_mm > 10.0 * dwell_lim_for_brg_s);
                let eff_seal_speed_cap = if scorch_guarded_large_floor {
                    pol.max_post_bridge_sealing_p95_speed_mm_s.max(38.0)
                } else {
                    pol.max_post_bridge_sealing_p95_speed_mm_s
                };
                if (1..=max_narrow_off).contains(&off) {
                    if pl.p95_speed_mm_s > eff_seal_speed_cap + 1e-6 {
                        let top_note = if pl.has_top_surface {
                            ", 含 Top surface"
                        } else {
                            ""
                        };
                        failures.push(format!(
                            "盘 {plate_id}: 对象 {:?}@Z={:.2}mm 桥上 +{off} 层 (Z={:.2}mm{top_note}) 封顶速度 P95={:.1} mm/s > 上限 {:.1} mm/s (高速封顶易冲穿未硬化桥丝, 请用 make_bridge_height_range_rules 保护 +{max_narrow_off} 层)",
                            ev.object_name,
                            ev.z_mm,
                            pl.z_mm,
                            pl.p95_speed_mm_s,
                            eff_seal_speed_cap
                        ));
                    }
                    if !scorch_guarded_large_floor
                        && pl.overspeed_e_pct > pol.max_post_bridge_overspeed_e_pct + 1e-6
                    {
                        failures.push(format!(
                            "盘 {plate_id}: 对象 {:?}@Z={:.2}mm 桥上 +{off} 层 (Z={:.2}mm) 超速封顶挤出占比 {:.1}% > 上限 {:.1}% (拦截慢速均值掩盖局部高速冲穿)",
                            ev.object_name,
                            ev.z_mm,
                            pl.z_mm,
                            pl.overspeed_e_pct,
                            pol.max_post_bridge_overspeed_e_pct
                        ));
                    }
                } else if off > max_narrow_off
                    && off <= n_slow_req
                    && pl.p95_speed_mm_s > 45.0 + 1e-6
                {
                    failures.push(format!(
                        "盘 {plate_id}: 对象 {:?}@Z={:.2}mm 桥上 +{off} 恢复封顶层 (Z={:.2}mm) 速度 P95={:.1} mm/s > 恢复压实上限 45.0 mm/s (BRG-DWELL-01 协同护栏)",
                        ev.object_name, ev.z_mm, pl.z_mm, pl.p95_speed_mm_s
                    ));
                }
                if pol.enforce_post_bridge_narrow_lock_width
                    && !eff_brg_elastomer
                    && !scorch_guarded_large_floor
                    && (1..=max_narrow_off).contains(&off)
                    && pl.internal_solid_e_mm > 1e-6
                {
                    let solid_check_w = if pl.internal_solid_p90_line_width_mm > 0.0 {
                        pl.internal_solid_p90_line_width_mm
                    } else {
                        pl.internal_solid_mean_line_width_mm
                    };
                    if solid_check_w > 0.0 {
                        let raw_h_lock = if pl.layer_height_mm > 0.0
                            && (ev.layer_height_mm - pl.layer_height_mm) > 0.0
                            && (ev.layer_height_mm - pl.layer_height_mm) <= 0.025 + 1e-9
                        {
                            ev.layer_height_mm
                        } else if pl.layer_height_mm > 0.0 {
                            pl.layer_height_mm
                        } else {
                            ev.layer_height_mm
                        };
                        let eff_pl_h = if raw_h_lock > 0.0 {
                            raw_h_lock.clamp(0.16, 0.28)
                        } else {
                            0.20
                        };
                        if let Ok(opt_bw) = solve_optimal_bridge_band_width(
                            eff_pl_h,
                            &eff_brg_mat_key,
                            eff_noz_d,
                            None,
                            0.98,
                            FlowRatioMode::Calibrated,
                        ) {
                            let wb_exp = opt_bw.solid_infill_width_mm;
                            if solid_check_w > wb_exp + 0.04 + 1e-6 {
                                failures.push(format!(
                                    "盘 {plate_id}: 对象 {:?}@Z={:.2}mm 桥上 +{off} 层 (Z={:.2}mm, H={eff_pl_h:.2}mm) 实心封顶线宽 P90={solid_check_w:.2} mm (均宽 {:.2} mm) > 窄线宽锁上限 {:.2} mm (W_b={wb_exp:.2} mm, D_n={eff_noz_d} mm; 严禁在桥上首两层过早跳回 0.45 mm 宽道致热载荷暴涨压垮桥层)",
                                    ev.object_name,
                                    ev.z_mm,
                                    pl.z_mm,
                                    pl.internal_solid_mean_line_width_mm,
                                    wb_exp + 0.04
                                ));
                            }
                        }
                    }
                }
            }
        }
    }

    // Pillars A/B/C Stage-2 G-code gates
    let eff_plate_mat = inp
        .plate_material_id
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| inp.bridge_material.as_deref().filter(|s| !s.is_empty()))
        .or_else(|| {
            sinfo
                .filament_types
                .first()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("PETG-CF");

    if let Some(max_lh_ratio) = pol.max_layer_height_nozzle_ratio
        && !obs_lhs_sorted.is_empty()
        && inp.nozzle_diameter_mm > 0.0
    {
        let max_obs_lh = obs_lhs_sorted.iter().copied().fold(0.0_f64, f64::max);
        if max_obs_lh / inp.nozzle_diameter_mm > max_lh_ratio + 1e-6 {
            failures.push(format!(
                "盘 {plate_id}: STR-04 实切 G-code 最大层高 {max_obs_lh:.3} mm ({:.2}*D_n) > 上限 {max_lh_ratio}*D_n",
                max_obs_lh / inp.nozzle_diameter_mm
            ));
        }
    }
    if pol.enforce_structural_slicing_strength
        && raw.layer_count >= 5
        && raw.total_e > 10.0
        && pol.min_wall_loops.is_none_or(|w| w >= 2)
        && raw.feat_e.get("Inner wall").copied().unwrap_or(0.0) <= 1e-6
    {
        failures.push(format!(
            "盘 {plate_id}: STR-01 实切 G-code 在 {} 层内未观测到任何 Inner wall 挤出, 疑似退化为单壁空壳",
            raw.layer_count
        ));
    }
    if let Some(min_cov) = pol.min_long_travel_retraction_coverage_pct
        && raw.long_travel_count > 0
        && raw.long_travel_retraction_coverage_pct < min_cov - 1e-6
    {
        failures.push(format!(
            "盘 {plate_id}: AST-05 实切 G-code 长距空移 (>2.5 mm, N={}) 回抽覆盖率 {:.1}% < 下限 {min_cov:.1}%",
            raw.long_travel_count, raw.long_travel_retraction_coverage_pct
        ));
    }
    if let Some(min_trv_p50) = pol.min_gcode_travel_speed_p50_mm_s
        && raw.long_travel_count > 0
        && raw.travel_speed_p50_mm_s > 0.0
    {
        let eff_t_floor = if eff_plate_mat.to_ascii_uppercase().contains("TPU") {
            min_trv_p50.min(250.0)
        } else {
            min_trv_p50
        };
        if raw.travel_speed_p50_mm_s < eff_t_floor - 1e-6 {
            failures.push(format!(
                "盘 {plate_id}: AST-05 实切 G-code 空移速度 P50={:.1} mm/s < 下限 {eff_t_floor:.1} mm/s (空移过慢易拉丝)",
                raw.travel_speed_p50_mm_s
            ));
        }
    }

    if pol.enforce_surface_finish_quality
        && raw.top_surface_shatter_segs >= 20
        && raw.top_surface_shatter_reversals >= 12
        && raw.top_surface_shatter_reversal_pct >= 20.0
    {
        let oid_disp = raw
            .top_surface_shatter_object_id
            .as_deref()
            .unwrap_or("plate");
        failures.push(format!(
            "盘 {plate_id}: SRF-GC-01 对象 {oid_disp} 第 {} 层 (Z={:.2}mm) 顶面检出 {} 次短距急折返锯齿 ({}/{} 段, {:.1}%) — 疑似窄环槽/斜角边界将 monotonic 45° 斜线切碎; 若 TSP-01 放行 concentric 则可在对象级设 top_surface_pattern='concentric' (+ top_one_wall_type='not apply'), 若为 M1_MONOTONIC_REQUIRED (禁 concentric) 请改调 infill_direction (如 90°)、top_surface_line_width (如 0.44 mm) 或顶面层高",
            raw.top_surface_shatter_layer,
            raw.top_surface_shatter_z_mm,
            raw.top_surface_shatter_reversals,
            raw.top_surface_shatter_reversals,
            raw.top_surface_shatter_segs,
            raw.top_surface_shatter_reversal_pct
        ));
    }

    let mvs_ref_srf = inp
        .effective_volumetric_limit_mm3s
        .or(inp.declared_volumetric_limit_mm3s)
        .or(inp.material_volumetric_cap_mm3s);
    if let Some(mvs_ref) = mvs_ref_srf
        && mvs_ref > 0.0
    {
        if let Some(tb_ratio) = pol.max_top_bottom_q_mvs_ratio {
            let q_tb_lim = tb_ratio * mvs_ref;
            if raw.top_surface_q_p95 > q_tb_lim + 0.05 {
                failures.push(format!(
                    "盘 {plate_id}: SRF-06 实切 Top surface Q_p95={:.2} mm³/s > {tb_ratio:.2}×MVS ({q_tb_lim:.2} mm³/s)",
                    raw.top_surface_q_p95
                ));
            }
            if raw.bottom_surface_q_p95 > q_tb_lim + 0.05 {
                failures.push(format!(
                    "盘 {plate_id}: RPL-06 实切 Bottom surface Q_p95={:.2} mm³/s > {tb_ratio:.2}×MVS ({q_tb_lim:.2} mm³/s)",
                    raw.bottom_surface_q_p95
                ));
            }
        }
        if let Some(sol_ratio) = pol.max_internal_solid_q_mvs_ratio {
            let q_sol_lim = sol_ratio * mvs_ref;
            if raw.internal_solid_q_p95 > q_sol_lim + 0.05 {
                failures.push(format!(
                    "盘 {plate_id}: SRF-06 实切 Internal solid infill Q_p95={:.2} mm³/s > {sol_ratio:.2}×MVS ({q_sol_lim:.2} mm³/s)",
                    raw.internal_solid_q_p95
                ));
            }
        }
    }

    if pol.enforce_anti_buildup_budget
        && raw.solid_infill_e_sum > 2.0
        && raw.solid_infill_overpack_e_pct > 5.0 + 1e-6
    {
        failures.push(format!(
            "NOZ-04: 盘 {plate_id}: 实切稳态实心填充/顶面过挤堆料占比 {:.1}% > 5.0% (P95 实挤体积比 {:.3}x > 1.06x), 多余熔料无处侧泄将向上鼓起刮粘热端喷嘴, 请收紧 filament_flow_ratio / top_solid_infill_flow_ratio",
            raw.solid_infill_overpack_e_pct, raw.solid_infill_flow_pack_p95
        ));
    }

    // Plate object count (shared by NOZ-05 per-object wipe normalization and 5015 blower tau_fan check)
    let mut gcode_oids: BTreeSet<&str> = BTreeSet::new();
    if !gcode_text.is_empty() {
        for ln in gcode_text.lines() {
            if let Some(rest) = ln.strip_prefix("; OBJECT_ID:") {
                let s = rest.trim();
                if !s.is_empty() && s != "-1" {
                    gcode_oids.insert(s);
                }
            }
        }
    }
    let plate_obj_count = obj_name_map
        .len()
        .max(gcode_oids.len())
        .max(inp.expected_plate_object_count);
    let n_objs_fan = plate_obj_count.max(1) as f64;

    // VLH-W-GC-01, SC-13, VLH-SMOOTH-03 (inner-wall shear/jump), and NOZ-05 (overnight cumulative exposure)
    let is_high_stick_or_cf_s2 = eff_plate_mat.to_ascii_uppercase().contains("CF")
        || eff_plate_mat.to_ascii_uppercase().contains("GF")
        || classify_material_metal_stickiness(eff_plate_mat) == MetalStickiness::High
        || sinfo.filament_types.iter().any(|ft| {
            let fu = ft.to_ascii_uppercase();
            fu.contains("CF")
                || fu.contains("GF")
                || classify_material_metal_stickiness(ft) == MetalStickiness::High
        });
    let mut noz05_adv_msg: Option<String> = None;
    if is_high_stick_or_cf_s2 && raw.total_extrusion_len_m > 0.05 {
        // VLH-W-GC-01: Real sliced LINE_WIDTH / LAYER_HEIGHT aspect guard (catches Arachne & narrow solid)
        let wh35_lim = 2.0_f64.max(0.003 * raw.total_extrusion_len_m);
        let lw126_lim = 0.03 * raw.total_extrusion_len_m;
        if raw.actual_wh_gt40_len_m > 0.05 + 1e-6
            || raw.actual_wh_gt35_len_m > wh35_lim + 1e-6
            || raw.actual_lw_over_126dn_len_m > lw126_lim + 1e-6
        {
            failures.push(format!(
                "VLH-W-GC-01: 盘 {plate_id}: 实切薄层超宽/Arachne膨胀超限 (W/H>4.0 长度 {:.2} m > 0.05 m, W/H>3.5 长度 {:.2} m > {wh35_lim:.2} m, LW>1.26*Dn 长度 {:.2} m > {lw126_lim:.2} m; max W/H={:.2}, max LW={:.3} mm), 请设 wall_distribution_count=1 与 detect_narrow_internal_solid_infill=0",
                raw.actual_wh_gt40_len_m,
                raw.actual_wh_gt35_len_m,
                raw.actual_lw_over_126dn_len_m,
                raw.actual_max_wh,
                raw.actual_max_lw_mm
            ));
        }

        // VLH-SMOOTH-03 upgrade: real inner-wall Couette shear rate P95 & adjacent layer speed jump
        let mut sm03_parts: Vec<String> = Vec::new();
        if raw.inner_wall_shear_p95_s_inv > 600.0 + 1e-6 {
            sm03_parts.push(format!(
                "IW γ̇_p95={:.1} s⁻¹ > 600 s⁻¹",
                raw.inner_wall_shear_p95_s_inv
            ));
        }
        if raw.max_iw_speed_jump_mm_s > 25.0 + 1e-6 {
            sm03_parts.push(format!(
                "max ΔV_iw={:.1} mm/s > 25 mm/s",
                raw.max_iw_speed_jump_mm_s
            ));
        }
        if !sm03_parts.is_empty() {
            failures.push(format!(
                "VLH-SMOOTH-03: 盘 {plate_id}: 实切内墙剪切率/速度突变超限 ({})",
                sm03_parts.join(", ")
            ));
        }

        // NOZ-05: Overnight / tall-part cumulative thermal & wipe exposure guard
        // Normalize wipe density by plate object count (matching overhang/fan checks below) so a
        // 20-bin Gridfinity plate is judged per object while a 1-object overnight shell/honeycomb
        // (e.g. 697 wipes/layer on 1 object) remains strictly blocked.
        let is_overnight =
            sinfo.prediction_s.is_some_and(|s| s >= 21_600) || raw.layer_count >= 500;
        if is_overnight {
            let mvs_n05 = mvs_ref_srf.unwrap_or(11.5);
            let q_iw_cap = 0.80 * mvs_n05;
            let q82_lim = 0.02 * raw.total_extrusion_len_m;
            let wipe_per_obj_p95 = raw.wipe_per_layer_p95 / n_objs_fan;
            let mut n05_parts: Vec<String> = Vec::new();
            if raw.inner_wall_q_p95_mm3_s > q_iw_cap + 0.05 {
                n05_parts.push(format!(
                    "IW_Q95={:.2} > {q_iw_cap:.2} mm³/s [0.80*MVS]",
                    raw.inner_wall_q_p95_mm3_s
                ));
            }
            if raw.q_gt_82pct_mvs_len_m > q82_lim + 1e-6 {
                n05_parts.push(format!(
                    "Q>0.82*MVS={:.2} > {q82_lim:.2} m",
                    raw.q_gt_82pct_mvs_len_m
                ));
            }
            if wipe_per_obj_p95 > 40.0 + 1e-6 && raw.wipe_block_count > 10_000 {
                if let Some(dec_id) = pol
                    .noz05_wipe_waiver_decision_id
                    .as_deref()
                    .filter(|d| !d.trim().is_empty())
                    && usize::try_from(plate_id)
                        .is_ok_and(|pid| pol.noz05_wipe_waived_plates.contains(&pid))
                {
                    noz05_adv_msg = Some(format!(
                        "NOZ-05-WAIVED (DECISION[{dec_id}]): 盘 {plate_id}: 经批准的有界观察豁免 (wipe_p95={:.1}/件·层, 总擦嘴 {}), S7 实打须重点观察喷嘴积料; IW_Q95 与 Q>0.82*MVS 仍受硬门禁约束",
                        wipe_per_obj_p95, raw.wipe_block_count
                    ));
                } else {
                    n05_parts.push(format!(
                        "wipe_p95={:.1}/件·层 ({:.1}/层 ÷ {} 件) > 40/件·层 且总擦嘴 {} > 10,000",
                        wipe_per_obj_p95,
                        raw.wipe_per_layer_p95,
                        n_objs_fan as usize,
                        raw.wipe_block_count
                    ));
                }
            } else if wipe_per_obj_p95 > 20.0 + 1e-6 && raw.wipe_block_count > 10_000 {
                // With reduce_crossing_wall=0 (restoring `; WIPE_START` vs Bambu's hidden wipe-drop bug),
                // 25% Gyroid thin-wall shells legitimately wipe ~20-35/layer while staying 22x below the
                // 697/layer buildup incident; record transparently as advisory for S7 physical tracking.
                noz05_adv_msg = Some(format!(
                    "NOZ-05-ADV: 盘 {plate_id}: 过夜长耗时已恢复完整擦拭 (wipe_p95={:.1}/件·层, 总擦嘴 {}), 建议 S7 实打重点观察喷嘴积料",
                    wipe_per_obj_p95, raw.wipe_block_count
                ));
            }
            if !n05_parts.is_empty() {
                failures.push(format!(
                    "NOZ-05: 盘 {plate_id}: 过夜长耗时累积暴露超限 ({}), 请降 wall_loops/inner_wall_speed 并关内墙斜接缝",
                    n05_parts.join(", ")
                ));
            }
        }
    }
    if pol.enforce_structural_slicing_strength
        && raw.inner_w_e_sum > 5.0
        && raw.mean_iw_weld > 0.0
        && raw.mean_iw_weld < 0.56 - 1e-6
    {
        failures.push(format!(
            "STR-08: 盘 {plate_id}: 实切内墙平焊颈接触比 η_weld={:.3} (均宽 {:.3} mm) < 下限 0.560, 走线与层间接触面过窄削弱非退火直出强度, 请将常规层 inner_wall_line_width 提升至 1.12–1.25×D_n (如 0.45–0.50 mm)",
            raw.mean_iw_weld, raw.mean_iw_w
        ));
    }

    let geom_rep: Option<GcodeGeometryReport> = if need_geom_early || raw.layer_count > 0 {
        let rep = pre_geom_rep.unwrap_or_else(|| {
            analyze_gcode_geometry(
                gcode_text,
                &geom_pol_early,
                plate_id,
                Some(pol.forbid_mid_air_extrusion),
                Some(pol.max_unhopped_outer_wall_crossings.is_some()),
            )
        });
        failures.extend(rep.failures.iter().cloned());
        Some(rep)
    } else {
        None
    };

    // SC-13: Inner-wall scarf ban & mesh-invariant straight-wall outer scarf step floor (requires geom_rep)
    // Bambu Studio inserts Z-moves at every STL polyline vertex along curved walls (making raw
    // len/n_steps track chord tessellation instead of seam_slope_steps). Check outer scarf step
    // length on collinear G1 straight-wall segments (>= 10 samples) while keeping inner-wall scarf
    // ban 100% unconditional across all geometries.
    if is_high_stick_or_cf_s2 && raw.total_extrusion_len_m > 0.05 {
        let iw_sc_pct = geom_rep
            .as_ref()
            .map_or(0.0, |g| g.inner_wall_scarf_active_pct);
        let ow_sc_straight_step = geom_rep
            .as_ref()
            .map_or(0.0, |g| g.outer_scarf_straight_median_step_mm);
        let ow_sc_straight_cnt = geom_rep
            .as_ref()
            .map_or(0, |g| g.outer_scarf_straight_step_count);
        let ow_sc_med_step = geom_rep
            .as_ref()
            .map_or(0.0, |g| g.outer_scarf_median_step_mm);
        let mut sc13_parts: Vec<String> = Vec::new();
        if raw.inner_wall_scarf_len_m > 0.50 + 1e-6 {
            sc13_parts.push(format!(
                "inner_wall_scarf_len={:.2} m > 0.50 m",
                raw.inner_wall_scarf_len_m
            ));
        }
        if iw_sc_pct > 2.0 + 1e-6 {
            sc13_parts.push(format!("inner_active={iw_sc_pct:.1}% > 2.0%"));
        }
        // Empirically calibrated against Bambu Studio 02.09.02.65: even compliant
        // seam_slope_steps=15 / min_length=20.0 mm emits 0.78-1.27 mm steps on straight walls
        // (e.g. butane-canister-mods P2 p50=0.786 mm, all_median=1.163 mm). Primary control of
        // requested gap/steps remains Stage-1 SC-11 (<=12%) & SC-12 (L/steps >= 0.95 mm, dz >= 7.5 um).
        if ow_sc_straight_cnt >= 100 && ow_sc_straight_step < 0.70 - 1e-6 {
            sc13_parts.push(format!(
                "outer_straight_median_step={ow_sc_straight_step:.3} mm < 0.70 mm (n={ow_sc_straight_cnt}, all_median={ow_sc_med_step:.3} mm)"
            ));
        }
        if !sc13_parts.is_empty() {
            failures.push(format!(
                "SC-13: 盘 {plate_id}: 高粘附/CF 实切斜接缝越界 ({})",
                sc13_parts.join(", ")
            ));
        }
    }

    // 5015 blower tau_fan = 2.0s dual criterion
    let mut avg_layer_t_s: Option<f64> = None;
    if let Some(ref gr) = geom_rep
        && !gr.layer_times_s.is_empty()
    {
        let cruise_ts: Vec<f64> = gr
            .layer_times_s
            .iter()
            .filter(|&(&lid, &t)| lid >= 2 && t > 0.0)
            .map(|(_, &t)| t)
            .collect();
        if !cruise_ts.is_empty() {
            avg_layer_t_s = Some(cruise_ts.iter().sum::<f64>() / (cruise_ts.len() as f64));
        }
    }
    if avg_layer_t_s.is_none()
        && let Some(pred_s) = sinfo.prediction_s
        && pred_s > 0
    {
        avg_layer_t_s = Some((pred_s as f64) / denom_layers);
    }

    let ov_per_obj_layer = ov_per_layer / n_objs_fan;
    let chg_per_obj_layer = chg_per_layer / n_objs_fan;
    if let Some(avg_lt) = avg_layer_t_s
        && avg_lt > 0.0
    {
        let ov_burst_cap = 25.0_f64.max(5.0 * pol.max_overhang_fan_per_layer);
        let ov_pulse_dt_s = if ov_per_layer > 1e-9 {
            Some(avg_lt / ov_per_layer)
        } else {
            None
        };
        let ov_tau_fail = ov_per_layer > 2.0 + 1e-9
            && ov_pulse_dt_s.is_some_and(|dt| dt < 2.0 * OVERHANG_FAN_TAU_S - 1e-6);
        let ov_burst_fail = ov_per_obj_layer > ov_burst_cap + 1e-9;
        if ov_tau_fail || ov_burst_fail {
            let mut reasons_ov = Vec::new();
            if ov_tau_fail && let Some(dt) = ov_pulse_dt_s {
                reasons_ov.push(format!(
                    "平均脉冲间隔 {dt:.2} s < 2*tau_fan ({} s)",
                    2.0 * OVERHANG_FAN_TAU_S
                ));
            }
            if ov_burst_fail {
                reasons_ov.push(format!(
                    "单件突发频次 {ov_per_obj_layer:.2}/件·层 > 上限 {ov_burst_cap}"
                ));
            }
            failures.push(format!(
                "盘 {plate_id}: 悬垂风扇高风速频次 {} 次 ({ov_per_layer:.2}/层, {} 件, 均层 {avg_lt:.1} s; {})",
                raw.overhang_fan_events,
                n_objs_fan as usize,
                reasons_ov.join(", ")
            ));
        }

        let chg_burst_cap = 50.0_f64.max(5.0 * pol.max_fan_changes_per_layer);
        let chg_dt_s = if chg_per_layer > 1e-9 {
            Some(avg_lt / chg_per_layer)
        } else {
            None
        };
        let chg_tau_fail =
            chg_per_layer > 4.0 + 1e-9 && chg_dt_s.is_some_and(|dt| dt < OVERHANG_FAN_TAU_S - 1e-6);
        let chg_burst_fail = chg_per_obj_layer > chg_burst_cap + 1e-9;
        if chg_tau_fail || chg_burst_fail {
            let mut reasons_chg = Vec::new();
            if chg_tau_fail && let Some(dt) = chg_dt_s {
                reasons_chg.push(format!(
                    "平均变风间隔 {dt:.2} s < tau_fan ({OVERHANG_FAN_TAU_S} s)"
                ));
            }
            if chg_burst_fail {
                reasons_chg.push(format!(
                    "单件突发变风 {chg_per_obj_layer:.2}/件·层 > 上限 {chg_burst_cap}"
                ));
            }
            failures.push(format!(
                "盘 {plate_id}: 冷却风扇大幅抖动 {} 次 ({chg_per_layer:.2}/层, {} 件, 均层 {avg_lt:.1} s; {})",
                raw.fan_speed_changes,
                n_objs_fan as usize,
                reasons_chg.join(", ")
            ));
        }
    } else {
        if ov_per_obj_layer > pol.max_overhang_fan_per_layer {
            failures.push(format!(
                "盘 {plate_id}: 悬垂风扇高风速频次 {} 次 ({ov_per_obj_layer:.2}/件·层) 超出上限 {:.2}/件·层",
                raw.overhang_fan_events, pol.max_overhang_fan_per_layer
            ));
        }
        if chg_per_obj_layer > pol.max_fan_changes_per_layer {
            failures.push(format!(
                "盘 {plate_id}: 冷却风扇大幅抖动 {} 次 ({chg_per_obj_layer:.2}/件·层) 超出上限 {:.2}/件·层",
                raw.fan_speed_changes, pol.max_fan_changes_per_layer
            ));
        }
    }
    if pol.enforce_overhang_cooling_coupling && raw.max_fan_changes_single_layer > 80 {
        failures.push(format!(
            "盘 {plate_id}: OHC-GC-01 冷却风扇单层突发狂抖 {} 次 > 上限 80 次/层 (局部过密悬垂触发高频 PWM 振荡, 建议检查悬垂风扇阈值或合并过碎冷却过渡)",
            raw.max_fan_changes_single_layer
        ));
    }

    // Stage-2 ILA-02
    let mut inner_wall_dt_core_c = 0.0_f64;
    let mut ila_as_printed_ratio: Option<f64> = None;
    let ila_spec_gc = get_interlayer_adhesion_spec(eff_plate_mat)
        .unwrap_or_else(|_| get_interlayer_adhesion_spec("bambu_petg_cf").unwrap());
    let eff_noz_t_gc = inp
        .nozzle_temp_c
        .filter(|&v| v > 0.0)
        .unwrap_or(ila_spec_gc.t_rec_c);
    let eff_bed_t_gc = inp.bed_temp_c.filter(|&v| v > 0.0).unwrap_or(70.0);
    if raw.inner_wall_q_p95_mm3_s > 0.0
        && let Ok(dt) = calc_graetz_core_temp_drop_c(
            raw.inner_wall_q_p95_mm3_s,
            ila_spec_gc.alpha_th_mm2_s,
            GRAETZ_DEFAULT_MELT_ZONE_HF_MM,
            eff_noz_t_gc,
            GRAETZ_INLET_TEMP_C,
        )
    {
        inner_wall_dt_core_c = dt;
    }
    if pol.enforce_interlayer_adhesion_window {
        if raw.fake_end_macro_detected {
            failures.push(format!(
                "盘 {plate_id}: ILA-02 检出伪造 '; MACHINE_END_GCODE' 结束宏后仍存在 E>0 挤出 (疑似规避主体段侧吹辅扇审计, ILA/DLM-RT-03b)"
            ));
        }
        if raw.aux_fan_body_max_pct > ila_spec_gc.aux_fan_max_pct + 1e-6 {
            let chan = if raw.left_aux_fan_body_max_pct > ila_spec_gc.aux_fan_max_pct + 1e-6 {
                if raw.airduct_mode_seen.as_deref() == Some("chamber_retention") {
                    "左辅助风扇 M106 P10"
                } else {
                    "侧吹辅扇 M106 P2/P10"
                }
            } else {
                "侧吹辅扇 M106 P2"
            };
            failures.push(format!(
                "盘 {plate_id}: ILA-02 实切主体段检出{chan}峰值 {:.1}% (events={}) > {} 上限 {}% (热冲击剥离风险)",
                raw.aux_fan_body_max_pct,
                raw.aux_fan_body_events,
                ila_spec_gc.material_key,
                ila_spec_gc.aux_fan_max_pct
            ));
        }
        // AIRDUCT-GC-01 & AIRDUCT-GC-02: Real G-code M145 airduct mode & M142 chamber heat-dump verification
        let mat_fam_gc = crate::physics::airflow::classify_airflow_polymer_family(eff_plate_mat);
        if let Some(ref mode_seen) = raw.airduct_mode_seen {
            if matches!(mat_fam_gc, "PLA" | "PLA-CF" | "PVA")
                && (mode_seen == "chamber_retention" || mode_seen == "mixed")
            {
                failures.push(format!(
                    "盘 {plate_id}: AIRDUCT-GC-01 实切 G-code 为低温料 {} 下发 M145 P1 (腔温保持模式, mode={mode_seen}), 无法外吸冷风易致热蠕变堵头 (须全程保持 M145 P0 冷却模式)",
                    eff_plate_mat
                ));
            } else if !crate::physics::airflow::is_low_tg_cooling_material(mat_fam_gc)
                && (mode_seen == "cooling" || mode_seen == "mixed")
            {
                failures.push(format!(
                    "盘 {plate_id}: AIRDUCT-GC-01 实切 G-code 为中高温料 {} 下发 M145 P0 (外吸冷风冷却模式, mode={mode_seen}), 易致热冲击翘曲分层 (须全程保持 M145 P1 腔温保持模式)",
                    eff_plate_mat
                ));
            }
        }
        if crate::physics::airflow::is_high_temp_chamber_material(mat_fam_gc)
            && raw.m142_commands.iter().any(|c| {
                c.split_ascii_whitespace()
                    .skip(1)
                    .any(|tok| tok == "P6" || tok == "P1")
            })
        {
            failures.push(format!(
                "盘 {plate_id}: AIRDUCT-GC-02 实切 G-code 为高温闷仓工程料 {} 检出低温外排控风指令 ({}), 打印中强抽外排将破坏保温诱发翘曲层裂 (请将 chamber_temperatures 设 >= 40°C)",
                eff_plate_mat,
                raw.m142_commands.join(" | ")
            ));
        }
        if raw.normal_layer_fan_p90_pct > ila_spec_gc.u_fan_max_cap + 1.0 {
            failures.push(format!(
                "盘 {plate_id}: ILA-02 实切常规墙风速 P90={:.1}% > {} 焊合风速上限 {}%",
                raw.normal_layer_fan_p90_pct, ila_spec_gc.material_key, ila_spec_gc.u_fan_max_cap
            ));
        }
        let mut eff_dt_cap_gc = ila_spec_gc.max_core_temp_drop_c;
        if let Some(pol_cap) = pol.max_inner_wall_core_temp_drop_c {
            eff_dt_cap_gc = eff_dt_cap_gc.min(pol_cap);
        }
        if raw.inner_wall_q_p95_mm3_s > 0.0 && inner_wall_dt_core_c > eff_dt_cap_gc + 1e-6 {
            failures.push(format!(
                "盘 {plate_id}: ILA-02 实切内墙 P95 体积流量 Q={:.2} mm³/s 致熔芯温降 ΔT_core={inner_wall_dt_core_c:.2}°C > 上限 {eff_dt_cap_gc:.1}°C ({})",
                raw.inner_wall_q_p95_mm3_s, ila_spec_gc.material_key
            ));
        }
        if raw.layer_count > 0 && raw.total_e > 1e-6 {
            let eff_lt_gc = avg_layer_t_s.filter(|&v| v > 0.0).unwrap_or(25.0);
            let eff_fan_obs = if raw.normal_layer_fan_p50_pct > 0.0 {
                raw.normal_layer_fan_p50_pct
            } else {
                ila_spec_gc.u_fan_recommended
            };
            let eff_fan_min_gc = eff_fan_obs.min(ila_spec_gc.u_fan_max_cap);
            let eff_fan_max_gc =
                eff_fan_min_gc.max(raw.normal_layer_fan_p90_pct.max(eff_fan_obs).min(100.0));
            let eff_q_gc = if raw.inner_wall_q_p95_mm3_s > 0.0 {
                raw.inner_wall_q_p95_mm3_s
            } else {
                4.05
            };
            let mut win_p = InterlayerAdhesionWindowParams::default_for(&ila_spec_gc.material_key);
            win_p.nozzle_temp_c = Some(eff_noz_t_gc);
            win_p.bed_temp_c = Some(eff_bed_t_gc);
            win_p.layer_time_s = eff_lt_gc;
            win_p.fan_min_pct = Some(eff_fan_min_gc);
            win_p.fan_max_pct = Some(eff_fan_max_gc);
            win_p.aux_fan_pct = raw.aux_fan_body_max_pct;
            win_p.volumetric_flow_mm3_s = eff_q_gc;
            win_p.inner_wall_volumetric_flow_mm3_s = Some(eff_q_gc);
            win_p.anneal_credit = 1.0;
            if let Ok(win_gc) = solve_interlayer_adhesion_window(&win_p) {
                ila_as_printed_ratio = Some(win_gc.eta_ila_as_printed);
                if let Some(min_ila) = pol.min_ila_as_printed_ratio
                    && win_gc.eta_ila_as_printed < min_ila - 1e-6
                {
                    failures.push(format!(
                        "盘 {plate_id}: ILA-02 实切出仓态层间焊合比 η_ILA={:.3} < 下限 {min_ila:.2} (anneal_credit=1.0 硬锁死, 严禁退火赊账)",
                        win_gc.eta_ila_as_printed
                    ));
                }
            }
        }
    }

    // Pillar D Stage-2 concave hole chord pulling
    let concave_hole_count = geom_rep.as_ref().map(|g| g.concave_hole_count).unwrap_or(0);
    let mut min_chord_sf: Option<f64> = None;
    let mut worst_chord_desc = String::new();
    if let Some(ref gr) = geom_rep
        && !gr.concave_holes.is_empty()
        && (pol.enforce_anti_chord_pulling || pol.min_chord_pulling_sf.is_some())
    {
        let target_sf_val = pol.min_chord_pulling_sf.unwrap_or(1.20);
        let noz_d_cp = if inp.nozzle_diameter_mm > 0.0 {
            inp.nozzle_diameter_mm
        } else {
            0.40
        };
        for &(h_layer, h_z, h_lh, ref h_oid, _cx, _cy, h_req, h_spd, h_dr_act, _h_is_ov) in
            &gr.concave_holes
        {
            let eff_lh = if h_lh >= 0.06 { h_lh } else { 0.20 };
            let mut eff_w = if h_layer == 1 {
                inp.initial_layer_line_width_mm
            } else {
                inp.outer_wall_line_width_mm
            };
            if eff_w <= eff_lh + 0.02 {
                eff_w = eff_w.max(eff_lh + 0.15);
            }
            let eff_spd = h_spd.max(5.0);
            let efc_eff = if h_layer == 2 {
                inp.elefant_foot_compensation_mm.max(0.0)
            } else {
                0.0
            };
            let ov_deg_eff = if h_layer == 1 {
                0.0
            } else if h_layer == 2 {
                let l1_l2_shift = (0.5
                    * (inp.initial_layer_line_width_mm - inp.outer_wall_line_width_mm))
                    .max(0.0);
                let rem_dr = (h_dr_act - efc_eff - l1_l2_shift).max(0.0);
                if rem_dr > 0.02 {
                    rem_dr.atan2(eff_lh).to_degrees()
                } else {
                    0.0
                }
            } else if h_dr_act > 0.02 {
                h_dr_act.atan2(eff_lh).to_degrees()
            } else {
                0.0
            }
            .clamp(0.0, 85.0);

            if let Ok(cp_rep) = solve_concave_chord_pulling_margin(
                eff_plate_mat,
                &inp.bed_type,
                h_layer,
                h_req,
                eff_spd,
                Some(eff_w),
                eff_lh,
                inp.nozzle_temp_c,
                inp.bed_temp_c,
                inp.initial_layer_flow_ratio,
                ov_deg_eff,
                efc_eff,
                &inp.wall_sequence,
                inp.precise_outer_wall,
                noz_d_cp,
                target_sf_val,
            ) && min_chord_sf.is_none_or(|cur| cp_rep.safety_factor < cur)
            {
                min_chord_sf = Some(cp_rep.safety_factor);
                let oname_h = obj_name_map
                    .get(h_oid)
                    .map(String::as_str)
                    .unwrap_or(h_oid.as_str());
                worst_chord_desc = format!(
                    "L{h_layer}(Z={h_z:.2}mm, obj={oname_h}, R={h_req:.2}mm, v={eff_spd:.1}mm/s, ov={ov_deg_eff:.1}°, efc={efc_eff:.2}mm, mat={eff_plate_mat}, safe_v<={:.1}mm/s)",
                    cp_rep.safe_max_speed_mm_s
                );
            }
        }
        if let (Some(min_req), Some(min_obs)) = (pol.min_chord_pulling_sf, min_chord_sf)
            && min_obs < min_req - 1e-6
        {
            failures.push(format!(
                "盘 {plate_id}: CHD-04/05 实切内凹圆孔最小防抽弦安全系数 SF_chord={min_obs:.3} < 门限 {min_req:.2} | 最差孔 {worst_chord_desc}"
            ));
        }
    }

    // Panoramic Stage-2 gates: PA-01 + HULL-01 (run concurrently across cores on full G-code text)
    let mut hull_line_max_jump_ratio = 1.0_f64;
    let mut panoramic_advisories = Vec::new();
    if let Some(msg) = noz05_adv_msg {
        panoramic_advisories.push(msg);
    }
    if pol.enforce_panoramic_gates && !gcode_text.is_empty() {
        let ((_pa_ok, _pa_vals, pa_fails), hull_rep) = rayon::join(
            || {
                audit_gcode_pressure_advance_window(
                    gcode_text,
                    eff_plate_mat,
                    inp.require_explicit_m900,
                )
            },
            || analyze_benchy_hull_line_gcode_default(gcode_text),
        );
        for paf in pa_fails {
            failures.push(format!("盘 {plate_id}: {paf}"));
        }
        hull_line_max_jump_ratio = hull_rep.max_adjacent_time_jump_ratio;
        for hw in hull_rep.warnings {
            panoramic_advisories.push(format!("盘 {plate_id}: {hw}"));
        }
    }

    // PF-20261229-114521CF Stage-2 gates: AST-10, AST-11, BRG-DWELL-02, VLH-CHURN-01, SC-14
    let is_high_sticky_plate = !eff_upper_early.contains("TPU")
        && classify_material_metal_stickiness(eff_plate_mat) == MetalStickiness::High;
    if is_high_sticky_plate && !gcode_text.is_empty() {
        let n_obj_ast = inp.expected_plate_object_count.max(1) as f64;
        let unwiped_per_obj = (raw.unwiped_retraction_count as f64) / n_obj_ast;
        if unwiped_per_obj > 300.0 && raw.unwiped_retraction_pct > 25.0 + 1e-6 {
            failures.push(format!(
                "盘 {plate_id}: AST-10 未擦拭微岛回抽爆炸 ({}/{} 次未擦拭 = {:.1}%, 折合 {:.0}/件 > 300 且占比 > 25%, 极易在窄筋内腔拉出蛛网粗丝与瘤粒)",
                raw.unwiped_retraction_count,
                raw.total_retraction_count,
                raw.unwiped_retraction_pct,
                unwiped_per_obj
            ));
        }
        if raw.max_chained_detour_mm > 80.0 + 1e-6 && raw.chained_detour_gt_80mm_count > 50 {
            failures.push(format!(
                "盘 {plate_id}: AST-11 串联折线超长绕行空移 max={:.1} mm > 80 mm 且 >80 mm 多跳绕行(比>1.35x) {} 次 (>50, 易持续流涎拖丝与滴胶)",
                raw.max_chained_detour_mm, raw.chained_detour_gt_80mm_count
            ));
        }
        let dwell_lim_s = if is_cf_or_gf_early { 240.0 } else { 180.0 };
        if raw.max_single_layer_crawl_dwell_s > dwell_lim_s + 1e-6 {
            failures.push(format!(
                "盘 {plate_id}: BRG-DWELL-02 L{}@Z={:.2} mm 单层低速 (<=15 mm/s) 慢烤挤出耗时 {:.1} s > {:.1} s ({eff_plate_mat} 上限, 易焦黑滴胶与软化刮擦)",
                raw.worst_crawl_dwell_layer,
                raw.worst_crawl_dwell_z_mm,
                raw.max_single_layer_crawl_dwell_s,
                dwell_lim_s
            ));
        }
    }
    if raw.vlh_churn_switches >= 6 && raw.vlh_churn_reversals >= 2 {
        failures.push(format!(
            "盘 {plate_id}: VLH-CHURN-01 Z=[{:.2}..{:.2}] mm (<=5 mm 短窗内) 检出 {} 次实切层高往返震荡 (方向翻转 {} 次, 易致熔腔压力失稳)",
            raw.vlh_churn_window_z_start,
            raw.vlh_churn_window_z_end,
            raw.vlh_churn_switches,
            raw.vlh_churn_reversals
        ));
    }
    let scarf_mid_shock_count = geom_rep
        .as_ref()
        .map(|g| g.scarf_mid_shock_count)
        .unwrap_or(0);
    let scarf_mid_severe_shock_count = geom_rep
        .as_ref()
        .map(|g| g.scarf_mid_severe_shock_count)
        .unwrap_or(0);
    if pol.enforce_scarf_seam_quality && scarf_mid_shock_count >= 3 {
        let sample_s = geom_rep
            .as_ref()
            .and_then(|g| g.scarf_mid_shock_samples.first())
            .map(|s| {
                format!(
                    "L{}@Z={:.2}(v={:.1}..{:.1},fan={:.0}%..{:.0}%)",
                    s.0, s.1, s.2, s.3, s.4, s.5
                )
            })
            .unwrap_or_default();
        let seam_v = geom_rep
            .as_ref()
            .map(|g| g.seam_violation_count)
            .unwrap_or(0);
        if seam_v > 0 || scarf_mid_severe_shock_count >= 3 {
            failures.push(format!(
                "盘 {plate_id}: SC-14 检出 {scarf_mid_shock_count} 层斜接缝段内严重速度突跳或禁缝区风扇阶跃 (seam_violations={seam_v}, severe={scarf_mid_severe_shock_count}, 首处 {sample_s}, 易在挂孔/凹标处拉出撕裂刮痕)"
            ));
        } else {
            // When seam_violations == 0 and the mid-scarf delta arises from OHC-01 overhang
            // fan burst (80-90% vs 15-25%) / mild bevel slowdown, record transparently as
            // advisory rather than creating a contradictory hard conflict with OHC-01.
            panoramic_advisories.push(format!(
                "SC-14-ADV: 盘 {plate_id}: 检出 {scarf_mid_shock_count} 层斜接缝跨悬垂倒角伴随 OHC-01 冷却风扇阶跃或轻度降速 (seam_violations=0, 首处 {sample_s}, 建议 S7 实打重点观察接缝光洁度)"
            ));
        }
    }

    if let Some(ref g) = geom_rep
        && g.slope_prefix_solid_scrapes > 2
    {
        panoramic_advisories.push(format!(
            "NOZ-03-SLOPE: 盘 {plate_id}: 检出 {} 次 3° Slope Lift 低空前缀 (< {:.2} mm) 掠过同层/前层壁或填充 (累计 {:.1} mm; 受 AST-03/08 强锁 Slope Lift 与 Bambu 3° 固定坡角限制, 已记录待实打跟踪)",
            g.slope_prefix_solid_scrapes,
            pol.z_hop_safe_mm,
            g.slope_prefix_solid_scrape_length_mm
        ));
    }
    let passed = failures.is_empty();
    let (
        seam_point_count,
        seam_violation_count,
        min_layer_time_s,
        short_layer_count,
        mid_air_segment_count,
        mid_air_extrusion_mm,
        unhopped_outer_wall_crossings,
        unhopped_solid_surface_scrapes,
        unhopped_solid_scrape_length_mm,
        slope_prefix_solid_scrapes,
        slope_prefix_solid_scrape_length_mm,
        qualifying_outer_wall_loops,
        scarf_active_outer_loop_pct,
        wipe_active_outer_loop_pct,
        corner_tucked_outer_loops,
        scarf_required_outer_loops,
        scarf_required_active_pct,
        inner_wall_scarf_active_pct,
        outer_scarf_median_step_mm,
        outer_scarf_straight_median_step_mm,
        outer_scarf_straight_step_count,
        entire_loop_misuse_count,
        scarf_slope_large_loop_count,
        scarf_actual_length_p10_mm,
        scarf_actual_length_median_mm,
        scarf_slope_angle_median_deg,
        scarf_slope_angle_p90_deg,
    ) = if let Some(ref g) = geom_rep {
        (
            g.seam_point_count,
            g.seam_violations.len(),
            g.min_layer_time_s,
            g.short_layer_count,
            g.mid_air_segment_count,
            g.mid_air_extrusion_mm,
            g.unhopped_outer_wall_crossings,
            g.unhopped_solid_surface_scrapes,
            g.unhopped_solid_scrape_length_mm,
            g.slope_prefix_solid_scrapes,
            g.slope_prefix_solid_scrape_length_mm,
            g.qualifying_outer_wall_loops,
            g.scarf_active_outer_loop_pct,
            g.wipe_active_outer_loop_pct,
            g.corner_tucked_outer_loops,
            g.scarf_required_outer_loops,
            g.scarf_required_active_pct,
            g.inner_wall_scarf_active_pct,
            g.outer_scarf_median_step_mm,
            g.outer_scarf_straight_median_step_mm,
            g.outer_scarf_straight_step_count,
            if inp.entire_loop_enabled {
                g.entire_loop_misuse_count
            } else {
                0
            },
            g.scarf_slope_large_loop_count,
            g.scarf_actual_length_p10_mm,
            g.scarf_actual_length_median_mm,
            g.scarf_slope_angle_median_deg,
            g.scarf_slope_angle_p90_deg,
        )
    } else {
        (
            0, 0, None, 0, 0, 0.0, 0, 0, 0.0, 0, 0.0, 0, 0.0, 0.0, 0, 0, 100.0, 0.0, 0.0, 0.0, 0,
            0, 0, 0.0, 0.0, 0.0, 0.0,
        )
    };

    PlateGcodeMetrics {
        plate_id,
        plate_title: inp.plate_title.clone(),
        slice_returncode: inp.slice_returncode,
        layer_count: raw.layer_count,
        weight_g: sinfo.weight_g,
        prediction_s: sinfo.prediction_s,
        filament_types_used: sinfo.filament_types.clone(),
        filament_ids_used: sinfo.filament_ids.clone(),
        filament_used_g: sinfo.filament_used_g.clone(),
        declared_volumetric_limit_mm3s: inp.declared_volumetric_limit_mm3s,
        effective_volumetric_limit_mm3s: inp.effective_volumetric_limit_mm3s,
        total_extrusion_mm: raw.total_e,
        feature_extrusion_mm: raw.feat_e,
        gap_infill_pct: gap_pct,
        brim_extrusion_mm: brim_e,
        support_extrusion_mm: support_e,
        support_used_meta: sinfo.support_used,
        outside_bed_meta: sinfo.outside,
        peak_volumetric_flow_mm3s: raw.peak_q,
        p99_volumetric_flow_mm3s: raw.p99_q,
        peak_flow_feature: raw.peak_feat,
        peak_flow_feedrate_mm_min: raw.peak_feed,
        overhang_fan_events: raw.overhang_fan_events,
        overhang_fan_per_layer: ov_per_layer,
        fan_speed_changes: raw.fan_speed_changes,
        fan_changes_per_layer: chg_per_layer,
        max_fan_changes_single_layer: raw.max_fan_changes_single_layer,
        observed_layer_heights: obs_lhs_sorted,
        has_variable_layer_height: has_vlh,
        vlh_max_adjacent_step_ratio: round_n(vlh_max_adjacent_step_ratio, 4),
        vlh_max_adjacent_delta_mm: round_n(vlh_max_adjacent_delta_mm, 4),
        vlh_cliff_count,
        gcode_observed_object_count: gcode_observed_object_ids.len(),
        expected_plate_object_count: inp.expected_plate_object_count,
        outer_wall_spiral_overshoot_count,
        outer_wall_spiral_max_overshoot_mm: round_n(outer_wall_spiral_max_overshoot_mm, 3),
        pause_count,
        slicer_warnings: inp.slicer_warnings.clone(),
        failures,
        passed,
        thin_layer_bridge_count: raw.thin_bridge_cnt,
        thin_layer_bridge_e_mm: raw.thin_bridge_e,
        thin_layer_bridge_hotspots: thin_bridge_hotspots,
        outer_wall_q_p25_mm3s: raw.ow_q_p25,
        outer_wall_q_p90_mm3s: raw.ow_q_p90,
        outer_wall_q_ratio: raw.ow_q_ratio,
        mean_inner_wall_width_mm: raw.mean_iw_w,
        mean_inner_wall_weld_ratio: raw.mean_iw_weld,
        solid_infill_flow_pack_p95: raw.solid_infill_flow_pack_p95,
        solid_infill_overpack_e_pct: raw.solid_infill_overpack_e_pct,
        mean_solid_infill_weld_ratio: raw.mean_solid_infill_weld_ratio,
        thin_layer_p95_aspect_w_h: raw.thin_p95_aspect,
        thin_layer_overwide_e_pct: raw.thin_overwide_pct,
        seam_point_count,
        seam_violation_count,
        min_layer_time_s,
        short_layer_count,
        mid_air_segment_count,
        mid_air_extrusion_mm,
        unhopped_outer_wall_crossings,
        unhopped_solid_surface_scrapes,
        unhopped_solid_scrape_length_mm,
        slope_prefix_solid_scrapes,
        slope_prefix_solid_scrape_length_mm,
        qualifying_outer_wall_loops,
        scarf_active_outer_loop_pct,
        wipe_active_outer_loop_pct,
        corner_tucked_outer_loops,
        scarf_required_outer_loops,
        scarf_required_active_pct,
        inner_wall_scarf_active_pct,
        outer_scarf_median_step_mm,
        outer_scarf_straight_median_step_mm,
        outer_scarf_straight_step_count,
        entire_loop_misuse_count,
        scarf_slope_large_loop_count,
        scarf_actual_length_p10_mm,
        scarf_actual_length_median_mm,
        scarf_slope_angle_median_deg,
        scarf_slope_angle_p90_deg,
        filament_change_count: raw.filament_change_count,
        slicer_version: sinfo.slicer_version.clone(),
        geometry_audit: geom_rep,
        bridge_events: raw.bridge_events,
        long_travel_count: raw.long_travel_count,
        long_travel_retraction_coverage_pct: round_n(raw.long_travel_retraction_coverage_pct, 4),
        travel_speed_p50_mm_s: round_n(raw.travel_speed_p50_mm_s, 3),
        top_surface_q_p95_mm3s: round_n(raw.top_surface_q_p95, 4),
        top_surface_shatter_object_id: raw.top_surface_shatter_object_id,
        top_surface_shatter_layer: raw.top_surface_shatter_layer,
        top_surface_shatter_z_mm: round_n(raw.top_surface_shatter_z_mm, 3),
        top_surface_shatter_segs: raw.top_surface_shatter_segs,
        top_surface_shatter_reversals: raw.top_surface_shatter_reversals,
        top_surface_shatter_reversal_pct: round_n(raw.top_surface_shatter_reversal_pct, 2),
        bottom_surface_q_p95_mm3s: round_n(raw.bottom_surface_q_p95, 4),
        internal_solid_q_p95_mm3s: round_n(raw.internal_solid_q_p95, 4),
        concave_hole_count,
        min_chord_pulling_sf: min_chord_sf.map(|v| round_n(v, 4)),
        aux_fan_body_max_pct: round_n(raw.aux_fan_body_max_pct, 2),
        aux_fan_body_events: raw.aux_fan_body_events,
        airduct_mode_seen: raw.airduct_mode_seen,
        right_filter_fan_body_max_pct: round_n(raw.right_filter_fan_body_max_pct, 2),
        left_aux_fan_body_max_pct: round_n(raw.left_aux_fan_body_max_pct, 2),
        left_aux_fan_body_events: raw.left_aux_fan_body_events,
        exhaust_fan_body_max_pct: round_n(raw.exhaust_fan_body_max_pct, 2),
        m142_commands: raw.m142_commands,
        fake_end_macro_detected: raw.fake_end_macro_detected,
        normal_layer_fan_p50_pct: round_n(raw.normal_layer_fan_p50_pct, 2),
        normal_layer_fan_p90_pct: round_n(raw.normal_layer_fan_p90_pct, 2),
        inner_wall_q_p95_mm3_s: round_n(raw.inner_wall_q_p95_mm3_s, 4),
        inner_wall_dt_core_c: round_n(inner_wall_dt_core_c, 3),
        ila_as_printed_ratio: ila_as_printed_ratio.map(|v| round_n(v, 4)),
        hull_line_max_jump_ratio: round_n(hull_line_max_jump_ratio, 3),
        panoramic_advisories,
        total_extrusion_len_m: raw.total_extrusion_len_m,
        actual_wh_gt35_len_m: raw.actual_wh_gt35_len_m,
        actual_wh_gt40_len_m: raw.actual_wh_gt40_len_m,
        actual_lw_over_126dn_len_m: raw.actual_lw_over_126dn_len_m,
        actual_max_wh: raw.actual_max_wh,
        actual_max_lw_mm: raw.actual_max_lw_mm,
        inner_wall_scarf_len_m: raw.inner_wall_scarf_len_m,
        wipe_block_count: raw.wipe_block_count,
        wipe_per_layer_p95: raw.wipe_per_layer_p95,
        q_gt_82pct_mvs_len_m: raw.q_gt_82pct_mvs_len_m,
        q_gt_95_len_m: raw.q_gt_95_len_m,
        max_inner_wall_speed_mm_s: raw.max_inner_wall_speed_mm_s,
        inner_wall_shear_p95_s_inv: raw.inner_wall_shear_p95_s_inv,
        max_inner_wall_shear_s_inv: raw.max_inner_wall_shear_s_inv,
        max_iw_speed_jump_mm_s: raw.max_iw_speed_jump_mm_s,
        total_retraction_count: raw.total_retraction_count,
        unwiped_retraction_count: raw.unwiped_retraction_count,
        unwiped_retraction_pct: raw.unwiped_retraction_pct,
        max_chained_travel_mm: raw.max_chained_travel_mm,
        chained_travel_gt_40mm_count: raw.chained_travel_gt_40mm_count,
        max_single_layer_crawl_dwell_s: raw.max_single_layer_crawl_dwell_s,
        worst_crawl_dwell_layer: raw.worst_crawl_dwell_layer,
        worst_crawl_dwell_z_mm: raw.worst_crawl_dwell_z_mm,
        vlh_churn_switches: raw.vlh_churn_switches,
        vlh_churn_reversals: raw.vlh_churn_reversals,
        scarf_mid_shock_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vlh_smooth_03_ignores_bridge_overrides_and_interleaved_multi_object_z_deltas() {
        let pol = BambuAuditPolicy {
            enforce_vlh_curve_smoothing: true,
            ..BambuAuditPolicy::default()
        };

        // Real Bambu Studio pattern: mid-layer `; FEATURE: Bridge` overrides `; LAYER_HEIGHT: 0.398`,
        // and multi-object plates interleave delta-Z `; LAYER_HEIGHT: 0.04` / `0.06` at `; CHANGE_LAYER`
        // without necessarily re-emitting `; LAYER_HEIGHT:` per object. Per-object outer-wall `dz`
        // recovers each object's true physical layer sequence (106: 2.72->2.92->3.16 = 0.20->0.24;
        // 107: 2.82->2.96->3.10 = 0.14->0.14) cleanly.
        let smooth_multi_obj = "\
; CHANGE_LAYER\n; Z_HEIGHT: 2.72\n; LAYER_HEIGHT: 0.20\n\
; start printing object, unique label id: 106\n; FEATURE: Outer wall\nG1 X10 Y10 E0.5 F1800\n\
; stop printing object, unique label id: 106\n\
; CHANGE_LAYER\n; Z_HEIGHT: 2.82\n; LAYER_HEIGHT: 0.10\n\
; start printing object, unique label id: 107\n; FEATURE: Outer wall\nG1 X40 Y10 E0.9 F1800\n\
; stop printing object, unique label id: 107\n\
; CHANGE_LAYER\n; Z_HEIGHT: 2.92\n; LAYER_HEIGHT: 0.10\n\
; start printing object, unique label id: 106\n; FEATURE: Outer wall\nG1 X10 Y10 E1.2 F1800\n\
; FEATURE: Bridge\n; LAYER_HEIGHT: 0.397995\nG1 X20 Y10 E1.5 F900\n\
; stop printing object, unique label id: 106\n\
; CHANGE_LAYER\n; Z_HEIGHT: 2.96\n; LAYER_HEIGHT: 0.04\n\
; start printing object, unique label id: 107\n; FEATURE: Outer wall\nG1 X40 Y10 E1.8 F1800\n\
; stop printing object, unique label id: 107\n\
; CHANGE_LAYER\n; Z_HEIGHT: 3.10\n; LAYER_HEIGHT: 0.14\n\
; start printing object, unique label id: 107\n; FEATURE: Outer wall\nG1 X45 Y10 E2.1 F1800\n\
; stop printing object, unique label id: 107\n\
; CHANGE_LAYER\n; Z_HEIGHT: 3.16\n; LAYER_HEIGHT: 0.06\n\
; start printing object, unique label id: 106\n; FEATURE: Outer wall\nG1 X15 Y15 E2.5 F1800\n";
        let inp = AnalyzeGcodeInput::with_policy(1, &pol);
        let rep = analyze_gcode_text(smooth_multi_obj, &inp);
        assert_eq!(
            rep.vlh_cliff_count, 0,
            "smooth multi-object + bridge G-code must not trigger VLH-SMOOTH-03: {:?}",
            rep.failures
        );

        // Genuine per-object 0.20 -> 0.12 outer-wall cliff MUST still fail VLH-SMOOTH-03
        let cliff_gcode = "\
; CHANGE_LAYER\n; Z_HEIGHT: 1.80\n; LAYER_HEIGHT: 0.20\n\
; start printing object, unique label id: 106\n; FEATURE: Outer wall\nG1 X10 Y10 E0.3 F1800\n\
; stop printing object, unique label id: 106\n\
; CHANGE_LAYER\n; Z_HEIGHT: 2.00\n; LAYER_HEIGHT: 0.20\n\
; start printing object, unique label id: 106\n; FEATURE: Outer wall\nG1 X10 Y10 E0.5 F1800\n\
; stop printing object, unique label id: 106\n\
; CHANGE_LAYER\n; Z_HEIGHT: 2.12\n; LAYER_HEIGHT: 0.12\n\
; start printing object, unique label id: 106\n; FEATURE: Outer wall\nG1 X20 Y10 E0.8 F1800\n";
        let rep_bad = analyze_gcode_text(cliff_gcode, &inp);
        assert_eq!(rep_bad.vlh_cliff_count, 1);
        assert!(rep_bad.failures.iter().any(|f| f.contains("VLH-SMOOTH-03")));
    }

    #[test]
    fn noz03_noz04_and_str08_catch_scraping_overpack_and_starved_weld() {
        let pol = BambuAuditPolicy {
            enforce_anti_buildup_budget: true,
            enforce_structural_slicing_strength: true,
            max_unhopped_outer_wall_crossings: Some(0),
            z_hop_safe_mm: 0.15,
            ..BambuAuditPolicy::default()
        };

        // 1. NOZ-03: 6 unhopped flat travels strictly crossing same-layer Internal solid infill
        //    (no Slope Lift / Z-hop) -> MUST trigger NOZ-03!
        //    Also NOZ-04: over-extruded Internal solid infill (a_act/a_nom ≈ 1.18x > 1.06x) -> MUST trigger NOZ-04!
        //    Also STR-08: starved Inner wall (width=0.32mm @ H=0.20mm -> η_weld=0.433 < 0.560) -> MUST trigger STR-08!
        let mut g = String::from("M83\n");
        g.push_str("; CHANGE_LAYER\n; Z_HEIGHT: 0.20\n; LAYER_HEIGHT: 0.20\nG1 Z0.20 F3000\n; FEATURE: Inner wall\n; LINE_WIDTH: 0.32\nG1 X0 Y0 F6000\nG1 X40 Y0 E2.0 F3000\n");
        g.push_str("; CHANGE_LAYER\n; Z_HEIGHT: 0.40\n; LAYER_HEIGHT: 0.20\nG1 Z0.40 F3000\n");
        // Starved inner wall (>5mm E so STR-08 triggers)
        g.push_str("; FEATURE: Inner wall\n; LINE_WIDTH: 0.32\n");
        for k in 0..8 {
            let y = 50.0 + (k as f64) * 1.0;
            g.push_str(&format!(
                "G1 X0 Y{y:.1} Z0.80 F12000\nG1 Z0.40 F3000\nG1 X40 Y{y:.1} E1.0 F3000\n"
            ));
        }
        // Over-packed Internal solid infill (W=0.45, H=0.20 -> sp=0.4071, a_nom=0.0814 mm2;
        // for ds=30mm, nominal E = 30*0.0814/2.4053 = 1.015mm; emit E=1.25mm -> pack=1.23x!)
        g.push_str("; FEATURE: Internal solid infill\n; LINE_WIDTH: 0.45\n");
        for k in 0..6 {
            let x = 10.0 + (k as f64) * 4.0;
            g.push_str(&format!(
                "G1 X{x:.1} Y0 Z0.80 F12000\nG1 Z0.40 F3000\nG1 X{x:.1} Y30 E1.25 F3000\n"
            ));
        }
        // Now 6 unhopped FLAT travels (Z stays at 0.40!) slicing straight across all 6 vertical solid lines!
        for k in 0..6 {
            let y = 4.0 + (k as f64) * 4.0;
            g.push_str(&format!("G0 X0 Y{y:.1} F12000\nG0 X40 Y{y:.1} F12000\n"));
        }

        let inp = AnalyzeGcodeInput::with_policy(1, &pol);
        let rep = analyze_gcode_text(&g, &inp);
        let joined = rep.failures.join("\n");
        assert!(
            rep.unhopped_solid_surface_scrapes >= 6,
            "expected >=6 unhopped solid scrapes, got {}",
            rep.unhopped_solid_surface_scrapes
        );
        assert!(joined.contains("NOZ-03"), "missing NOZ-03 in:\n{joined}");
        assert!(joined.contains("NOZ-04"), "missing NOZ-04 in:\n{joined}");
        assert!(joined.contains("STR-08"), "missing STR-08 in:\n{joined}");

        // 2. Clean control: 0.50mm Inner wall (η_weld=0.656), 0.95x solid infill, hopped travels (Z=0.80) -> PASS!
        let mut g_ok = String::from("M83\n");
        g_ok.push_str("; CHANGE_LAYER\n; Z_HEIGHT: 0.20\n; LAYER_HEIGHT: 0.20\nG1 Z0.20 F3000\n; FEATURE: Inner wall\n; LINE_WIDTH: 0.50\nG1 X0 Y0 F6000\nG1 X40 Y0 E1.5 F3000\n");
        g_ok.push_str("; CHANGE_LAYER\n; Z_HEIGHT: 0.40\n; LAYER_HEIGHT: 0.20\nG1 Z0.40 F3000\n");
        g_ok.push_str("; FEATURE: Inner wall\n; LINE_WIDTH: 0.50\n");
        for k in 0..8 {
            let y = 50.0 + (k as f64) * 1.0;
            g_ok.push_str(&format!("G0 Z0.80 F12000\nG0 X0 Y{y:.1} F12000\nG1 Z0.40 F3000\nG1 X40 Y{y:.1} E1.45 F3000\n"));
        }
        g_ok.push_str("; FEATURE: Internal solid infill\n; LINE_WIDTH: 0.45\n");
        for k in 0..6 {
            let x = 10.0 + (k as f64) * 4.0;
            g_ok.push_str(&format!("G0 Z0.80 F12000\nG0 X{x:.1} Y0 F12000\nG1 Z0.40 F3000\nG1 X{x:.1} Y30 E0.96 F3000\n"));
        }
        // Hopped travels at Z=0.80 -> ZERO scrapes!
        for k in 0..6 {
            let y = 4.0 + (k as f64) * 4.0;
            g_ok.push_str(&format!(
                "G0 Z0.80 F12000\nG0 X0 Y{y:.1} F12000\nG0 X40 Y{y:.1} F12000\n"
            ));
        }
        let rep_ok = analyze_gcode_text(&g_ok, &inp);
        assert_eq!(rep_ok.unhopped_solid_surface_scrapes, 0);
        assert_eq!(rep_ok.solid_infill_overpack_e_pct, 0.0);
        assert!(rep_ok.mean_inner_wall_weld_ratio >= 0.65);
        assert!(
            !rep_ok
                .failures
                .iter()
                .any(|f| f.contains("NOZ-") || f.contains("STR-08")),
            "clean control must not trigger NOZ/STR-08: {:?}",
            rep_ok.failures
        );
    }

    #[test]
    fn srf_gc_01_catches_monotonic_zigzag_shatter_and_allows_smooth_concentric_arcs() {
        let pol = BambuAuditPolicy {
            enforce_surface_finish_quality: true,
            ..BambuAuditPolicy::default()
        };
        let inp = AnalyzeGcodeInput::with_policy(5, &pol);

        // 1. Shattered monotonic top surface (28 short 0.35mm back-and-forth reversals) -> FAIL SRF-GC-01
        let mut g_bad = String::from(
            "M83\n; CHANGE_LAYER\n; Z_HEIGHT: 0.20\n; LAYER_HEIGHT: 0.20\n; OBJECT_ID: 125\n; FEATURE: Outer wall\nG1 X0 Y0 F1800\nG1 X10 Y0 E0.4 F1800\n",
        );
        g_bad.push_str(
            "; CHANGE_LAYER\n; Z_HEIGHT: 12.50\n; LAYER_HEIGHT: 0.12\n; OBJECT_ID: 125\n; FEATURE: Top surface\n; LINE_WIDTH: 0.42\nG1 X10.000 Y10.000 F2000\n",
        );
        for k in 0..14 {
            let y0 = 10.0 + (k as f64) * 0.42;
            g_bad.push_str(&format!(
                "G1 X10.350 Y{y0:.3} E0.012\nG1 X10.000 Y{:.3} E0.012\n",
                y0 + 0.21
            ));
        }
        let rep_bad = analyze_gcode_text(&g_bad, &inp);
        assert!(
            rep_bad.top_surface_shatter_reversals >= 12,
            "expected >=12 reversals, got {}",
            rep_bad.top_surface_shatter_reversals
        );
        assert!(
            rep_bad.failures.iter().any(|f| f.contains("SRF-GC-01")),
            "expected SRF-GC-01 failure, got {:?}",
            rep_bad.failures
        );

        // 2. Smooth concentric top-surface loop (36 CCW chord segments) -> 0 reversals, PASS
        let mut g_ok = String::from(
            "M83\n; CHANGE_LAYER\n; Z_HEIGHT: 0.20\n; LAYER_HEIGHT: 0.20\n; OBJECT_ID: 125\n; FEATURE: Outer wall\nG1 X0 Y0 F1800\nG1 X10 Y0 E0.4 F1800\n",
        );
        g_ok.push_str(
            "; CHANGE_LAYER\n; Z_HEIGHT: 12.50\n; LAYER_HEIGHT: 0.12\n; OBJECT_ID: 125\n; FEATURE: Top surface\n; LINE_WIDTH: 0.45\nG1 X17.000 Y10.000 F2000\n",
        );
        for k in 1..=36 {
            let a = (k as f64) * std::f64::consts::TAU / 36.0;
            g_ok.push_str(&format!(
                "G1 X{:.3} Y{:.3} E0.025\n",
                10.0 + 7.0 * a.cos(),
                10.0 + 7.0 * a.sin()
            ));
        }
        let rep_ok = analyze_gcode_text(&g_ok, &inp);
        assert_eq!(rep_ok.top_surface_shatter_reversals, 0);
        assert!(
            !rep_ok.failures.iter().any(|f| f.contains("SRF-GC-01")),
            "smooth concentric circle must not trigger SRF-GC-01: {:?}",
            rep_ok.failures
        );
    }

    #[test]
    fn ohc_gc_01_catches_single_layer_fan_thrash_burst() {
        let pol = BambuAuditPolicy {
            enforce_overhang_cooling_coupling: true,
            ..BambuAuditPolicy::default()
        };
        let inp = AnalyzeGcodeInput::with_policy(5, &pol);

        let mut g = String::from(
            "M83\n; CHANGE_LAYER\n; Z_HEIGHT: 0.20\n; LAYER_HEIGHT: 0.20\n; FEATURE: Outer wall\nG1 X0 Y0 F1800\nG1 X10 Y0 E0.5 F1800\n",
        );
        g.push_str("; CHANGE_LAYER\n; Z_HEIGHT: 10.00\n; LAYER_HEIGHT: 0.20\n");
        for i in 0..90 {
            let pwm = if i % 2 == 0 { "229.5" } else { "38.25" };
            let x = (i as f64) * 0.5;
            g.push_str(&format!("M106 S{pwm}\nG1 X{x:.2} Y10 E0.05 F1800\n"));
        }
        let rep = analyze_gcode_text(&g, &inp);
        assert!(rep.max_fan_changes_single_layer > 80);
        assert!(
            rep.failures.iter().any(|f| f.contains("OHC-GC-01")),
            "expected OHC-GC-01 failure, got {:?}",
            rep.failures
        );
    }

    #[test]
    fn ohc_gc_01_ignores_zero_motion_m106_pairs() {
        let pol = BambuAuditPolicy {
            enforce_overhang_cooling_coupling: true,
            ..BambuAuditPolicy::default()
        };
        let inp = AnalyzeGcodeInput::with_policy(5, &pol);

        let mut g = String::from(
            "M83\n; CHANGE_LAYER\n; Z_HEIGHT: 0.20\n; LAYER_HEIGHT: 0.20\n; FEATURE: Outer wall\nG1 X0 Y0 F1800\nG1 X10 Y0 E0.5 F1800\n",
        );
        g.push_str("; CHANGE_LAYER\n; Z_HEIGHT: 10.00\n; LAYER_HEIGHT: 0.20\nM106 S229.5\n");
        for i in 0..120 {
            let x = (i as f64) * 0.5;
            g.push_str(&format!(
                "G1 X{x:.2} Y10 E0.05 F1800\nM106 S25.5\nM106 S229.5\n"
            ));
        }
        let rep = analyze_gcode_text(&g, &inp);
        assert_eq!(rep.max_fan_changes_single_layer, 0);
        assert!(
            !rep.failures.iter().any(|f| f.contains("OHC-GC-01")),
            "zero-motion M106 pairs must not trigger OHC-GC-01, got {:?}",
            rep.failures
        );
    }
}
