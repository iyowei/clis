//! Tiered deterministic audit profiles (`Draft` / `Production` / `PrecisionCf` /
//! `MechanicalFit`), package policy specifications, anti-relaxation guard, and
//! Track-2 universal preflight policy factory.

use serde::{Deserialize, Serialize};

use crate::archive::MAX_3MF_UNCOMPRESSED_BYTES_DEFAULT;
use crate::physics::OVERHANG_COOLING_MIN_AREA_MM2;
use crate::physics::vlh_smoothing::{VLH_SMOOTH_MAX_STEP_DELTA_04MM, VLH_SMOOTH_MAX_STEP_RATIO};
use crate::rules::stock_catalog::{
    MAX_FILAMENT_PRESET_DISPLAY_COLS, MAX_FILAMENT_PRESET_NAME_CHARS,
    MAX_PROCESS_PRESET_DISPLAY_COLS, MAX_PROCESS_PRESET_NAME_CHARS, SCARF_ANGLE_THRESHOLD_MAX_DEG,
    SCARF_MIN_STEP_LENGTH_MM, SCARF_SLOPE_MIN_PERIMETER_MM,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditProfile {
    Draft,
    Production,
    PrecisionCf,
    MechanicalFit,
}

impl AuditProfile {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_lowercase().as_str() {
            "draft" => Ok(Self::Draft),
            "production" => Ok(Self::Production),
            "precision_cf" | "precision-cf" => Ok(Self::PrecisionCf),
            "mechanical_fit" | "mechanical-fit" => Ok(Self::MechanicalFit),
            other => Err(format!(
                "未知 AuditProfile {other:?}, 合法值: [\"draft\", \"mechanical_fit\", \"precision_cf\", \"production\"]"
            )),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Production => "production",
            Self::PrecisionCf => "precision_cf",
            Self::MechanicalFit => "mechanical_fit",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SeamForbiddenZone {
    pub name: String,
    #[serde(default)]
    pub kind: String,
    pub x_min_mm: Option<f64>,
    pub x_max_mm: Option<f64>,
    pub y_min_mm: Option<f64>,
    pub y_max_mm: Option<f64>,
    pub z_min_mm: Option<f64>,
    pub z_max_mm: Option<f64>,
    #[serde(default)]
    pub cx_mm: Option<f64>,
    #[serde(default)]
    pub cy_mm: Option<f64>,
    #[serde(default)]
    pub r_min_mm: Option<f64>,
    #[serde(default)]
    pub r_max_mm: Option<f64>,
    pub angle_min_deg: Option<f64>,
    pub angle_max_deg: Option<f64>,
    pub plate_id: Option<i32>,
}

impl SeamForbiddenZone {
    pub fn contains(&self, x: f64, y: f64, z: f64) -> bool {
        let zmin = self.z_min_mm.unwrap_or(-1e9);
        let zmax = self.z_max_mm.unwrap_or(1e9);
        if z < zmin - 1e-6 || z > zmax + 1e-6 {
            return false;
        }
        if self.kind == "cyl_sector" || self.cx_mm.is_some() || self.r_max_mm.is_some() {
            let cx = self.cx_mm.unwrap_or(0.0);
            let cy = self.cy_mm.unwrap_or(0.0);
            let r = (x - cx).hypot(y - cy);
            let rmin = self.r_min_mm.unwrap_or(0.0);
            let rmax = self.r_max_mm.unwrap_or(1e9);
            if r < rmin - 1e-6 || r > rmax + 1e-6 {
                return false;
            }
            let dmin = self.angle_min_deg.unwrap_or(0.0);
            let dmax = self.angle_max_deg.unwrap_or(360.0);
            if dmax >= 360.0 && dmin <= 0.0 {
                return true;
            }
            let ang = (y - cy).atan2(x - cx).to_degrees().rem_euclid(360.0);
            return if dmin <= dmax {
                ang >= dmin - 1e-6 && ang <= dmax + 1e-6
            } else {
                ang >= dmin - 1e-6 || ang <= dmax + 1e-6
            };
        }
        let xmin = self.x_min_mm.unwrap_or(0.0);
        let xmax = self.x_max_mm.unwrap_or(0.0);
        let ymin = self.y_min_mm.unwrap_or(0.0);
        let ymax = self.y_max_mm.unwrap_or(0.0);
        x >= xmin - 1e-6 && x <= xmax + 1e-6 && y >= ymin - 1e-6 && y <= ymax + 1e-6
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BambuAuditPolicy {
    pub forbid_brim: bool,
    pub forbid_support: bool,
    pub max_gap_infill_pct: f64,
    pub max_volumetric_flow_mm3s: Option<f64>,
    pub max_cf_volumetric_flow_mm3s: Option<f64>,
    pub volumetric_flow_tolerance_mm3s: f64,
    pub max_declared_volumetric_speed_mm3s: f64,
    pub enforce_material_volumetric_caps: bool,
    pub enforce_stock_filaments: bool,
    pub enforce_gui_slot_resolution: bool,
    pub enforce_project_preset_naming: bool,
    pub max_filament_preset_name_chars: usize,
    pub max_filament_preset_display_cols: usize,
    pub max_process_preset_name_chars: usize,
    pub max_process_preset_display_cols: usize,
    pub max_overhang_fan_per_layer: f64,
    pub max_fan_changes_per_layer: f64,
    pub min_overhang_fan_threshold_pct: Option<f64>,
    pub require_uniform_nozzle_speeds: bool,
    pub require_variable_layer_height: bool,
    pub expected_variable_layer_heights: Vec<f64>,
    pub fail_on_slicer_warnings: bool,
    pub forbid_shared_mesh_across_plates: bool,
    pub forbid_orphan_object_models: bool,
    pub enforce_plate_grid_bounds: bool,
    pub forbid_double_elephant_foot: bool,
    pub forbid_bed_temp_drop: bool,
    pub forbid_precise_outer_wall: bool,
    pub enforce_scarf_seam_quality: bool,
    pub verify_config_roundtrip: bool,
    pub enforce_3mf_interop: bool,
    pub max_uncompressed_bytes: u64,
    pub min_segment_length_for_flow_mm: f64,
    pub fan_change_min_delta_pct: f64,
    pub forbid_thin_layer_bridges: bool,
    pub thin_layer_bridge_threshold_mm: f64,
    pub max_outer_wall_q_ratio: Option<f64>,
    pub min_inner_wall_weld_ratio: Option<f64>,
    pub max_thin_layer_aspect_w_h: Option<f64>,
    pub max_thin_layer_gcode_p95_aspect_w_h: Option<f64>,
    pub thin_layer_overwide_aspect_threshold: f64,
    pub thin_layer_aspect_max_layer_h_mm: f64,
    pub max_thin_layer_overwide_e_pct: Option<f64>,
    pub min_cf_filament_flow_ratio: Option<f64>,
    pub max_cf_filament_flow_ratio: Option<f64>,
    pub max_sticky_filament_flow_ratio: Option<f64>,
    #[serde(default)]
    pub max_verified_sticky_filament_flow_ratio: Option<f64>,
    pub min_top_surface_effective_flow: Option<f64>,
    pub max_top_surface_effective_flow: Option<f64>,
    pub max_sticky_top_surface_effective_flow: Option<f64>,
    pub min_top_solid_infill_flow_ratio: Option<f64>,
    pub max_top_solid_infill_flow_ratio: Option<f64>,
    pub forbid_fragmented_top_surface: bool,
    pub forbid_petg_cf_sticky_combo: bool,
    pub forbid_sticky_infill_retraction_skip: bool,
    pub enforce_anti_buildup_budget: bool,
    pub seam_forbidden_zones: Vec<SeamForbiddenZone>,
    pub max_seam_violations: usize,
    pub min_layer_time_s: Option<f64>,
    pub max_short_layers: usize,
    pub forbid_mid_air_extrusion: bool,
    pub max_mid_air_extrusion_mm: f64,
    pub max_unhopped_outer_wall_crossings: Option<usize>,
    pub z_hop_safe_mm: f64,
    pub max_gcode_filament_changes: Option<usize>,
    pub enforce_machine_baseline: bool,
    pub min_scarf_active_outer_loop_pct: Option<f64>,
    pub scarf_min_loop_length_mm: f64,
    pub scarf_angle_threshold_max_deg: f64,
    pub min_scarf_step_length_mm: f64,
    pub enforce_seam_inner_walls_for_thick_wall: bool,
    pub enforce_entire_loop_geometry_guard: bool,
    pub forbid_entire_loop_gcode_misuse: bool,
    pub max_scarf_slope_angle_deg: Option<f64>,
    pub min_scarf_actual_length_ratio: Option<f64>,
    pub scarf_slope_min_perimeter_mm: f64,
    pub forbid_thick_bridges: bool,
    pub enforce_bridge_flow_window: bool,
    pub max_bridge_speed_mm_s: Option<f64>,
    pub enforce_bridge_sealing_protection: bool,
    pub max_gcode_bridge_p95_speed_mm_s: f64,
    pub min_bridge_slow_sealing_layers: usize,
    pub max_post_bridge_sealing_p95_speed_mm_s: f64,
    pub max_post_bridge_overspeed_e_pct: f64,
    pub enforce_post_bridge_narrow_lock_width: bool,
    pub enforce_structural_slicing_strength: bool,
    pub min_wall_loops: Option<usize>,
    pub min_perimeter_wall_mm: Option<f64>,
    pub min_top_shell_layers: Option<usize>,
    pub min_bottom_shell_layers: Option<usize>,
    pub min_top_shell_thickness_mm: Option<f64>,
    pub min_bottom_shell_thickness_mm: Option<f64>,
    pub allowed_structural_infill_patterns: Vec<String>,
    pub forbid_crossing_infill_patterns: bool,
    pub min_sparse_infill_density_pct: Option<f64>,
    pub max_layer_height_nozzle_ratio: Option<f64>,
    pub enforce_nozzle_temp_fusion_floor: bool,
    pub enforce_normal_fan_strength_cap: bool,
    pub enforce_infill_wall_overlap_floor: bool,
    pub infill_wall_overlap_floor_cf_pct: f64,
    pub infill_wall_overlap_floor_general_pct: f64,
    pub enforce_3mf_mesh_structural_integrity: bool,
    pub enforce_anti_stringing_controls: bool,
    pub min_long_travel_retraction_coverage_pct: Option<f64>,
    pub min_gcode_travel_speed_p50_mm_s: Option<f64>,
    pub enforce_surface_finish_quality: bool,
    pub allow_ironing: bool,
    pub max_top_bottom_q_mvs_ratio: Option<f64>,
    pub max_internal_solid_q_mvs_ratio: Option<f64>,
    pub enforce_anti_chord_pulling: bool,
    pub min_chord_pulling_sf: Option<f64>,
    pub forbid_outer_first_wall_sequence: bool,
    pub forbid_overhang_1_4_speed_above_outer_wall: bool,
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
    pub enforce_interlayer_adhesion_window: bool,
    pub enforce_delamination_safety: bool,
    pub min_dlm_safety_factor: Option<f64>,
    pub min_ila_as_printed_ratio: Option<f64>,
    pub max_inner_wall_core_temp_drop_c: Option<f64>,
    pub enforce_panoramic_gates: bool,
    pub enforce_vlh_curve_smoothing: bool,
    pub max_vlh_smooth_step_ratio: f64,
    pub max_vlh_smooth_step_delta_mm: f64,
    pub enforce_seamless_bottom_fusion: bool,
    pub enforce_cf_scarf_precision: bool,
    pub enforce_heatset_insert_audit: bool,
    #[serde(default)]
    pub noz05_wipe_waived_plates: Vec<usize>,
    #[serde(default)]
    pub noz05_wipe_waiver_decision_id: Option<String>,
}

impl Default for BambuAuditPolicy {
    fn default() -> Self {
        Self {
            forbid_brim: false,
            forbid_support: false,
            max_gap_infill_pct: 3.0,
            max_volumetric_flow_mm3s: None,
            max_cf_volumetric_flow_mm3s: None,
            volumetric_flow_tolerance_mm3s: 0.25,
            max_declared_volumetric_speed_mm3s: 35.0,
            enforce_material_volumetric_caps: true,
            enforce_stock_filaments: true,
            enforce_gui_slot_resolution: true,
            enforce_project_preset_naming: true,
            max_filament_preset_name_chars: MAX_FILAMENT_PRESET_NAME_CHARS,
            max_filament_preset_display_cols: MAX_FILAMENT_PRESET_DISPLAY_COLS,
            max_process_preset_name_chars: MAX_PROCESS_PRESET_NAME_CHARS,
            max_process_preset_display_cols: MAX_PROCESS_PRESET_DISPLAY_COLS,
            max_overhang_fan_per_layer: 5.0,
            max_fan_changes_per_layer: 10.0,
            min_overhang_fan_threshold_pct: Some(20.0),
            require_uniform_nozzle_speeds: true,
            require_variable_layer_height: false,
            expected_variable_layer_heights: Vec::new(),
            fail_on_slicer_warnings: true,
            forbid_shared_mesh_across_plates: true,
            forbid_orphan_object_models: true,
            enforce_plate_grid_bounds: true,
            forbid_double_elephant_foot: false,
            forbid_bed_temp_drop: false,
            forbid_precise_outer_wall: false,
            enforce_scarf_seam_quality: false,
            verify_config_roundtrip: false,
            enforce_3mf_interop: true,
            max_uncompressed_bytes: MAX_3MF_UNCOMPRESSED_BYTES_DEFAULT,
            min_segment_length_for_flow_mm: 0.25,
            fan_change_min_delta_pct: 10.0,
            forbid_thin_layer_bridges: false,
            thin_layer_bridge_threshold_mm: 0.175,
            max_outer_wall_q_ratio: None,
            min_inner_wall_weld_ratio: None,
            max_thin_layer_aspect_w_h: None,
            max_thin_layer_gcode_p95_aspect_w_h: None,
            thin_layer_overwide_aspect_threshold: 4.0,
            thin_layer_aspect_max_layer_h_mm: 0.15,
            max_thin_layer_overwide_e_pct: None,
            min_cf_filament_flow_ratio: None,
            max_cf_filament_flow_ratio: None,
            max_sticky_filament_flow_ratio: None,
            max_verified_sticky_filament_flow_ratio: None,
            min_top_surface_effective_flow: None,
            max_top_surface_effective_flow: None,
            max_sticky_top_surface_effective_flow: None,
            min_top_solid_infill_flow_ratio: None,
            max_top_solid_infill_flow_ratio: None,
            forbid_fragmented_top_surface: false,
            forbid_petg_cf_sticky_combo: false,
            forbid_sticky_infill_retraction_skip: false,
            enforce_anti_buildup_budget: false,
            seam_forbidden_zones: Vec::new(),
            max_seam_violations: 0,
            min_layer_time_s: None,
            max_short_layers: 0,
            forbid_mid_air_extrusion: false,
            max_mid_air_extrusion_mm: 1.0,
            max_unhopped_outer_wall_crossings: None,
            z_hop_safe_mm: 0.15,
            max_gcode_filament_changes: None,
            enforce_machine_baseline: false,
            min_scarf_active_outer_loop_pct: None,
            scarf_min_loop_length_mm: 10.0,
            scarf_angle_threshold_max_deg: SCARF_ANGLE_THRESHOLD_MAX_DEG,
            min_scarf_step_length_mm: SCARF_MIN_STEP_LENGTH_MM,
            enforce_seam_inner_walls_for_thick_wall: true,
            enforce_entire_loop_geometry_guard: true,
            forbid_entire_loop_gcode_misuse: false,
            max_scarf_slope_angle_deg: None,
            min_scarf_actual_length_ratio: None,
            scarf_slope_min_perimeter_mm: SCARF_SLOPE_MIN_PERIMETER_MM,
            forbid_thick_bridges: false,
            enforce_bridge_flow_window: false,
            max_bridge_speed_mm_s: None,
            enforce_bridge_sealing_protection: false,
            max_gcode_bridge_p95_speed_mm_s: 15.0,
            min_bridge_slow_sealing_layers: 2,
            max_post_bridge_sealing_p95_speed_mm_s: 15.0,
            max_post_bridge_overspeed_e_pct: 10.0,
            enforce_post_bridge_narrow_lock_width: false,
            enforce_structural_slicing_strength: false,
            min_wall_loops: None,
            min_perimeter_wall_mm: None,
            min_top_shell_layers: None,
            min_bottom_shell_layers: None,
            min_top_shell_thickness_mm: None,
            min_bottom_shell_thickness_mm: None,
            allowed_structural_infill_patterns: Vec::new(),
            forbid_crossing_infill_patterns: false,
            min_sparse_infill_density_pct: None,
            max_layer_height_nozzle_ratio: None,
            enforce_nozzle_temp_fusion_floor: false,
            enforce_normal_fan_strength_cap: false,
            enforce_infill_wall_overlap_floor: false,
            infill_wall_overlap_floor_cf_pct: 8.0,
            infill_wall_overlap_floor_general_pct: 5.0,
            enforce_3mf_mesh_structural_integrity: false,
            enforce_anti_stringing_controls: false,
            min_long_travel_retraction_coverage_pct: None,
            min_gcode_travel_speed_p50_mm_s: None,
            enforce_surface_finish_quality: false,
            allow_ironing: false,
            max_top_bottom_q_mvs_ratio: None,
            max_internal_solid_q_mvs_ratio: None,
            enforce_anti_chord_pulling: false,
            min_chord_pulling_sf: None,
            forbid_outer_first_wall_sequence: false,
            forbid_overhang_1_4_speed_above_outer_wall: false,
            enforce_warping_thermal_shock: false,
            min_warping_sf: None,
            enforce_tipping_stability: false,
            min_tipping_sf: None,
            max_unbrimmed_slenderness_h_over_d: None,
            enforce_min_layer_time_cooling: false,
            enforce_plate_layout_safety: false,
            forbid_single_color_prime_tower: false,
            enforce_dimensional_precision: false,
            strict_precision_shrink_window: false,
            enforce_cf_hardened_nozzle: false,
            enforce_provenance_integrity: false,
            enforce_safe_speed_bounds: false,
            forbid_bridge_speedup: false,
            max_spd_outer_wall_speed_mm_s: None,
            max_spd_outer_wall_accel_mm_s2: None,
            max_spd_internal_mvs_ratio: None,
            enforce_overhang_cooling_coupling: false,
            max_overhang_cantilever_for_50pct_fan: None,
            overhang_cooling_min_area_mm2: OVERHANG_COOLING_MIN_AREA_MM2,
            require_detect_overhang_wall: false,
            enforce_top_surface_pattern_tree: false,
            enforce_interlayer_adhesion_window: false,
            enforce_delamination_safety: false,
            min_dlm_safety_factor: None,
            min_ila_as_printed_ratio: None,
            max_inner_wall_core_temp_drop_c: None,
            enforce_panoramic_gates: false,
            enforce_vlh_curve_smoothing: false,
            max_vlh_smooth_step_ratio: VLH_SMOOTH_MAX_STEP_RATIO,
            max_vlh_smooth_step_delta_mm: VLH_SMOOTH_MAX_STEP_DELTA_04MM,
            enforce_seamless_bottom_fusion: false,
            enforce_cf_scarf_precision: false,
            enforce_heatset_insert_audit: false,
            noz05_wipe_waived_plates: Vec::new(),
            noz05_wipe_waiver_decision_id: None,
        }
    }
}

pub fn make_bambu_audit_policy(profile: AuditProfile) -> BambuAuditPolicy {
    let structural_pats = vec![
        "gyroid".to_string(),
        "crosshatch".to_string(),
        "3dhoneycomb".to_string(),
    ];
    match profile {
        AuditProfile::Draft => BambuAuditPolicy {
            forbid_brim: false,
            forbid_support: false,
            max_gap_infill_pct: 5.0,
            require_uniform_nozzle_speeds: true,
            fail_on_slicer_warnings: true,
            forbid_shared_mesh_across_plates: true,
            forbid_orphan_object_models: true,
            enforce_plate_grid_bounds: true,
            verify_config_roundtrip: false,
            enforce_3mf_interop: true,
            enforce_stock_filaments: true,
            enforce_gui_slot_resolution: true,
            enforce_project_preset_naming: true,
            forbid_sticky_infill_retraction_skip: true,
            enforce_structural_slicing_strength: true,
            min_wall_loops: Some(2),
            min_perimeter_wall_mm: Some(0.80),
            min_top_shell_layers: Some(3),
            min_bottom_shell_layers: Some(3),
            min_top_shell_thickness_mm: Some(0.60),
            min_bottom_shell_thickness_mm: Some(0.60),
            forbid_crossing_infill_patterns: true,
            min_sparse_infill_density_pct: Some(10.0),
            max_layer_height_nozzle_ratio: Some(0.70),
            enforce_nozzle_temp_fusion_floor: true,
            enforce_normal_fan_strength_cap: true,
            enforce_infill_wall_overlap_floor: true,
            infill_wall_overlap_floor_cf_pct: 5.0,
            infill_wall_overlap_floor_general_pct: 5.0,
            enforce_3mf_mesh_structural_integrity: true,
            max_internal_solid_q_mvs_ratio: Some(0.95),
            forbid_outer_first_wall_sequence: true,
            forbid_overhang_1_4_speed_above_outer_wall: true,
            enforce_plate_layout_safety: true,
            enforce_cf_hardened_nozzle: true,
            enforce_provenance_integrity: true,
            max_spd_internal_mvs_ratio: Some(0.95),
            scarf_slope_min_perimeter_mm: 45.0,
            overhang_cooling_min_area_mm2: 50.0,
            ..BambuAuditPolicy::default()
        },
        AuditProfile::Production => BambuAuditPolicy {
            forbid_brim: true,
            forbid_support: true,
            max_gap_infill_pct: 0.50,
            require_uniform_nozzle_speeds: true,
            fail_on_slicer_warnings: true,
            forbid_shared_mesh_across_plates: true,
            forbid_orphan_object_models: true,
            enforce_plate_grid_bounds: true,
            forbid_double_elephant_foot: true,
            forbid_bed_temp_drop: true,
            forbid_precise_outer_wall: true,
            enforce_scarf_seam_quality: true,
            min_scarf_active_outer_loop_pct: Some(70.0),
            forbid_entire_loop_gcode_misuse: true,
            max_scarf_slope_angle_deg: Some(0.85),
            min_scarf_actual_length_ratio: Some(0.80),
            scarf_slope_min_perimeter_mm: 45.0,
            verify_config_roundtrip: true,
            enforce_3mf_interop: true,
            enforce_stock_filaments: true,
            enforce_gui_slot_resolution: true,
            enforce_project_preset_naming: true,
            forbid_thin_layer_bridges: true,
            max_outer_wall_q_ratio: Some(2.15),
            min_inner_wall_weld_ratio: Some(0.65),
            max_thin_layer_aspect_w_h: Some(3.85),
            max_thin_layer_gcode_p95_aspect_w_h: Some(4.50),
            max_thin_layer_overwide_e_pct: Some(15.0),
            min_cf_filament_flow_ratio: Some(0.93),
            max_cf_filament_flow_ratio: Some(1.00),
            max_sticky_filament_flow_ratio: Some(0.985),
            max_verified_sticky_filament_flow_ratio: Some(1.005),
            min_top_surface_effective_flow: Some(0.94),
            max_top_surface_effective_flow: Some(1.01),
            max_sticky_top_surface_effective_flow: Some(1.02),
            min_top_solid_infill_flow_ratio: Some(0.95),
            max_top_solid_infill_flow_ratio: Some(1.05),
            forbid_fragmented_top_surface: true,
            forbid_petg_cf_sticky_combo: true,
            forbid_sticky_infill_retraction_skip: true,
            enforce_anti_buildup_budget: true,
            forbid_thick_bridges: true,
            enforce_bridge_flow_window: true,
            max_bridge_speed_mm_s: Some(15.0),
            enforce_bridge_sealing_protection: true,
            max_gcode_bridge_p95_speed_mm_s: 15.0,
            min_bridge_slow_sealing_layers: 2,
            max_post_bridge_sealing_p95_speed_mm_s: 15.0,
            enforce_post_bridge_narrow_lock_width: true,
            min_layer_time_s: Some(3.5),
            forbid_mid_air_extrusion: true,
            max_unhopped_outer_wall_crossings: Some(0),
            enforce_machine_baseline: true,
            enforce_structural_slicing_strength: true,
            min_wall_loops: Some(3),
            min_perimeter_wall_mm: Some(1.20),
            min_top_shell_layers: Some(4),
            min_bottom_shell_layers: Some(4),
            min_top_shell_thickness_mm: Some(0.80),
            min_bottom_shell_thickness_mm: Some(0.80),
            allowed_structural_infill_patterns: structural_pats,
            forbid_crossing_infill_patterns: true,
            min_sparse_infill_density_pct: Some(15.0),
            max_layer_height_nozzle_ratio: Some(0.65),
            enforce_nozzle_temp_fusion_floor: true,
            enforce_normal_fan_strength_cap: true,
            enforce_infill_wall_overlap_floor: true,
            infill_wall_overlap_floor_cf_pct: 8.0,
            infill_wall_overlap_floor_general_pct: 5.0,
            enforce_3mf_mesh_structural_integrity: true,
            enforce_anti_stringing_controls: true,
            min_long_travel_retraction_coverage_pct: Some(95.0),
            min_gcode_travel_speed_p50_mm_s: Some(300.0),
            enforce_surface_finish_quality: true,
            allow_ironing: false,
            max_top_bottom_q_mvs_ratio: Some(0.65),
            max_internal_solid_q_mvs_ratio: Some(0.90),
            enforce_anti_chord_pulling: true,
            min_chord_pulling_sf: Some(1.20),
            forbid_outer_first_wall_sequence: true,
            forbid_overhang_1_4_speed_above_outer_wall: true,
            enforce_warping_thermal_shock: true,
            min_warping_sf: Some(1.15),
            enforce_tipping_stability: true,
            min_tipping_sf: Some(1.35),
            max_unbrimmed_slenderness_h_over_d: Some(4.5),
            enforce_min_layer_time_cooling: true,
            enforce_plate_layout_safety: true,
            forbid_single_color_prime_tower: true,
            enforce_dimensional_precision: true,
            strict_precision_shrink_window: false,
            enforce_cf_hardened_nozzle: true,
            enforce_provenance_integrity: true,
            enforce_safe_speed_bounds: true,
            forbid_bridge_speedup: true,
            max_spd_outer_wall_speed_mm_s: Some(60.0),
            max_spd_outer_wall_accel_mm_s2: Some(2000.0),
            max_spd_internal_mvs_ratio: Some(0.90),
            enforce_overhang_cooling_coupling: true,
            max_overhang_cantilever_for_50pct_fan: Some(0.35),
            overhang_cooling_min_area_mm2: 50.0,
            require_detect_overhang_wall: true,
            enforce_top_surface_pattern_tree: true,
            enforce_interlayer_adhesion_window: true,
            enforce_delamination_safety: true,
            min_dlm_safety_factor: Some(1.35),
            min_ila_as_printed_ratio: Some(0.45),
            max_inner_wall_core_temp_drop_c: Some(8.0),
            enforce_panoramic_gates: true,
            enforce_vlh_curve_smoothing: true,
            max_vlh_smooth_step_ratio: VLH_SMOOTH_MAX_STEP_RATIO,
            max_vlh_smooth_step_delta_mm: VLH_SMOOTH_MAX_STEP_DELTA_04MM,
            enforce_seamless_bottom_fusion: true,
            enforce_cf_scarf_precision: true,
            enforce_heatset_insert_audit: true,
            ..BambuAuditPolicy::default()
        },
        AuditProfile::PrecisionCf => BambuAuditPolicy {
            max_gap_infill_pct: 0.25,
            max_cf_volumetric_flow_mm3s: Some(11.5),
            require_variable_layer_height: true,
            expected_variable_layer_heights: vec![0.12],
            max_scarf_slope_angle_deg: Some(0.75),
            min_scarf_actual_length_ratio: Some(0.85),
            min_layer_time_s: Some(4.5),
            min_perimeter_wall_mm: Some(1.25),
            min_top_shell_layers: Some(5),
            min_top_shell_thickness_mm: Some(0.90),
            min_warping_sf: Some(1.20),
            min_tipping_sf: Some(1.50),
            strict_precision_shrink_window: true,
            max_spd_internal_mvs_ratio: Some(0.85),
            min_dlm_safety_factor: Some(1.50),
            min_ila_as_printed_ratio: Some(0.50),
            max_inner_wall_core_temp_drop_c: Some(5.0),
            ..make_bambu_audit_policy(AuditProfile::Production)
        },
        AuditProfile::MechanicalFit => BambuAuditPolicy {
            max_gap_infill_pct: 0.25,
            max_cf_volumetric_flow_mm3s: Some(11.5),
            max_scarf_slope_angle_deg: Some(0.75),
            min_scarf_actual_length_ratio: Some(0.85),
            min_layer_time_s: Some(4.5),
            min_wall_loops: Some(4),
            min_perimeter_wall_mm: Some(1.60),
            min_top_shell_layers: Some(5),
            min_bottom_shell_layers: Some(5),
            min_top_shell_thickness_mm: Some(1.00),
            min_bottom_shell_thickness_mm: Some(1.00),
            min_sparse_infill_density_pct: Some(20.0),
            min_warping_sf: Some(1.20),
            min_tipping_sf: Some(1.50),
            strict_precision_shrink_window: true,
            max_spd_internal_mvs_ratio: Some(0.85),
            min_dlm_safety_factor: Some(1.50),
            min_ila_as_printed_ratio: Some(0.50),
            max_inner_wall_core_temp_drop_c: Some(5.0),
            ..make_bambu_audit_policy(AuditProfile::Production)
        },
    }
}

/// Anti-relaxation guard matching `PROTECTED_POLICY_FIELDS` in `profiles.py`.
pub fn validate_policy_overrides(
    profile: AuditProfile,
    policy: &BambuAuditPolicy,
) -> Result<(), String> {
    if !policy.enforce_stock_filaments {
        return Err(
            "实库 5 卷耗材 (4×PETG-CF + 1×Poly PETG 测试件) 硬门禁 (FILAMENT_STOCK_CATALOG) 属于仓库不可豁免铁律, 禁止设为非 True".to_string()
        );
    }
    if !policy.forbid_sticky_infill_retraction_skip {
        return Err(
            "粘性料禁止填充跳过回抽门禁 (forbid_sticky_infill_retraction_skip) 属于防积料不可豁免红线, 禁止设为非 True".to_string()
        );
    }
    if !policy.enforce_3mf_mesh_structural_integrity {
        return Err(
            "3MF 内嵌网格结构完整性门禁 (enforce_3mf_mesh_structural_integrity) 属于不可豁免红线, 禁止设为非 True".to_string()
        );
    }
    if !policy.enforce_cf_hardened_nozzle {
        return Err(
            "碳纤/填料硬化钢喷嘴防堵门禁 (enforce_cf_hardened_nozzle) 属于物理不可豁免红线, 禁止设为非 True".to_string()
        );
    }
    if !policy.enforce_3mf_interop {
        return Err(
            "3MF 互操作门禁 (enforce_3mf_interop) 属于不可豁免红线, 禁止设为非 True".to_string(),
        );
    }
    if !policy.enforce_gui_slot_resolution {
        return Err(
            "GUI 槽位解析门禁 (enforce_gui_slot_resolution) 属于不可豁免红线, 禁止设为非 True"
                .to_string(),
        );
    }
    if !policy.enforce_provenance_integrity {
        return Err(
            "3MF 防 GUI 脏回存指纹完整性门禁 (enforce_provenance_integrity) 属于不可豁免红线, 禁止设为非 True".to_string()
        );
    }
    if !policy.enforce_plate_layout_safety {
        return Err(
            "同盘布局防撞/边界/禁区安全门禁 (enforce_plate_layout_safety) 属于不可豁免红线, 禁止设为非 True".to_string()
        );
    }
    if profile != AuditProfile::Draft {
        if !policy.forbid_bridge_speedup {
            return Err(
                "非 DRAFT 档严禁关闭桥接与悬垂禁止提速铁律 (forbid_bridge_speedup 必须为 True)"
                    .to_string(),
            );
        }
        if !policy.enforce_safe_speed_bounds {
            return Err(
                "非 DRAFT 档严禁关闭物理有界安全提速门禁 (enforce_safe_speed_bounds 必须为 True)"
                    .to_string(),
            );
        }
        if !policy.enforce_overhang_cooling_coupling {
            return Err("非 DRAFT 档严禁关闭悬垂速度–冷却耦合门禁 (enforce_overhang_cooling_coupling 必须为 True)".to_string());
        }
        if !policy.require_detect_overhang_wall {
            return Err(
                "非 DRAFT 档严禁关闭悬垂壁检测门禁 (require_detect_overhang_wall 必须为 True)"
                    .to_string(),
            );
        }
        if !policy.enforce_top_surface_pattern_tree {
            return Err("非 DRAFT 档严禁关闭顶面图案物理决策树门禁 (enforce_top_surface_pattern_tree 必须为 True)".to_string());
        }
        if !policy.enforce_interlayer_adhesion_window {
            return Err("非 DRAFT 档严禁关闭层间热焊合窗口门禁 (enforce_interlayer_adhesion_window 必须为 True)".to_string());
        }
        if !policy.enforce_delamination_safety {
            return Err(
                "非 DRAFT 档严禁关闭热弹抗层裂安全门禁 (enforce_delamination_safety 必须为 True)"
                    .to_string(),
            );
        }
        if !policy.enforce_panoramic_gates {
            return Err(
                "非 DRAFT 档严禁关闭全景 3MF v2 闭环门禁 (enforce_panoramic_gates 必须为 True)"
                    .to_string(),
            );
        }
    }
    Ok(())
}

pub fn package_audit_policy_names() -> &'static [&'static str] {
    &[
        "alligator-clip-base",
        "bicycle-fork-bracket",
        "build-plate-holder",
        "butane-canister-mods",
        "cr2032-battery-case",
        "gridfinity-screw-box",
        "jet-blower-mods",
        "mbp16-proled-case",
        "motorized-turntable",
        "pencil-case",
        "racing-seat-phone-stand",
    ]
}

pub fn package_audit_profile(package: &str) -> Result<AuditProfile, String> {
    let key = package
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(package);
    match key {
        "alligator-clip-base"
        | "bicycle-fork-bracket"
        | "build-plate-holder"
        | "motorized-turntable"
        | "pencil-case" => Ok(AuditProfile::Production),
        "butane-canister-mods"
        | "cr2032-battery-case"
        | "gridfinity-screw-box"
        | "jet-blower-mods"
        | "mbp16-proled-case"
        | "racing-seat-phone-stand" => Ok(AuditProfile::PrecisionCf),
        other => Err(format!(
            "未登记 3MF 审计策略的包 {other:?}, 已登记: {:?}",
            package_audit_policy_names()
        )),
    }
}

pub fn make_package_audit_policy(
    package: &str,
    verify_config_roundtrip: Option<bool>,
) -> Result<BambuAuditPolicy, String> {
    let key = package
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(package);
    let (prof, mut pol) = match key {
        "alligator-clip-base" => {
            let mut p = make_bambu_audit_policy(AuditProfile::Production);
            // DECISION[D-035]: 盘 2-5 为 396/484 独立盲孔整板 (单层 396-484 闭环 × ~90 层), 经主理人拍板仅豁免擦嘴计数并保留 IW_Q95 / Q>0.82*MVS 硬门禁与 S7 监控
            p.noz05_wipe_waived_plates = vec![2, 3, 4, 5];
            p.noz05_wipe_waiver_decision_id = Some("D-035".to_string());
            (AuditProfile::Production, p)
        }
        "bicycle-fork-bracket" => {
            let mut p = make_bambu_audit_policy(AuditProfile::Production);
            p.forbid_support = false;
            p.verify_config_roundtrip = true;
            (AuditProfile::Production, p)
        }
        "build-plate-holder" => {
            let mut p = make_bambu_audit_policy(AuditProfile::Production);
            p.forbid_brim = true;
            p.forbid_support = true;
            p.max_gap_infill_pct = 1.0;
            p.max_volumetric_flow_mm3s = Some(11.5);
            p.require_uniform_nozzle_speeds = true;
            p.require_variable_layer_height = true;
            p.expected_variable_layer_heights = vec![0.12];
            p.forbid_double_elephant_foot = true;
            p.forbid_precise_outer_wall = true;
            p.enforce_scarf_seam_quality = true;
            p.verify_config_roundtrip = true;
            p.forbid_bed_temp_drop = false;
            p.forbid_thin_layer_bridges = false;
            p.max_outer_wall_q_ratio = None;
            p.min_inner_wall_weld_ratio = None;
            p.max_thin_layer_aspect_w_h = None;
            p.max_thin_layer_gcode_p95_aspect_w_h = None;
            p.max_thin_layer_overwide_e_pct = None;
            p.min_scarf_active_outer_loop_pct = None;
            p.forbid_fragmented_top_surface = false;
            p.min_layer_time_s = None;
            p.forbid_mid_air_extrusion = false;
            p.enforce_machine_baseline = false;
            (AuditProfile::Production, p)
        }
        "butane-canister-mods" => {
            let mut p = make_bambu_audit_policy(AuditProfile::PrecisionCf);
            p.forbid_brim = false;
            p.max_gap_infill_pct = 0.25;
            p.max_outer_wall_q_ratio = Some(1.35);
            p.max_unhopped_outer_wall_crossings = Some(0);
            p.max_gcode_filament_changes = Some(0);
            p.seam_forbidden_zones = vec![
                SeamForbiddenZone {
                    name: "bcm_shell_12h_tri_and_lug".into(),
                    kind: "cyl_sector".into(),
                    cx_mm: Some(128.0),
                    cy_mm: Some(128.0),
                    r_min_mm: Some(33.0),
                    r_max_mm: Some(43.0),
                    z_min_mm: Some(11.0),
                    z_max_mm: Some(142.0),
                    angle_min_deg: Some(346.0),
                    angle_max_deg: Some(14.0),
                    plate_id: Some(2),
                    ..SeamForbiddenZone::default()
                },
                SeamForbiddenZone {
                    name: "bcm_shell_3h_hang_slot".into(),
                    kind: "cyl_sector".into(),
                    cx_mm: Some(128.0),
                    cy_mm: Some(128.0),
                    r_min_mm: Some(33.0),
                    r_max_mm: Some(43.0),
                    z_min_mm: Some(2.5),
                    z_max_mm: Some(9.5),
                    angle_min_deg: Some(76.0),
                    angle_max_deg: Some(104.0),
                    plate_id: Some(2),
                    ..SeamForbiddenZone::default()
                },
                SeamForbiddenZone {
                    name: "bcm_shell_9h_hang_slot".into(),
                    kind: "cyl_sector".into(),
                    cx_mm: Some(128.0),
                    cy_mm: Some(128.0),
                    r_min_mm: Some(33.0),
                    r_max_mm: Some(43.0),
                    z_min_mm: Some(2.5),
                    z_max_mm: Some(9.5),
                    angle_min_deg: Some(256.0),
                    angle_max_deg: Some(284.0),
                    plate_id: Some(2),
                    ..SeamForbiddenZone::default()
                },
            ];
            (AuditProfile::PrecisionCf, p)
        }
        "cr2032-battery-case" => {
            let mut p = make_bambu_audit_policy(AuditProfile::PrecisionCf);
            p.max_outer_wall_q_ratio = Some(2.30);
            (AuditProfile::PrecisionCf, p)
        }
        "gridfinity-screw-box" => {
            let mut p = make_bambu_audit_policy(AuditProfile::PrecisionCf);
            p.max_gap_infill_pct = 0.05;
            p.max_cf_volumetric_flow_mm3s = Some(11.5);
            p.max_outer_wall_q_ratio = Some(2.10);
            (AuditProfile::PrecisionCf, p)
        }
        "jet-blower-mods" => {
            let mut p = make_bambu_audit_policy(AuditProfile::PrecisionCf);
            p.max_outer_wall_q_ratio = Some(2.15);
            (AuditProfile::PrecisionCf, p)
        }
        "mbp16-proled-case" => {
            let mut p = make_bambu_audit_policy(AuditProfile::PrecisionCf);
            p.enforce_stock_filaments = true;
            p.forbid_brim = false;
            (AuditProfile::PrecisionCf, p)
        }
        "motorized-turntable" => (
            AuditProfile::Production,
            make_bambu_audit_policy(AuditProfile::Production),
        ),
        "pencil-case" => {
            let mut p = make_bambu_audit_policy(AuditProfile::Production);
            p.forbid_brim = false;
            (AuditProfile::Production, p)
        }
        "racing-seat-phone-stand" => {
            let mut p = make_bambu_audit_policy(AuditProfile::PrecisionCf);
            p.enforce_stock_filaments = true;
            (AuditProfile::PrecisionCf, p)
        }
        other => {
            return Err(format!(
                "未登记 3MF 审计策略的包 {other:?}, 已登记: {:?}",
                package_audit_policy_names()
            ));
        }
    };
    if let Some(rt) = verify_config_roundtrip {
        pol.verify_config_roundtrip = rt;
    }
    validate_policy_overrides(prof, &pol)?;
    Ok(pol)
}

pub fn make_universal_preflight_policy(
    allow_ironing: bool,
    forbid_brim: bool,
    forbid_support: bool,
    verify_config_roundtrip: bool,
) -> BambuAuditPolicy {
    BambuAuditPolicy {
        forbid_brim,
        forbid_support,
        max_unhopped_outer_wall_crossings: Some(0),
        max_gap_infill_pct: 1.0,
        enforce_material_volumetric_caps: true,
        enforce_stock_filaments: false,
        enforce_gui_slot_resolution: false,
        enforce_project_preset_naming: false,
        enforce_machine_baseline: false,
        require_uniform_nozzle_speeds: true,
        fail_on_slicer_warnings: true,
        forbid_shared_mesh_across_plates: true,
        forbid_orphan_object_models: true,
        enforce_plate_grid_bounds: true,
        forbid_double_elephant_foot: true,
        forbid_bed_temp_drop: true,
        forbid_precise_outer_wall: true,
        enforce_scarf_seam_quality: true,
        verify_config_roundtrip,
        enforce_3mf_interop: true,
        forbid_thin_layer_bridges: true,
        max_cf_filament_flow_ratio: Some(1.00),
        max_sticky_filament_flow_ratio: Some(0.985),
        max_verified_sticky_filament_flow_ratio: Some(1.005),
        forbid_petg_cf_sticky_combo: true,
        forbid_sticky_infill_retraction_skip: true,
        enforce_anti_buildup_budget: true,
        forbid_thick_bridges: true,
        enforce_bridge_flow_window: true,
        max_bridge_speed_mm_s: Some(15.0),
        enforce_bridge_sealing_protection: true,
        enforce_structural_slicing_strength: true,
        min_wall_loops: Some(3),
        min_perimeter_wall_mm: Some(1.20),
        min_top_shell_layers: Some(4),
        min_bottom_shell_layers: Some(4),
        min_top_shell_thickness_mm: Some(0.80),
        min_bottom_shell_thickness_mm: Some(0.80),
        allowed_structural_infill_patterns: vec![
            "gyroid".to_string(),
            "3dhoneycomb".to_string(),
            "crosshatch".to_string(),
            "honeycomb".to_string(),
        ],
        forbid_crossing_infill_patterns: true,
        min_sparse_infill_density_pct: Some(15.0),
        max_layer_height_nozzle_ratio: Some(0.75),
        enforce_nozzle_temp_fusion_floor: true,
        enforce_normal_fan_strength_cap: true,
        enforce_infill_wall_overlap_floor: true,
        enforce_3mf_mesh_structural_integrity: true,
        enforce_anti_stringing_controls: true,
        enforce_surface_finish_quality: true,
        allow_ironing,
        enforce_anti_chord_pulling: true,
        min_chord_pulling_sf: Some(1.20),
        forbid_outer_first_wall_sequence: true,
        forbid_overhang_1_4_speed_above_outer_wall: true,
        enforce_warping_thermal_shock: true,
        min_warping_sf: Some(1.20),
        enforce_tipping_stability: true,
        min_tipping_sf: Some(1.50),
        max_unbrimmed_slenderness_h_over_d: Some(4.5),
        enforce_min_layer_time_cooling: true,
        enforce_plate_layout_safety: true,
        forbid_single_color_prime_tower: true,
        enforce_dimensional_precision: true,
        enforce_cf_hardened_nozzle: true,
        enforce_safe_speed_bounds: true,
        forbid_bridge_speedup: true,
        max_spd_outer_wall_speed_mm_s: Some(60.0),
        max_spd_outer_wall_accel_mm_s2: Some(2000.0),
        max_spd_internal_mvs_ratio: Some(0.90),
        enforce_overhang_cooling_coupling: true,
        max_overhang_cantilever_for_50pct_fan: Some(0.35),
        require_detect_overhang_wall: true,
        enforce_top_surface_pattern_tree: true,
        enforce_interlayer_adhesion_window: true,
        min_ila_as_printed_ratio: Some(0.45),
        max_inner_wall_core_temp_drop_c: Some(8.0),
        enforce_delamination_safety: true,
        min_dlm_safety_factor: Some(1.35),
        enforce_panoramic_gates: true,
        enforce_vlh_curve_smoothing: true,
        max_vlh_smooth_step_ratio: VLH_SMOOTH_MAX_STEP_RATIO,
        max_vlh_smooth_step_delta_mm: VLH_SMOOTH_MAX_STEP_DELTA_04MM,
        enforce_seamless_bottom_fusion: true,
        enforce_cf_scarf_precision: true,
        enforce_heatset_insert_audit: true,
        ..BambuAuditPolicy::default()
    }
}
