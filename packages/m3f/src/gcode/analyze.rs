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
    pub thin_layer_p95_aspect_w_h: f64,
    pub thin_layer_overwide_e_pct: f64,
    pub seam_point_count: usize,
    pub seam_violation_count: usize,
    pub min_layer_time_s: Option<f64>,
    pub short_layer_count: usize,
    pub mid_air_segment_count: usize,
    pub mid_air_extrusion_mm: f64,
    pub unhopped_outer_wall_crossings: usize,
    pub qualifying_outer_wall_loops: usize,
    pub scarf_active_outer_loop_pct: f64,
    pub wipe_active_outer_loop_pct: f64,
    pub corner_tucked_outer_loops: usize,
    pub scarf_required_outer_loops: usize,
    pub scarf_required_active_pct: f64,
    pub inner_wall_scarf_active_pct: f64,
    pub outer_scarf_median_step_mm: f64,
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
    pub bottom_surface_q_p95_mm3s: f64,
    pub internal_solid_q_p95_mm3s: f64,
    pub concave_hole_count: usize,
    pub min_chord_pulling_sf: Option<f64>,
    pub aux_fan_body_max_pct: f64,
    pub aux_fan_body_events: usize,
    pub fake_end_macro_detected: bool,
    pub normal_layer_fan_p50_pct: f64,
    pub normal_layer_fan_p90_pct: f64,
    pub inner_wall_q_p95_mm3_s: f64,
    pub inner_wall_dt_core_c: f64,
    pub ila_as_printed_ratio: Option<f64>,
    pub hull_line_max_jump_ratio: f64,
    pub panoramic_advisories: Vec<String>,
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
        z_hop_safe_mm: pol.z_hop_safe_mm,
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

    // VLH-SMOOTH-03: real G-code per-object consecutive outer-wall layer-height smoothness check.
    // Bambu Studio emits (a) mid-layer `; LAYER_HEIGHT: 0.398` inside `; FEATURE: Bridge`, and
    // (b) inter-object delta-Z `; LAYER_HEIGHT: 0.02` right after `; CHANGE_LAYER` on multi-object
    // plates before `; start printing object, unique label id: <id>` sets that object's true
    // `; LAYER_HEIGHT: <h>`. Tracking per-object `(z, lh)` at `; FEATURE: Outer wall` eliminates
    // both false positives while catching every genuine per-object layer-height cliff; minimal
    // synthetic G-code without `; FEATURE: Outer wall` falls back to `; CHANGE_LAYER` headers.
    let mut vlh_max_adjacent_step_ratio = 1.0_f64;
    let mut vlh_max_adjacent_delta_mm = 0.0_f64;
    let mut vlh_cliff_count = 0usize;
    let mut vlh_cliff_sample: Option<(f64, f64, f64)> = None;
    {
        let smooth_ratio_lim = pol.max_vlh_smooth_step_ratio.clamp(1.08, 2.0);
        let smooth_delta_lim = round_n(
            pol.max_vlh_smooth_step_delta_mm * (inp.nozzle_diameter_mm / 0.40),
            4,
        )
        .max(0.015);

        let mut per_obj_outer_zs: BTreeMap<String, BTreeMap<i64, f64>> = BTreeMap::new();
        let mut header_fallback_layers: BTreeMap<i64, (f64, f64)> = BTreeMap::new();
        let mut cur_z_v: Option<f64> = None;
        let mut cur_obj_id = String::from("__plate__");
        let mut in_layer_header = false;

        for line in gcode_text.lines() {
            let ls = line.trim();
            if ls == "; CHANGE_LAYER" {
                in_layer_header = true;
            } else if let Some(rest) = ls.strip_prefix("; Z_HEIGHT:") {
                cur_z_v = rest.trim().parse::<f64>().ok();
            } else if let Some(rest) = ls.strip_prefix("; start printing object, unique label id:")
            {
                let oid = rest.trim();
                if !oid.is_empty() {
                    cur_obj_id = oid.to_string();
                }
                in_layer_header = false;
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
            }
        }

        let max_valid_dz = (inp.nozzle_diameter_mm * 0.90).max(0.36);
        let mut eval_heights = |heights: &[(f64, f64)]| {
            let mut prev_h: Option<f64> = None;
            for &(z_v, lh_v) in heights {
                if let Some(ph) = prev_h {
                    let sr = ph.max(lh_v) / ph.min(lh_v).max(1e-9);
                    let sd = (ph - lh_v).abs();
                    if sr > vlh_max_adjacent_step_ratio {
                        vlh_max_adjacent_step_ratio = sr;
                    }
                    if sd > vlh_max_adjacent_delta_mm {
                        vlh_max_adjacent_delta_mm = sd;
                    }
                    if sr > smooth_ratio_lim + 1e-3 || sd > smooth_delta_lim + 1e-3 {
                        vlh_cliff_count += 1;
                        if vlh_cliff_sample.is_none() {
                            vlh_cliff_sample = Some((z_v, ph, lh_v));
                        }
                    }
                }
                prev_h = Some(lh_v);
            }
        };

        if !per_obj_outer_zs.is_empty() {
            for z_map in per_obj_outer_zs.values() {
                let zs: Vec<f64> = z_map.values().copied().collect();
                let mut obj_heights: Vec<(f64, f64)> = Vec::with_capacity(zs.len());
                for win in zs.windows(2) {
                    let dz = win[1] - win[0];
                    if win[1] > 0.60 && dz > 0.03 && dz <= max_valid_dz {
                        obj_heights.push((win[1], dz));
                    }
                }
                eval_heights(&obj_heights);
            }
        } else {
            let fallback_vec: Vec<(f64, f64)> = header_fallback_layers.values().copied().collect();
            eval_heights(&fallback_vec);
        }

        if pol.enforce_vlh_curve_smoothing && vlh_cliff_count > 0 {
            let sample = vlh_cliff_sample
                .map(|(z, a, b)| format!(" (如 Z={z:.2} mm: {a:.2}->{b:.2} mm)"))
                .unwrap_or_default();
            failures.push(format!(
                "VLH-SMOOTH-03: 盘 {plate_id}: 实切 G-code 检出 {vlh_cliff_count} 处相邻层高陡崖跳变 (最大比 {vlh_max_adjacent_step_ratio:.2}x>{smooth_ratio_lim:.2}x 或 ΔH={vlh_max_adjacent_delta_mm:.3}>{smooth_delta_lim:.3} mm){sample}, 请使用 `m3f solve vlh-smooth` 平滑变层高曲线"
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
            for pl in &ev.post_layers {
                let off = pl.offset;
                if (1..=max_narrow_off).contains(&off) {
                    if pl.p95_speed_mm_s > pol.max_post_bridge_sealing_p95_speed_mm_s + 1e-6 {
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
                            pol.max_post_bridge_sealing_p95_speed_mm_s
                        ));
                    }
                    if pl.overspeed_e_pct > pol.max_post_bridge_overspeed_e_pct + 1e-6 {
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

    // 5015 blower tau_fan = 2.0s dual criterion
    let mut plate_obj_count = obj_name_map.len();
    if plate_obj_count == 0 && !gcode_text.is_empty() {
        let mut gcode_oids: BTreeSet<&str> = BTreeSet::new();
        for ln in gcode_text.lines() {
            if let Some(rest) = ln.strip_prefix("; OBJECT_ID:") {
                let s = rest.trim();
                if !s.is_empty() && s != "-1" {
                    gcode_oids.insert(s);
                }
            }
        }
        plate_obj_count = gcode_oids.len();
    }
    let n_objs_fan = plate_obj_count.max(1) as f64;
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
            failures.push(format!(
                "盘 {plate_id}: ILA-02 实切主体段检出侧吹辅扇 M106 P2 峰值 {:.1}% (events={}) > {} 上限 {}% (热冲击剥离风险)",
                raw.aux_fan_body_max_pct,
                raw.aux_fan_body_events,
                ila_spec_gc.material_key,
                ila_spec_gc.aux_fan_max_pct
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
    if pol.enforce_panoramic_gates && !gcode_text.is_empty() {
        let ((_pa_ok, _pa_vals, pa_fails), hull_rep) = rayon::join(
            || audit_gcode_pressure_advance_window(gcode_text, eff_plate_mat),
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

    let passed = failures.is_empty();
    let (
        seam_point_count,
        seam_violation_count,
        min_layer_time_s,
        short_layer_count,
        mid_air_segment_count,
        mid_air_extrusion_mm,
        unhopped_outer_wall_crossings,
        qualifying_outer_wall_loops,
        scarf_active_outer_loop_pct,
        wipe_active_outer_loop_pct,
        corner_tucked_outer_loops,
        scarf_required_outer_loops,
        scarf_required_active_pct,
        inner_wall_scarf_active_pct,
        outer_scarf_median_step_mm,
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
            g.qualifying_outer_wall_loops,
            g.scarf_active_outer_loop_pct,
            g.wipe_active_outer_loop_pct,
            g.corner_tucked_outer_loops,
            g.scarf_required_outer_loops,
            g.scarf_required_active_pct,
            g.inner_wall_scarf_active_pct,
            g.outer_scarf_median_step_mm,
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
            0, 0, None, 0, 0, 0.0, 0, 0, 0.0, 0.0, 0, 0, 100.0, 0.0, 0.0, 0, 0, 0.0, 0.0, 0.0, 0.0,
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
        thin_layer_p95_aspect_w_h: raw.thin_p95_aspect,
        thin_layer_overwide_e_pct: raw.thin_overwide_pct,
        seam_point_count,
        seam_violation_count,
        min_layer_time_s,
        short_layer_count,
        mid_air_segment_count,
        mid_air_extrusion_mm,
        unhopped_outer_wall_crossings,
        qualifying_outer_wall_loops,
        scarf_active_outer_loop_pct,
        wipe_active_outer_loop_pct,
        corner_tucked_outer_loops,
        scarf_required_outer_loops,
        scarf_required_active_pct,
        inner_wall_scarf_active_pct,
        outer_scarf_median_step_mm,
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
        bottom_surface_q_p95_mm3s: round_n(raw.bottom_surface_q_p95, 4),
        internal_solid_q_p95_mm3s: round_n(raw.internal_solid_q_p95, 4),
        concave_hole_count,
        min_chord_pulling_sf: min_chord_sf.map(|v| round_n(v, 4)),
        aux_fan_body_max_pct: round_n(raw.aux_fan_body_max_pct, 2),
        aux_fan_body_events: raw.aux_fan_body_events,
        fake_end_macro_detected: raw.fake_end_macro_detected,
        normal_layer_fan_p50_pct: round_n(raw.normal_layer_fan_p50_pct, 2),
        normal_layer_fan_p90_pct: round_n(raw.normal_layer_fan_p90_pct, 2),
        inner_wall_q_p95_mm3_s: round_n(raw.inner_wall_q_p95_mm3_s, 4),
        inner_wall_dt_core_c: round_n(inner_wall_dt_core_c, 3),
        ila_as_printed_ratio: ila_as_printed_ratio.map(|v| round_n(v, 4)),
        hull_line_max_jump_ratio: round_n(hull_line_max_jump_ratio, 3),
        panoramic_advisories,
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
}
