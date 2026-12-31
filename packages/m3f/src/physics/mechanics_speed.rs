use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::physics::ambient::{
    AmbientEnvironment, resolve_ambient_state, solve_ambient_process_adjustments,
};
use crate::physics::ilf_buildup::{
    InitialLayerFlowParams, solve_anti_stringing_budget, solve_initial_layer_flow,
};
use crate::physics::materials::{
    BuildPlateSurfaceProfile, MaterialThermalProfile, MetalStickiness, calc_bead_weld_metrics,
    calc_rounded_rect_spacing, classify_material_metal_stickiness, get_build_plate_profile,
    get_material_profile,
};
use crate::physics::{
    GAS_CONSTANT_R, ONE_MINUS_PI_OVER_4, OVERHANG_BAKE_GAIN_K, OVERHANG_CANTILEVER_50PCT_LIMIT,
    OVERHANG_CONVECTION_CF_GAIN, OVERHANG_CONVECTION_H0_W_M2K, SCARF_NOZZLE_FLAT_WIDTH_04MM_MM,
    VLH_CF_MIN_LAYER_H_NOZZLE_RATIO, VLH_MAX_ADJACENT_STEP_RATIO,
    VLH_NEAT_MIN_LAYER_H_NOZZLE_RATIO, VLH_SCARF_MIN_CLEARANCE_CF_UM,
    VLH_SCARF_MIN_CLEARANCE_NEAT_UM, VLH_SCARF_THIN_MAX_PCT, VLH_THIN_LAYER_MAX_H_NOZZLE_RATIO,
    require_finite, round_n,
};

// ---------------------------------------------------------------------------
// Warping (WRP), Tipping (TIP), Overhang Cooling (OHC), Safe Speed (SPD),
// Chord Pulling (CHD), Multi-VLH Stack
// ---------------------------------------------------------------------------

pub fn plate_adhesion_factor(plate_id: &str) -> f64 {
    match plate_id {
        "Smooth PEI" => 1.06,
        "Engineering Plate" => 1.00,
        "Textured PEI" => 0.90,
        "Cool Plate SuperTack" => 1.25,
        "CryoGrip Pro" => 1.20,
        "Cool Plate" => 1.00,
        _ => 1.00,
    }
}

fn is_valid_brim_type_physics(s: &str) -> bool {
    matches!(
        s,
        "no_brim" | "outer_only" | "inner_only" | "outer_and_inner" | "auto_brim"
    )
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct WarpingMaterialSpec {
    pub material_key: &'static str,
    pub alpha_lin_per_k: f64,
    pub modulus_mpa: f64,
    pub t_lock_c: f64,
    pub c_aux: f64,
    pub tau_peel0_mpa: f64,
    pub t_bed_ref_c: f64,
    pub aux_fan_max_pct: f64,
    pub bed_temp_drop_max_c: f64,
    pub filament_shrink_recommended_pct: f64,
    pub filament_shrink_window_pct: (f64, f64),
    pub filament_shrink_precision_window_pct: (f64, f64),
    pub slow_down_layer_time_window_s: (f64, f64),
    pub t_collapse_min_s: f64,
    pub min_nozzle_diameter_mm: f64,
    pub min_nozzle_hrc: i32,
    pub requires_hardened_nozzle: bool,
    pub nozzle_drag_force_n: f64,
    pub bed_peel_stress_mpa: f64,
    pub winter_max_exhaust_fan_pct: f64,
}

pub const WARPING_SPECS: &[WarpingMaterialSpec] = &[
    WarpingMaterialSpec {
        material_key: "bambu_petg_cf",
        alpha_lin_per_k: 3.5e-5,
        modulus_mpa: 3800.0,
        t_lock_c: 80.0,
        c_aux: 0.85,
        tau_peel0_mpa: 0.145,
        t_bed_ref_c: 70.0,
        aux_fan_max_pct: 0.0,
        bed_temp_drop_max_c: 0.0,
        filament_shrink_recommended_pct: 99.7,
        filament_shrink_window_pct: (99.5, 100.0),
        filament_shrink_precision_window_pct: (99.5, 99.9),
        slow_down_layer_time_window_s: (4.0, 8.0),
        t_collapse_min_s: 3.0,
        min_nozzle_diameter_mm: 0.40,
        min_nozzle_hrc: 40,
        requires_hardened_nozzle: true,
        nozzle_drag_force_n: 0.45,
        bed_peel_stress_mpa: 0.20,
        winter_max_exhaust_fan_pct: 50.0,
    },
    WarpingMaterialSpec {
        material_key: "PETG-CF",
        alpha_lin_per_k: 3.5e-5,
        modulus_mpa: 3800.0,
        t_lock_c: 80.0,
        c_aux: 0.85,
        tau_peel0_mpa: 0.145,
        t_bed_ref_c: 70.0,
        aux_fan_max_pct: 0.0,
        bed_temp_drop_max_c: 0.0,
        filament_shrink_recommended_pct: 99.7,
        filament_shrink_window_pct: (99.5, 100.0),
        filament_shrink_precision_window_pct: (99.5, 99.9),
        slow_down_layer_time_window_s: (4.0, 8.0),
        t_collapse_min_s: 3.0,
        min_nozzle_diameter_mm: 0.40,
        min_nozzle_hrc: 40,
        requires_hardened_nozzle: true,
        nozzle_drag_force_n: 0.45,
        bed_peel_stress_mpa: 0.20,
        winter_max_exhaust_fan_pct: 50.0,
    },
    WarpingMaterialSpec {
        material_key: "polymaker_petg",
        alpha_lin_per_k: 7.5e-5,
        modulus_mpa: 2100.0,
        t_lock_c: 81.0,
        c_aux: 0.85,
        tau_peel0_mpa: 0.155,
        t_bed_ref_c: 70.0,
        aux_fan_max_pct: 0.0,
        bed_temp_drop_max_c: 0.0,
        filament_shrink_recommended_pct: 100.0,
        filament_shrink_window_pct: (99.4, 100.0),
        filament_shrink_precision_window_pct: (99.4, 100.0),
        slow_down_layer_time_window_s: (6.0, 10.0),
        t_collapse_min_s: 4.0,
        min_nozzle_diameter_mm: 0.20,
        min_nozzle_hrc: 0,
        requires_hardened_nozzle: false,
        nozzle_drag_force_n: 0.40,
        bed_peel_stress_mpa: 0.20,
        winter_max_exhaust_fan_pct: 50.0,
    },
    WarpingMaterialSpec {
        material_key: "PETG",
        alpha_lin_per_k: 7.5e-5,
        modulus_mpa: 2100.0,
        t_lock_c: 81.0,
        c_aux: 0.85,
        tau_peel0_mpa: 0.155,
        t_bed_ref_c: 70.0,
        aux_fan_max_pct: 0.0,
        bed_temp_drop_max_c: 0.0,
        filament_shrink_recommended_pct: 99.8,
        filament_shrink_window_pct: (99.4, 100.0),
        filament_shrink_precision_window_pct: (99.4, 100.0),
        slow_down_layer_time_window_s: (6.0, 12.0),
        t_collapse_min_s: 4.0,
        min_nozzle_diameter_mm: 0.20,
        min_nozzle_hrc: 0,
        requires_hardened_nozzle: false,
        nozzle_drag_force_n: 0.40,
        bed_peel_stress_mpa: 0.20,
        winter_max_exhaust_fan_pct: 50.0,
    },
    WarpingMaterialSpec {
        material_key: "PLA",
        alpha_lin_per_k: 6.8e-5,
        modulus_mpa: 3100.0,
        t_lock_c: 60.0,
        c_aux: 0.0,
        tau_peel0_mpa: 0.175,
        t_bed_ref_c: 55.0,
        aux_fan_max_pct: 70.0,
        bed_temp_drop_max_c: 5.0,
        filament_shrink_recommended_pct: 99.8,
        filament_shrink_window_pct: (99.5, 100.0),
        filament_shrink_precision_window_pct: (99.5, 100.0),
        slow_down_layer_time_window_s: (4.0, 8.0),
        t_collapse_min_s: 3.0,
        min_nozzle_diameter_mm: 0.20,
        min_nozzle_hrc: 0,
        requires_hardened_nozzle: false,
        nozzle_drag_force_n: 0.32,
        bed_peel_stress_mpa: 0.20,
        winter_max_exhaust_fan_pct: 100.0,
    },
    WarpingMaterialSpec {
        material_key: "PLA-CF",
        alpha_lin_per_k: 3.2e-5,
        modulus_mpa: 4200.0,
        t_lock_c: 62.0,
        c_aux: 0.40,
        tau_peel0_mpa: 0.165,
        t_bed_ref_c: 55.0,
        aux_fan_max_pct: 30.0,
        bed_temp_drop_max_c: 5.0,
        filament_shrink_recommended_pct: 99.8,
        filament_shrink_window_pct: (99.5, 100.0),
        filament_shrink_precision_window_pct: (99.5, 99.9),
        slow_down_layer_time_window_s: (6.0, 10.0),
        t_collapse_min_s: 3.5,
        min_nozzle_diameter_mm: 0.40,
        min_nozzle_hrc: 40,
        requires_hardened_nozzle: true,
        nozzle_drag_force_n: 0.45,
        bed_peel_stress_mpa: 0.20,
        winter_max_exhaust_fan_pct: 100.0,
    },
    WarpingMaterialSpec {
        material_key: "ABS",
        alpha_lin_per_k: 9.0e-5,
        modulus_mpa: 2200.0,
        t_lock_c: 105.0,
        c_aux: 1.40,
        tau_peel0_mpa: 0.120,
        t_bed_ref_c: 90.0,
        aux_fan_max_pct: 0.0,
        bed_temp_drop_max_c: 0.0,
        filament_shrink_recommended_pct: 99.4,
        filament_shrink_window_pct: (99.0, 99.8),
        filament_shrink_precision_window_pct: (99.0, 99.8),
        slow_down_layer_time_window_s: (2.0, 6.0),
        t_collapse_min_s: 3.0,
        min_nozzle_diameter_mm: 0.20,
        min_nozzle_hrc: 0,
        requires_hardened_nozzle: false,
        nozzle_drag_force_n: 0.40,
        bed_peel_stress_mpa: 0.17,
        winter_max_exhaust_fan_pct: 30.0,
    },
    WarpingMaterialSpec {
        material_key: "ASA",
        alpha_lin_per_k: 8.5e-5,
        modulus_mpa: 1920.0,
        t_lock_c: 106.0,
        c_aux: 1.40,
        tau_peel0_mpa: 0.120,
        t_bed_ref_c: 95.0,
        aux_fan_max_pct: 0.0,
        bed_temp_drop_max_c: 0.0,
        filament_shrink_recommended_pct: 99.4,
        filament_shrink_window_pct: (99.0, 99.8),
        filament_shrink_precision_window_pct: (99.0, 99.8),
        slow_down_layer_time_window_s: (5.0, 8.0),
        t_collapse_min_s: 3.0,
        min_nozzle_diameter_mm: 0.20,
        min_nozzle_hrc: 0,
        requires_hardened_nozzle: false,
        nozzle_drag_force_n: 0.40,
        bed_peel_stress_mpa: 0.17,
        winter_max_exhaust_fan_pct: 25.0,
    },
    WarpingMaterialSpec {
        material_key: "PA",
        alpha_lin_per_k: 9.5e-5,
        modulus_mpa: 1800.0,
        t_lock_c: 115.0,
        c_aux: 1.40,
        tau_peel0_mpa: 0.110,
        t_bed_ref_c: 100.0,
        aux_fan_max_pct: 0.0,
        bed_temp_drop_max_c: 0.0,
        filament_shrink_recommended_pct: 99.0,
        filament_shrink_window_pct: (98.5, 99.7),
        filament_shrink_precision_window_pct: (98.5, 99.7),
        slow_down_layer_time_window_s: (2.0, 8.0),
        t_collapse_min_s: 3.0,
        min_nozzle_diameter_mm: 0.20,
        min_nozzle_hrc: 0,
        requires_hardened_nozzle: false,
        nozzle_drag_force_n: 0.40,
        bed_peel_stress_mpa: 0.17,
        winter_max_exhaust_fan_pct: 30.0,
    },
    WarpingMaterialSpec {
        material_key: "PA-CF",
        alpha_lin_per_k: 4.2e-5,
        modulus_mpa: 5500.0,
        t_lock_c: 110.0,
        c_aux: 1.40,
        tau_peel0_mpa: 0.115,
        t_bed_ref_c: 100.0,
        aux_fan_max_pct: 0.0,
        bed_temp_drop_max_c: 0.0,
        filament_shrink_recommended_pct: 99.7,
        filament_shrink_window_pct: (99.4, 99.9),
        filament_shrink_precision_window_pct: (99.4, 99.9),
        slow_down_layer_time_window_s: (2.0, 8.0),
        t_collapse_min_s: 2.5,
        min_nozzle_diameter_mm: 0.40,
        min_nozzle_hrc: 40,
        requires_hardened_nozzle: true,
        nozzle_drag_force_n: 0.50,
        bed_peel_stress_mpa: 0.17,
        winter_max_exhaust_fan_pct: 30.0,
    },
    WarpingMaterialSpec {
        material_key: "TPU",
        alpha_lin_per_k: 12.0e-5,
        modulus_mpa: 65.0,
        t_lock_c: 35.0,
        c_aux: 0.30,
        tau_peel0_mpa: 0.160,
        t_bed_ref_c: 35.0,
        aux_fan_max_pct: 70.0,
        bed_temp_drop_max_c: 5.0,
        filament_shrink_recommended_pct: 100.0,
        filament_shrink_window_pct: (99.2, 100.0),
        filament_shrink_precision_window_pct: (99.2, 100.0),
        slow_down_layer_time_window_s: (6.0, 10.0),
        t_collapse_min_s: 4.0,
        min_nozzle_diameter_mm: 0.40,
        min_nozzle_hrc: 0,
        requires_hardened_nozzle: false,
        nozzle_drag_force_n: 0.35,
        bed_peel_stress_mpa: 0.22,
        winter_max_exhaust_fan_pct: 100.0,
    },
];

pub fn get_warping_material_spec(material_id: &str) -> Result<WarpingMaterialSpec, String> {
    let raw = material_id.trim();
    if raw.is_empty() {
        return Err("material_id 不能为空".into());
    }
    if let Some(s) = WARPING_SPECS.iter().find(|s| s.material_key == raw) {
        return Ok(*s);
    }
    let mat = get_material_profile(raw)?;
    if let Some(ref bk) = mat.brand_key
        && let Some(s) = WARPING_SPECS.iter().find(|s| s.material_key == bk.as_str())
    {
        return Ok(*s);
    }
    if let Some(s) = WARPING_SPECS
        .iter()
        .find(|s| s.material_key == mat.material_id.as_str())
    {
        return Ok(*s);
    }
    Err(format!("未标定的翘边/防堵材质: {material_id:?}"))
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct OverhangCoolingSpec {
    pub material_key: &'static str,
    pub cooling_class: &'static str,
    pub specific_heat_j_kgk: f64,
    pub thermal_conductivity_w_mk: f64,
    pub t_solid_c: f64,
    pub t_chamber_ref_c: f64,
    pub t_collapse_s: f64,
    pub overhang_fan_threshold_recommended: &'static str,
    pub overhang_fan_threshold_max_pct: f64,
    pub overhang_fan_speed_recommended_pct: i32,
    pub overhang_fan_speed_window_pct: (i32, i32),
    pub normal_fan_min_ref_pct: i32,
    pub min_cooling_sf: f64,
}

pub const OVERHANG_COOLING_SPECS: &[OverhangCoolingSpec] = &[
    OverhangCoolingSpec {
        material_key: "bambu_petg_cf",
        cooling_class: "I_rigid_curl_sensitive",
        specific_heat_j_kgk: 1220.0,
        thermal_conductivity_w_mk: 0.35,
        t_solid_c: 80.0,
        t_chamber_ref_c: 34.8,
        t_collapse_s: 3.0,
        overhang_fan_threshold_recommended: "25%",
        overhang_fan_threshold_max_pct: 25.0,
        overhang_fan_speed_recommended_pct: 90,
        overhang_fan_speed_window_pct: (80, 100),
        normal_fan_min_ref_pct: 15,
        min_cooling_sf: 1.00,
    },
    OverhangCoolingSpec {
        material_key: "PETG-CF",
        cooling_class: "I_rigid_curl_sensitive",
        specific_heat_j_kgk: 1220.0,
        thermal_conductivity_w_mk: 0.35,
        t_solid_c: 80.0,
        t_chamber_ref_c: 34.8,
        t_collapse_s: 3.0,
        overhang_fan_threshold_recommended: "25%",
        overhang_fan_threshold_max_pct: 25.0,
        overhang_fan_speed_recommended_pct: 90,
        overhang_fan_speed_window_pct: (80, 100),
        normal_fan_min_ref_pct: 15,
        min_cooling_sf: 1.00,
    },
    OverhangCoolingSpec {
        material_key: "polymaker_petg",
        cooling_class: "I_rigid_curl_sensitive",
        specific_heat_j_kgk: 1300.0,
        thermal_conductivity_w_mk: 0.20,
        t_solid_c: 81.0,
        t_chamber_ref_c: 34.8,
        t_collapse_s: 4.0,
        overhang_fan_threshold_recommended: "25%",
        overhang_fan_threshold_max_pct: 25.0,
        overhang_fan_speed_recommended_pct: 80,
        overhang_fan_speed_window_pct: (75, 100),
        normal_fan_min_ref_pct: 25,
        min_cooling_sf: 1.00,
    },
    OverhangCoolingSpec {
        material_key: "PETG",
        cooling_class: "I_rigid_curl_sensitive",
        specific_heat_j_kgk: 1300.0,
        thermal_conductivity_w_mk: 0.20,
        t_solid_c: 78.0,
        t_chamber_ref_c: 34.8,
        t_collapse_s: 4.0,
        overhang_fan_threshold_recommended: "25%",
        overhang_fan_threshold_max_pct: 25.0,
        overhang_fan_speed_recommended_pct: 80,
        overhang_fan_speed_window_pct: (75, 100),
        normal_fan_min_ref_pct: 25,
        min_cooling_sf: 1.00,
    },
    OverhangCoolingSpec {
        material_key: "PLA",
        cooling_class: "I_rigid_curl_sensitive",
        specific_heat_j_kgk: 1800.0,
        thermal_conductivity_w_mk: 0.13,
        t_solid_c: 60.0,
        t_chamber_ref_c: 30.0,
        t_collapse_s: 3.0,
        overhang_fan_threshold_recommended: "25%",
        overhang_fan_threshold_max_pct: 25.0,
        overhang_fan_speed_recommended_pct: 100,
        overhang_fan_speed_window_pct: (80, 100),
        normal_fan_min_ref_pct: 60,
        min_cooling_sf: 0.65,
    },
    OverhangCoolingSpec {
        material_key: "PLA-CF",
        cooling_class: "I_rigid_curl_sensitive",
        specific_heat_j_kgk: 1650.0,
        thermal_conductivity_w_mk: 0.30,
        t_solid_c: 62.0,
        t_chamber_ref_c: 30.0,
        t_collapse_s: 3.5,
        overhang_fan_threshold_recommended: "25%",
        overhang_fan_threshold_max_pct: 25.0,
        overhang_fan_speed_recommended_pct: 100,
        overhang_fan_speed_window_pct: (80, 100),
        normal_fan_min_ref_pct: 60,
        min_cooling_sf: 0.65,
    },
    OverhangCoolingSpec {
        material_key: "ABS",
        cooling_class: "II_high_shrink_wrp_guarded",
        specific_heat_j_kgk: 1420.0,
        thermal_conductivity_w_mk: 0.18,
        t_solid_c: 105.0,
        t_chamber_ref_c: 45.0,
        t_collapse_s: 3.0,
        overhang_fan_threshold_recommended: "50%",
        overhang_fan_threshold_max_pct: 50.0,
        overhang_fan_speed_recommended_pct: 55,
        overhang_fan_speed_window_pct: (40, 70),
        normal_fan_min_ref_pct: 0,
        min_cooling_sf: 0.60,
    },
    OverhangCoolingSpec {
        material_key: "ASA",
        cooling_class: "II_high_shrink_wrp_guarded",
        specific_heat_j_kgk: 1400.0,
        thermal_conductivity_w_mk: 0.18,
        t_solid_c: 106.0,
        t_chamber_ref_c: 48.0,
        t_collapse_s: 3.0,
        overhang_fan_threshold_recommended: "50%",
        overhang_fan_threshold_max_pct: 50.0,
        overhang_fan_speed_recommended_pct: 50,
        overhang_fan_speed_window_pct: (35, 65),
        normal_fan_min_ref_pct: 0,
        min_cooling_sf: 0.60,
    },
    OverhangCoolingSpec {
        material_key: "PA",
        cooling_class: "II_high_shrink_wrp_guarded",
        specific_heat_j_kgk: 1700.0,
        thermal_conductivity_w_mk: 0.25,
        t_solid_c: 115.0,
        t_chamber_ref_c: 50.0,
        t_collapse_s: 3.0,
        overhang_fan_threshold_recommended: "50%",
        overhang_fan_threshold_max_pct: 50.0,
        overhang_fan_speed_recommended_pct: 40,
        overhang_fan_speed_window_pct: (30, 60),
        normal_fan_min_ref_pct: 0,
        min_cooling_sf: 0.60,
    },
    OverhangCoolingSpec {
        material_key: "PA-CF",
        cooling_class: "II_high_shrink_wrp_guarded",
        specific_heat_j_kgk: 1520.0,
        thermal_conductivity_w_mk: 0.40,
        t_solid_c: 110.0,
        t_chamber_ref_c: 50.0,
        t_collapse_s: 2.5,
        overhang_fan_threshold_recommended: "50%",
        overhang_fan_threshold_max_pct: 50.0,
        overhang_fan_speed_recommended_pct: 55,
        overhang_fan_speed_window_pct: (40, 65),
        normal_fan_min_ref_pct: 0,
        min_cooling_sf: 0.60,
    },
    OverhangCoolingSpec {
        material_key: "TPU",
        cooling_class: "III_elastomer_exception",
        specific_heat_j_kgk: 1500.0,
        thermal_conductivity_w_mk: 0.19,
        t_solid_c: 115.0,
        t_chamber_ref_c: 30.0,
        t_collapse_s: 4.0,
        overhang_fan_threshold_recommended: "95%",
        overhang_fan_threshold_max_pct: 95.0,
        overhang_fan_speed_recommended_pct: 100,
        overhang_fan_speed_window_pct: (70, 100),
        normal_fan_min_ref_pct: 30,
        min_cooling_sf: 1.00,
    },
];

pub fn get_overhang_cooling_spec(material_id: &str) -> Result<OverhangCoolingSpec, String> {
    let raw = material_id.trim();
    if raw.is_empty() {
        return Err("material_id 不能为空".into());
    }
    if let Some(s) = OVERHANG_COOLING_SPECS
        .iter()
        .find(|s| s.material_key == raw)
    {
        return Ok(*s);
    }
    let mat = get_material_profile(raw)?;
    if let Some(ref bk) = mat.brand_key
        && let Some(s) = OVERHANG_COOLING_SPECS
            .iter()
            .find(|s| s.material_key == bk.as_str())
    {
        return Ok(*s);
    }
    if let Some(s) = OVERHANG_COOLING_SPECS
        .iter()
        .find(|s| s.material_key == mat.material_id.as_str())
    {
        return Ok(*s);
    }
    Err(format!("未标定的悬垂冷却耦合材质: {material_id:?}"))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverhangCoolingBudget {
    pub material_id: String,
    pub material_key: String,
    pub cooling_class: String,
    pub overhang_angle_deg: f64,
    pub layer_height_mm: f64,
    pub outer_wall_line_width_mm: f64,
    pub cantilever_ratio: f64,
    pub bead_area_mm2: f64,
    pub exposed_perimeter_mm: f64,
    pub characteristic_length_mm: f64,
    pub nozzle_temp_c: f64,
    pub t_solid_c: f64,
    pub chamber_temp_c: f64,
    pub ln_thermal_factor: f64,
    pub nozzle_flat_width_mm: f64,
    pub overhang_speed_mm_s: f64,
    pub outer_wall_speed_mm_s: f64,
    pub dwell_time_s: f64,
    pub dwell_ratio_vs_outer_wall: f64,
    pub bake_penalty_factor: f64,
    pub normal_fan_speed_pct: f64,
    pub overhang_fan_speed_pct: f64,
    pub h_normal_w_m2k: f64,
    pub h_overhang_w_m2k: f64,
    pub cooling_boost_ratio: f64,
    pub biot_number: f64,
    pub lumped_valid: bool,
    pub t_solid_normal_fan_s: f64,
    pub t_solid_overhang_fan_s: f64,
    pub t_eff_overhang_s: f64,
    pub t_collapse_s: f64,
    pub cooling_safety_factor: f64,
    pub min_cooling_sf: f64,
    pub min_required_fan_speed_pct: f64,
    pub recommended_overhang_fan_threshold: String,
    pub max_allowed_overhang_fan_threshold_pct: f64,
    pub recommended_overhang_fan_speed_pct: i32,
    pub overhang_fan_speed_window_pct: (i32, i32),
    pub passed: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn solve_overhang_cooling_coupling(
    material_id: &str,
    overhang_angle_deg: f64,
    layer_height_mm: f64,
    outer_wall_line_width_mm: f64,
    overhang_speed_mm_s: f64,
    outer_wall_speed_mm_s: f64,
    nozzle_diameter_mm: f64,
    nozzle_temp_c: Option<f64>,
    overhang_fan_speed_pct: Option<f64>,
    normal_fan_speed_pct: Option<f64>,
    ambient: Option<&AmbientEnvironment>,
) -> Result<OverhangCoolingBudget, String> {
    let alpha_deg = require_finite("overhang_angle_deg", overhang_angle_deg)?;
    let h_mm = require_finite("layer_height_mm", layer_height_mm)?;
    let w_mm = require_finite("outer_wall_line_width_mm", outer_wall_line_width_mm)?;
    let v_oh = require_finite("overhang_speed_mm_s", overhang_speed_mm_s)?;
    let v_ow = require_finite("outer_wall_speed_mm_s", outer_wall_speed_mm_s)?;
    let d_n = require_finite("nozzle_diameter_mm", nozzle_diameter_mm)?;
    if !(alpha_deg > 0.0 && alpha_deg <= 85.0) {
        return Err(format!("overhang_angle_deg={alpha_deg} 必须落入 (0, 85]°"));
    }
    if h_mm <= 0.0 || w_mm <= 0.0 || v_oh <= 0.0 || v_ow <= 0.0 || d_n <= 0.0 {
        return Err(
            "layer_height_mm / outer_wall_line_width_mm / speed / nozzle_diameter_mm 必须严格 > 0"
                .into(),
        );
    }
    if w_mm <= h_mm + 1e-9 {
        return Err(format!(
            "outer_wall_line_width_mm={w_mm} 必须严格 > layer_height_mm={h_mm}"
        ));
    }

    let spec = get_overhang_cooling_spec(material_id)?;
    let mat = get_material_profile(material_id)?;
    let warp_spec = get_warping_material_spec(material_id)?;

    let t_noz = match nozzle_temp_c {
        Some(v) => require_finite("nozzle_temp_c", v)?,
        None => mat.recommended_temp_c,
    };
    if !(100.0..=450.0).contains(&t_noz) {
        return Err(format!("nozzle_temp_c={t_noz} 越出 [100.0, 450.0] °C"));
    }
    let f_oh = match overhang_fan_speed_pct {
        Some(v) => require_finite("overhang_fan_speed_pct", v)?,
        None => f64::from(spec.overhang_fan_speed_recommended_pct),
    };
    let f_norm = match normal_fan_speed_pct {
        Some(v) => require_finite("normal_fan_speed_pct", v)?,
        None => f64::from(spec.normal_fan_min_ref_pct),
    };
    if !(0.0..=100.0).contains(&f_oh) || !(0.0..=100.0).contains(&f_norm) {
        return Err(format!(
            "风速百分比越出 [0, 100]%: overhang={f_oh}, normal={f_norm}"
        ));
    }

    let amb_nom = resolve_ambient_state(None, warp_spec.t_bed_ref_c)?;
    let amb_cur = resolve_ambient_state(ambient, warp_spec.t_bed_ref_c)?;
    let t_ch_raw = spec.t_chamber_ref_c + (amb_cur.t_chamber_c - amb_nom.t_chamber_c);
    let t_ch = t_ch_raw.min(spec.t_solid_c - 5.0);
    if t_noz <= spec.t_solid_c + 1.0 {
        return Err(format!(
            "nozzle_temp_c={t_noz} 必须高于材料凝固温 t_solid_c={}",
            spec.t_solid_c
        ));
    }

    let alpha_rad = alpha_deg.to_radians();
    let phi_oh = (h_mm * alpha_rad.tan()) / w_mm;
    let a_bead_mm2 = (w_mm - h_mm) * h_mm + std::f64::consts::FRAC_PI_4 * h_mm * h_mm;
    let p_exp_mm = (w_mm - h_mm) * (1.0 + phi_oh.min(1.0)) + std::f64::consts::PI * h_mm;
    let l_char_mm = a_bead_mm2 / p_exp_mm;

    let h_eff = |fan_pct: f64| -> f64 {
        OVERHANG_CONVECTION_H0_W_M2K
            * (1.0 + OVERHANG_CONVECTION_CF_GAIN * (fan_pct / 100.0).powf(0.8))
    };
    let h_norm = h_eff(f_norm);
    let h_oh = h_eff(f_oh);
    let r_cool = h_oh / h_norm.max(1e-9);
    let bi_oh = (h_oh * (l_char_mm * 1e-3)) / spec.thermal_conductivity_w_mk;

    let rho_kg_m3 = mat.solid_density_g_cm3 * 1000.0;
    let ln_fac = ((t_noz - t_ch) / (spec.t_solid_c - t_ch)).ln();
    let cap_per_p =
        (rho_kg_m3 * spec.specific_heat_j_kgk * (a_bead_mm2 * 1e-6)) / (p_exp_mm * 1e-3);
    let t_solid_norm = (cap_per_p / h_norm) * ln_fac;
    let t_solid_oh = (cap_per_p / h_oh) * ln_fac;

    let d_flat = SCARF_NOZZLE_FLAT_WIDTH_04MM_MM * (d_n / 0.40);
    let t_dwell = d_flat / v_oh;
    let t_dwell_ref = d_flat / v_ow;
    let r_dwell = v_ow / v_oh;
    let eta_bake = 1.0 + OVERHANG_BAKE_GAIN_K * ((t_dwell / t_dwell_ref.max(1e-9)) - 1.0).max(0.0);

    let t_eff_oh = t_solid_oh * eta_bake * (1.0 + phi_oh * phi_oh);
    let sf_cool = spec.t_collapse_s / t_eff_oh.max(1e-9);
    let h_req = (cap_per_p * ln_fac * eta_bake * (1.0 + phi_oh * phi_oh)) / spec.t_collapse_s;
    let f_min_req = if h_req <= OVERHANG_CONVECTION_H0_W_M2K {
        0.0
    } else {
        let ratio_h = (h_req / OVERHANG_CONVECTION_H0_W_M2K - 1.0) / OVERHANG_CONVECTION_CF_GAIN;
        (100.0 * ratio_h.max(0.0).powf(1.25)).min(100.0)
    };

    let rec_thr = if spec.cooling_class == "I_rigid_curl_sensitive" {
        if phi_oh >= OVERHANG_CANTILEVER_50PCT_LIMIT - 1e-6 {
            "25%"
        } else {
            "50%"
        }
    } else {
        spec.overhang_fan_threshold_recommended
    };

    let (win_lo, win_hi) = spec.overhang_fan_speed_window_pct;
    let passed = bi_oh < 0.1
        && sf_cool >= spec.min_cooling_sf - 1e-6
        && (f64::from(win_lo) - 1e-6 <= f_oh && f_oh <= f64::from(win_hi) + 1e-6)
        && f_oh >= f_norm - 1e-6;

    Ok(OverhangCoolingBudget {
        material_id: material_id.to_string(),
        material_key: spec.material_key.to_string(),
        cooling_class: spec.cooling_class.to_string(),
        overhang_angle_deg: round_n(alpha_deg, 3),
        layer_height_mm: round_n(h_mm, 4),
        outer_wall_line_width_mm: round_n(w_mm, 4),
        cantilever_ratio: round_n(phi_oh, 4),
        bead_area_mm2: round_n(a_bead_mm2, 6),
        exposed_perimeter_mm: round_n(p_exp_mm, 4),
        characteristic_length_mm: round_n(l_char_mm, 5),
        nozzle_temp_c: round_n(t_noz, 2),
        t_solid_c: round_n(spec.t_solid_c, 2),
        chamber_temp_c: round_n(t_ch, 2),
        ln_thermal_factor: round_n(ln_fac, 4),
        nozzle_flat_width_mm: round_n(d_flat, 4),
        overhang_speed_mm_s: round_n(v_oh, 2),
        outer_wall_speed_mm_s: round_n(v_ow, 2),
        dwell_time_s: round_n(t_dwell, 5),
        dwell_ratio_vs_outer_wall: round_n(r_dwell, 4),
        bake_penalty_factor: round_n(eta_bake, 4),
        normal_fan_speed_pct: round_n(f_norm, 2),
        overhang_fan_speed_pct: round_n(f_oh, 2),
        h_normal_w_m2k: round_n(h_norm, 3),
        h_overhang_w_m2k: round_n(h_oh, 3),
        cooling_boost_ratio: round_n(r_cool, 4),
        biot_number: round_n(bi_oh, 5),
        lumped_valid: bi_oh < 0.1,
        t_solid_normal_fan_s: round_n(t_solid_norm, 4),
        t_solid_overhang_fan_s: round_n(t_solid_oh, 4),
        t_eff_overhang_s: round_n(t_eff_oh, 4),
        t_collapse_s: round_n(spec.t_collapse_s, 3),
        cooling_safety_factor: round_n(sf_cool, 4),
        min_cooling_sf: round_n(spec.min_cooling_sf, 3),
        min_required_fan_speed_pct: round_n(f_min_req, 2),
        recommended_overhang_fan_threshold: rec_thr.to_string(),
        max_allowed_overhang_fan_threshold_pct: spec.overhang_fan_threshold_max_pct,
        recommended_overhang_fan_speed_pct: spec.overhang_fan_speed_recommended_pct,
        overhang_fan_speed_window_pct: spec.overhang_fan_speed_window_pct,
        passed,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WarpingRiskReport {
    pub material_id: String,
    pub material_key: String,
    pub bed_type: String,
    pub footprint_diag_mm: f64,
    pub height_mm: f64,
    pub corner_radius_mm: f64,
    pub chamber_temp_c: f64,
    pub bed_temp_init_c: f64,
    pub bed_temp_cruise_c: f64,
    pub bed_temp_drop_c: f64,
    pub aux_fan_pct: f64,
    pub exhaust_fan_pct: f64,
    pub brim_type: String,
    pub brim_width_mm: f64,
    pub brim_object_gap_mm: f64,
    pub thermal_strain: f64,
    pub peel_force_n_per_mm: f64,
    pub resist_force_n_per_mm: f64,
    pub k_corner: f64,
    pub k_aux: f64,
    pub k_drop: f64,
    pub eta_brim: f64,
    pub safety_factor: f64,
    pub status: String,
}

#[allow(clippy::too_many_arguments)]
pub fn solve_warping_risk_budget(
    material_id: &str,
    bed_type: &str,
    footprint_diag_mm: f64,
    height_mm: f64,
    corner_radius_mm: f64,
    wall_loops: usize,
    infill_density: f64,
    aux_fan_pct: f64,
    exhaust_fan_pct: f64,
    bed_temp_init_c: Option<f64>,
    bed_temp_cruise_c: Option<f64>,
    brim_type: &str,
    brim_width_mm: f64,
    brim_object_gap_mm: f64,
    ambient: Option<&AmbientEnvironment>,
) -> Result<WarpingRiskReport, String> {
    let spec = get_warping_material_spec(material_id)?;
    let plate = get_build_plate_profile(bed_type)?;

    let l_diag = require_finite("footprint_diag_mm", footprint_diag_mm)?;
    let h_mm = require_finite("height_mm", height_mm)?;
    let r_c = require_finite("corner_radius_mm", corner_radius_mm)?;
    let rho_inf = require_finite("infill_density", infill_density)?;
    let aux_f = require_finite("aux_fan_pct", aux_fan_pct)?;
    let exh_f = require_finite("exhaust_fan_pct", exhaust_fan_pct)?;
    let b_w = require_finite("brim_width_mm", brim_width_mm)?;
    let b_gap = require_finite("brim_object_gap_mm", brim_object_gap_mm)?;
    if wall_loops < 1 {
        return Err(format!("wall_loops 必须 >= 1, 收到 {wall_loops}"));
    }
    if l_diag <= 0.0 || h_mm <= 0.0 {
        return Err("footprint_diag_mm 与 height_mm 必须严格 > 0".into());
    }
    if r_c < 0.0 || b_w < 0.0 || b_gap < 0.0 {
        return Err("corner_radius_mm/brim_width_mm/brim_object_gap_mm 不能为负".into());
    }
    if !(0.0..=1.0).contains(&rho_inf) {
        return Err(format!("infill_density={rho_inf} 越出 [0, 1]"));
    }
    if !(0.0..=100.0).contains(&aux_f) || !(0.0..=100.0).contains(&exh_f) {
        return Err("aux_fan_pct / exhaust_fan_pct 越出 [0, 100]%".into());
    }

    let t_init = match bed_temp_init_c {
        Some(v) => require_finite("bed_temp_init_c", v)?,
        None => spec.t_bed_ref_c,
    };
    let t_cruise = match bed_temp_cruise_c {
        Some(v) => require_finite("bed_temp_cruise_c", v)?,
        None => t_init,
    };
    if !(0.0..=150.0).contains(&t_init) || !(0.0..=150.0).contains(&t_cruise) {
        return Err("bed_temp 越出 [0, 150]°C".into());
    }

    let brim_norm = if brim_type.trim().is_empty() {
        "no_brim".to_string()
    } else {
        brim_type.trim().to_ascii_lowercase()
    };
    if !is_valid_brim_type_physics(&brim_norm) {
        return Err(format!("不支持的 brim_type={brim_type:?}"));
    }

    let amb_state = resolve_ambient_state(ambient, t_cruise)?;
    let t_ch = if ambient.and_then(|a| a.chamber_temp_c).is_some() {
        amb_state.t_chamber_c
    } else {
        let eta_eff = 0.42 - 0.17 * (exh_f / 100.0);
        amb_state.t_ambient_c + eta_eff * (t_cruise - amb_state.t_ambient_c).max(0.0)
    };

    let eps_th = spec.alpha_lin_per_k * (spec.t_lock_c - t_ch).max(0.0);
    let phi_sol = (0.25 + 0.04 * (wall_loops as f64) + 0.50 * rho_inf).min(1.0);
    let f_peel_0 = 0.68e-3
        * spec.modulus_mpa
        * eps_th
        * h_mm.min(20.0)
        * (l_diag / 100.0).powf(0.65)
        * (phi_sol / 0.40).powf(0.35);
    let k_corner = 1.0 + 0.45 * (-r_c / 3.0).exp();
    let k_aux = 1.0 + spec.c_aux * (aux_f / 100.0).powf(1.2);
    let bed_drop = (t_init - t_cruise).max(0.0);
    let k_drop = 1.0 + 0.045 * bed_drop;
    let f_peel = f_peel_0 * k_corner * k_aux * k_drop;

    let eta_plate = plate_adhesion_factor(plate.plate_id);
    let phi_t_bed = (1.0 + 0.015 * (t_cruise - spec.t_bed_ref_c)).clamp(0.30, 1.15);
    let eta_brim = if matches!(brim_norm.as_str(), "outer_only" | "outer_and_inner") && b_w > 0.0 {
        0.45 * b_w.min(10.0) * (-(b_gap - 0.10).max(0.0) / 0.15).exp()
    } else {
        0.0
    };
    let f_resist = spec.tau_peel0_mpa * eta_plate * phi_t_bed * (2.0 + eta_brim);

    let sf = if f_peel > 1e-12 {
        f_resist / f_peel
    } else {
        99.0
    };
    let status = if sf < 1.00 - 1e-9 {
        "WARP_RISK_FAIL"
    } else if sf < 1.35 - 1e-9 {
        "MARGINAL_WARN"
    } else {
        "SAFE"
    };

    Ok(WarpingRiskReport {
        material_id: material_id.to_string(),
        material_key: spec.material_key.to_string(),
        bed_type: plate.plate_id.to_string(),
        footprint_diag_mm: round_n(l_diag, 3),
        height_mm: round_n(h_mm, 3),
        corner_radius_mm: round_n(r_c, 3),
        chamber_temp_c: round_n(t_ch, 3),
        bed_temp_init_c: round_n(t_init, 2),
        bed_temp_cruise_c: round_n(t_cruise, 2),
        bed_temp_drop_c: round_n(bed_drop, 2),
        aux_fan_pct: round_n(aux_f, 2),
        exhaust_fan_pct: round_n(exh_f, 2),
        brim_type: brim_norm,
        brim_width_mm: round_n(b_w, 3),
        brim_object_gap_mm: round_n(b_gap, 3),
        thermal_strain: round_n(eps_th, 7),
        peel_force_n_per_mm: round_n(f_peel, 6),
        resist_force_n_per_mm: round_n(f_resist, 6),
        k_corner: round_n(k_corner, 4),
        k_aux: round_n(k_aux, 4),
        k_drop: round_n(k_drop, 4),
        eta_brim: round_n(eta_brim, 4),
        safety_factor: round_n(sf, 4),
        status: status.to_string(),
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TippingStabilityReport {
    pub material_id: String,
    pub material_key: String,
    pub bed_type: String,
    pub height_mm: f64,
    pub bed_contact_area_mm2: f64,
    pub bed_d_eq_mm: f64,
    pub slenderness_h_over_d_eq: f64,
    pub r_base_mm: f64,
    pub centroid_z_mm: f64,
    pub centroid_overhang_margin_mm: f64,
    pub brim_type: String,
    pub brim_width_mm: f64,
    pub brim_object_gap_mm: f64,
    pub eta_gap: f64,
    pub overturn_moment_n_mm: f64,
    pub resist_moment_n_mm: f64,
    pub m_grav_n_mm: f64,
    pub m_bed_n_mm: f64,
    pub m_brim_n_mm: f64,
    pub safety_factor: f64,
    pub recommended_brim_width_mm: f64,
    pub status: String,
}

#[allow(clippy::too_many_arguments)]
pub fn solve_tipping_stability_margin(
    height_mm: f64,
    bed_contact_area_mm2: f64,
    material_id: &str,
    bed_type: &str,
    bed_min_width_mm: Option<f64>,
    volume_mm3: Option<f64>,
    centroid_z_mm: Option<f64>,
    centroid_overhang_margin_mm: f64,
    fill_factor: f64,
    print_speed_mm_s: f64,
    xy_accel_mm_s2: f64,
    z_hop_mm: f64,
    machine_kinematics: &str,
    brim_type: &str,
    brim_width_mm: f64,
    brim_object_gap_mm: f64,
    target_sf: f64,
) -> Result<TippingStabilityReport, String> {
    let spec = get_warping_material_spec(material_id)?;
    let mat = get_material_profile(material_id)?;
    let plate = get_build_plate_profile(bed_type)?;

    let h_mm = require_finite("height_mm", height_mm)?;
    let a_bed = require_finite("bed_contact_area_mm2", bed_contact_area_mm2)?;
    let e_cg = require_finite("centroid_overhang_margin_mm", centroid_overhang_margin_mm)?;
    let eta_fill = require_finite("fill_factor", fill_factor)?;
    let v_spd = require_finite("print_speed_mm_s", print_speed_mm_s)?;
    let a_xy = require_finite("xy_accel_mm_s2", xy_accel_mm_s2)?;
    let z_hop = require_finite("z_hop_mm", z_hop_mm)?;
    let b_w = require_finite("brim_width_mm", brim_width_mm)?;
    let b_gap = require_finite("brim_object_gap_mm", brim_object_gap_mm)?;
    let t_sf = require_finite("target_sf", target_sf)?;

    if h_mm <= 0.0 || a_bed <= 0.0 || v_spd <= 0.0 || a_xy <= 0.0 || t_sf <= 0.0 {
        return Err("height_mm/bed_contact_area_mm2/speed/accel/target_sf 必须严格 > 0".into());
    }
    if !(eta_fill > 0.0 && eta_fill <= 1.0) {
        return Err(format!("fill_factor={eta_fill} 越出 (0, 1]"));
    }
    if z_hop < 0.0 || b_w < 0.0 || b_gap < 0.0 || e_cg < 0.0 {
        return Err("z_hop_mm/brim/centroid_overhang_margin_mm 不能为负".into());
    }
    let kin_norm = match machine_kinematics.trim().to_ascii_lowercase().as_str() {
        "corexy" => "corexy",
        "bed_slinger" | "bedslinger" => "bed_slinger",
        "delta" => "delta",
        _ => {
            return Err(format!(
                "不支持的 machine_kinematics={machine_kinematics:?}"
            ));
        }
    };
    let brim_norm = if brim_type.trim().is_empty() {
        "no_brim".to_string()
    } else {
        brim_type.trim().to_ascii_lowercase()
    };
    if !is_valid_brim_type_physics(&brim_norm) {
        return Err(format!("不支持的 brim_type={brim_type:?}"));
    }

    let d_eq = (4.0 * a_bed / std::f64::consts::PI).sqrt();
    let b_min = match bed_min_width_mm {
        Some(v) => {
            let fv = require_finite("bed_min_width_mm", v)?;
            if fv <= 0.0 {
                return Err(format!("bed_min_width_mm={fv} 必须 > 0"));
            }
            fv
        }
        None => d_eq,
    };
    let vol = match volume_mm3 {
        Some(v) => {
            let fv = require_finite("volume_mm3", v)?;
            if fv <= 0.0 {
                return Err(format!("volume_mm3={fv} 必须 > 0"));
            }
            fv
        }
        None => a_bed * h_mm * 0.60,
    };
    let z_cg = match centroid_z_mm {
        Some(v) => {
            let fv = require_finite("centroid_z_mm", v)?;
            if fv <= 0.0 || fv > h_mm + 1e-6 {
                return Err(format!("centroid_z_mm={fv} 越出 (0, {h_mm}]"));
            }
            fv
        }
        None => 0.5 * h_mm,
    };

    let slenderness = h_mm / d_eq;
    let r_base = 0.5 * d_eq.min(b_min);
    let mass_kg = mat.solid_density_g_cm3 * vol * eta_fill * 1e-6;
    let a_eff_m_s2 = (if kin_norm == "corexy" || kin_norm == "delta" {
        0.08
    } else {
        1.0
    }) * (a_xy * 1e-3);
    let f_noz = spec.nozzle_drag_force_n
        * (v_spd / 60.0).powf(0.35)
        * (if z_hop <= 0.0 { 1.75 } else { 1.0 });
    let m_overturn = f_noz * h_mm + (mass_kg * a_eff_m_s2) * z_cg + (mass_kg * 9.81) * e_cg;

    let eta_plate = plate_adhesion_factor(plate.plate_id);
    let sigma_bed = spec.bed_peel_stress_mpa * eta_plate;
    let p_tens = 0.5 * std::f64::consts::PI * d_eq;
    let m_grav = if e_cg <= 1e-9 {
        mass_kg * 9.81 * r_base
    } else {
        0.0
    };
    let m_bed = sigma_bed * (0.5 * a_bed).min(2.5 * p_tens) * (1.25 * r_base);

    let brim_moment = |bt: &str, bw: f64, bg: f64| -> (f64, f64) {
        if !matches!(bt, "outer_only" | "outer_and_inner") || bw <= 0.0 {
            return (0.0, 0.0);
        }
        let eg = if bg <= 0.10 {
            1.0
        } else {
            (-(bg - 0.10) / 0.12).exp()
        };
        let mb = eg * (0.70 * sigma_bed) * (p_tens * bw) * (1.5 * r_base + 0.5 * bw);
        (eg, mb)
    };

    let (eta_gap, m_brim) = brim_moment(&brim_norm, b_w, b_gap);
    let m_resist = m_grav + m_bed + m_brim;
    let mut sf = if m_overturn > 1e-12 {
        m_resist / m_overturn
    } else {
        99.0
    };

    let eff_brim_support =
        if matches!(brim_norm.as_str(), "outer_only" | "outer_and_inner") && b_gap <= 0.20 {
            b_w
        } else {
            0.0
        };
    let cg_out_of_base = e_cg > eff_brim_support.max(2.0) + 1e-6;
    if cg_out_of_base {
        sf = sf.min(0.99);
    }

    let rec_w = if sf >= t_sf - 1e-9 && !cg_out_of_base {
        0.0
    } else {
        let rec_gap = b_gap.min(0.15);
        let mut lo_w = e_cg.clamp(5.0, 10.0);
        let mut hi_w = e_cg.max(10.0);
        let (_, mb_lo) = brim_moment("outer_only", lo_w, rec_gap);
        if lo_w >= e_cg - 1e-6 && (m_grav + m_bed + mb_lo) / m_overturn.max(1e-12) >= t_sf {
            lo_w
        } else {
            for _ in 0..24 {
                let mid = 0.5 * (lo_w + hi_w);
                let (_, mb_m) = brim_moment("outer_only", mid, rec_gap);
                if mid >= e_cg - 1e-6 && (m_grav + m_bed + mb_m) / m_overturn.max(1e-12) >= t_sf {
                    hi_w = mid;
                } else {
                    lo_w = mid;
                }
            }
            hi_w
        }
    };

    let status = if cg_out_of_base || sf < 1.20 - 1e-9 {
        "TIP_RISK_FAIL"
    } else if sf < 1.50 - 1e-9 {
        "MARGINAL_WARN"
    } else {
        "SAFE"
    };

    Ok(TippingStabilityReport {
        material_id: material_id.to_string(),
        material_key: spec.material_key.to_string(),
        bed_type: plate.plate_id.to_string(),
        height_mm: round_n(h_mm, 3),
        bed_contact_area_mm2: round_n(a_bed, 3),
        bed_d_eq_mm: round_n(d_eq, 3),
        slenderness_h_over_d_eq: round_n(slenderness, 3),
        r_base_mm: round_n(r_base, 3),
        centroid_z_mm: round_n(z_cg, 3),
        centroid_overhang_margin_mm: round_n(e_cg, 3),
        brim_type: brim_norm,
        brim_width_mm: round_n(b_w, 3),
        brim_object_gap_mm: round_n(b_gap, 3),
        eta_gap: round_n(eta_gap, 4),
        overturn_moment_n_mm: round_n(m_overturn, 4),
        resist_moment_n_mm: round_n(m_resist, 4),
        m_grav_n_mm: round_n(m_grav, 4),
        m_bed_n_mm: round_n(m_bed, 4),
        m_brim_n_mm: round_n(m_brim, 4),
        safety_factor: round_n(sf, 4),
        recommended_brim_width_mm: round_n(rec_w, 2),
        status: status.to_string(),
    })
}

// ---------------------------------------------------------------------------
// Chord pulling (CHD)
// ---------------------------------------------------------------------------

fn lookup_chord_row(mat: &MaterialThermalProfile) -> Result<(f64, f64, f64, f64, f64), String> {
    let candidates = [mat.brand_key.as_deref(), Some(mat.material_id.as_str())];
    for c in candidates.into_iter().flatten() {
        let row = match c {
            "bambu_petg_cf" | "PETG-CF" => Some((70.0, 0.160, 0.059, 0.088, 1.00)),
            "polymaker_petg" => Some((70.0, 0.168, 0.072, 0.098, 1.05)),
            "PETG" => Some((70.0, 0.168, 0.072, 0.098, 1.00)),
            "PLA" => Some((55.0, 0.125, 0.084, 0.118, 1.00)),
            "PLA-CF" => Some((55.0, 0.130, 0.082, 0.112, 1.00)),
            "ABS" => Some((90.0, 0.155, 0.064, 0.098, 1.00)),
            "ASA" => Some((95.0, 0.155, 0.064, 0.098, 1.00)),
            "PA" => Some((100.0, 0.175, 0.060, 0.096, 1.00)),
            "PA-CF" => Some((100.0, 0.170, 0.058, 0.090, 1.00)),
            "TPU" => Some((35.0, 0.215, 0.074, 0.094, 1.00)),
            _ => None,
        };
        if let Some(r) = row {
            return Ok(r);
        }
    }
    Err(format!("未标定的防抽弦材质: {:?}", mat.material_id))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChordPullingReport {
    pub material_id: String,
    pub bed_type: String,
    pub layer_index: usize,
    pub radius_mm: f64,
    pub speed_mm_s: f64,
    pub line_width_mm: f64,
    pub layer_height_mm: f64,
    pub overhang_deg: f64,
    pub elephant_foot_mm: f64,
    pub wall_sequence: String,
    pub precise_outer_wall: bool,
    pub inward_pull_index: f64,
    pub adhesion_capacity_index: f64,
    pub bottom_adhesion_index: f64,
    pub lateral_anchor_index: f64,
    pub contact_width_mm: f64,
    pub safety_factor: f64,
    pub safe_max_speed_mm_s: f64,
    pub critical_radius_mm: f64,
    pub status: String,
    pub nozzle_diameter_mm: f64,
    pub calibration_provenance: String,
}

#[allow(clippy::too_many_arguments)]
fn eval_chord_pulling_sf(
    mat: &MaterialThermalProfile,
    chord_row: (f64, f64, f64, f64, f64),
    plate: &BuildPlateSurfaceProfile,
    layer_index: usize,
    radius_mm: f64,
    speed_mm_s: f64,
    line_width_mm: f64,
    layer_height_mm: f64,
    nozzle_temp_c: f64,
    bed_temp_c: f64,
    initial_layer_flow_ratio: f64,
    k_opt_plate: f64,
    overhang_deg: f64,
    elephant_foot_mm: f64,
    wall_sequence: &str,
    precise_outer_wall: bool,
    nozzle_diameter_mm: f64,
) -> (f64, f64, f64, f64, f64, f64) {
    let (t_bed_ref, sigma_t0, tau_bed0, tau_int0, mfr_visc) = chord_row;
    let n_pl = mat.power_law_n;
    let phi_f = mat.fiber_volume_fraction;
    let s_r0 = mat.ref_recoverable_strain;
    let t_k = nozzle_temp_c + 273.15;
    let t_ref_k = mat.ref_temp_c + 273.15;
    let a_t = ((mat.activation_energy_j_mol / GAS_CONSTANT_R) * (1.0 / t_k - 1.0 / t_ref_k)).exp();

    let s_road = (line_width_mm - layer_height_mm * ONE_MINUS_PI_OVER_4).max(1e-6);
    let a_road = s_road * layer_height_mm;
    let a_noz = std::f64::consts::FRAC_PI_4 * nozzle_diameter_mm * nozzle_diameter_mm;
    let shear_ratio = (speed_mm_s / layer_height_mm) / (30.0 / 0.20);
    let f_el = (1.0 + 0.45 * s_r0 * a_t * shear_ratio.powf(n_pl)) / (1.0 + 0.45 * s_r0);
    let draw_factor = (a_noz.max(a_road) / a_road).powf(0.35);
    let curv_factor = 1.0 + line_width_mm / (2.0 * radius_mm);
    let f_t = sigma_t0
        * mfr_visc
        * a_t.powf(n_pl)
        * shear_ratio.powf(n_pl)
        * f_el
        * draw_factor
        * (1.0 + 6.0 * phi_f)
        * a_road
        * curv_factor;
    let f_inward = f_t / radius_mm;

    let phi_weld = a_t.powf(-0.35).clamp(0.55, 1.25);
    let is_outer_first = wall_sequence
        .trim()
        .to_ascii_lowercase()
        .starts_with("outer");

    let (f_bottom, f_lateral, b_contact) = if layer_index == 1 {
        let (eta_plate, q_sq) = match plate.plate_id {
            "Smooth PEI" => (1.08, 2.5),
            "Textured PEI" => (0.65, 5.0),
            "Cool Plate SuperTack" => (1.15, 2.5),
            "CryoGrip Pro" => (1.05, 3.5),
            _ => (1.00, 2.5),
        };
        let r_sq = (initial_layer_flow_ratio / k_opt_plate.max(1e-6)).clamp(0.65, 1.06);
        let b_c = ((line_width_mm - layer_height_mm) * r_sq.min(1.0)).max(0.0);
        let t_int = 0.30 * nozzle_temp_c + 0.70 * bed_temp_c;
        let t_int_ref = 0.30 * mat.ref_temp_c + 0.70 * t_bed_ref;
        let dt_mob_ref = (t_int_ref - mat.glass_transition_c).max(1.0);
        let phi_t_bed = if t_int <= mat.glass_transition_c {
            0.20
        } else {
            ((t_int - mat.glass_transition_c) / dt_mob_ref)
                .powf(0.70)
                .clamp(0.20, 1.20)
        };
        let phi_matrix = (1.0 - phi_f).max(0.5);
        let fb = tau_bed0
            * eta_plate
            * phi_matrix
            * r_sq.powf(q_sq)
            * (30.0 / speed_mm_s.max(8.0)).powf(0.25)
            * phi_t_bed
            * phi_weld
            * b_c;
        let eta_lat = if is_outer_first {
            0.0
        } else if precise_outer_wall {
            0.10
        } else {
            0.35
        };
        let psi_sub = (b_c / 0.15).min(1.0);
        let fl = tau_int0 * phi_weld * eta_lat * r_sq.min(1.0).powi(2) * layer_height_mm * psi_sub;
        (fb, fl, b_c)
    } else {
        let ov_rad = overhang_deg.clamp(0.0, 85.0).to_radians();
        let delta_r_total = layer_height_mm * ov_rad.tan()
            + if layer_index == 2 {
                elephant_foot_mm
            } else {
                0.0
            };
        let b_c = ((line_width_mm - layer_height_mm) - delta_r_total).max(0.0);
        let phi_dwell = (30.0 / speed_mm_s.max(8.0)).powf(0.25);
        let fb = tau_int0 * phi_weld * phi_dwell * b_c;
        let eta_lat = if is_outer_first {
            0.0
        } else if precise_outer_wall {
            0.12
        } else {
            0.60
        };
        let psi_sub = (b_c / 0.15).min(1.0);
        let fl = tau_int0 * phi_weld * phi_dwell * eta_lat * layer_height_mm * psi_sub;
        (fb, fl, b_c)
    };

    let f_resist = f_bottom + f_lateral;
    let sf = if f_inward > 1e-12 && f_resist > 0.0 {
        f_resist / f_inward
    } else {
        0.0
    };
    (f_inward, f_resist, f_bottom, f_lateral, b_contact, sf)
}

#[allow(clippy::too_many_arguments)]
pub fn solve_concave_chord_pulling_margin(
    material_id: &str,
    bed_type: &str,
    layer_index: usize,
    radius_mm: f64,
    speed_mm_s: f64,
    line_width_mm: Option<f64>,
    layer_height_mm: f64,
    nozzle_temp_c: Option<f64>,
    bed_temp_c: Option<f64>,
    initial_layer_flow_ratio: Option<f64>,
    overhang_deg: f64,
    elephant_foot_mm: f64,
    wall_sequence: &str,
    precise_outer_wall: bool,
    nozzle_diameter_mm: f64,
    target_sf: f64,
) -> Result<ChordPullingReport, String> {
    if layer_index < 1 {
        return Err(format!("layer_index 必须 >= 1, 收到 {layer_index}"));
    }
    let eff_w = match line_width_mm {
        Some(v) => require_finite("line_width_mm", v)?,
        None => {
            if layer_index == 1 {
                0.50
            } else {
                0.45
            }
        }
    };
    let r_mm = require_finite("radius_mm", radius_mm)?;
    let v_mm_s = require_finite("speed_mm_s", speed_mm_s)?;
    let h_mm = require_finite("layer_height_mm", layer_height_mm)?;
    let ov_deg = require_finite("overhang_deg", overhang_deg)?;
    let efc_mm = require_finite("elephant_foot_mm", elephant_foot_mm)?;
    let d_noz = require_finite("nozzle_diameter_mm", nozzle_diameter_mm)?;
    let t_sf = require_finite("target_sf", target_sf)?;
    if r_mm <= 0.0 || v_mm_s <= 0.0 || h_mm <= 0.0 || d_noz <= 0.0 || t_sf <= 0.0 {
        return Err(
            "radius_mm/speed_mm_s/layer_height_mm/nozzle_diameter_mm/target_sf 必须严格 > 0".into(),
        );
    }
    if eff_w <= h_mm {
        return Err(format!(
            "line_width_mm ({eff_w}) 必须大于 layer_height_mm ({h_mm})"
        ));
    }
    if !(0.0..89.0).contains(&ov_deg) {
        return Err(format!("overhang_deg={ov_deg} 越出 [0, 89)"));
    }
    if efc_mm < 0.0 {
        return Err(format!("elephant_foot_mm={efc_mm} 不能为负"));
    }

    let raw_mat = material_id.trim();
    if raw_mat.is_empty() {
        return Err("material_id 不能为空".into());
    }
    let mat = get_material_profile(raw_mat)?;
    let chord_row = lookup_chord_row(&mat)?;
    let plate = get_build_plate_profile(bed_type)?;

    let t_noz = match nozzle_temp_c {
        Some(v) => require_finite("nozzle_temp_c", v)?,
        None => mat.recommended_temp_c,
    };
    let t_bed = match bed_temp_c {
        Some(v) => require_finite("bed_temp_c", v)?,
        None => chord_row.0,
    };
    if !(100.0..=400.0).contains(&t_noz) {
        return Err(format!("nozzle_temp_c={t_noz} 越出 [100, 400]°C"));
    }
    if !(0.0..=150.0).contains(&t_bed) {
        return Err(format!("bed_temp_c={t_bed} 越出 [0, 150]°C"));
    }

    let k_opt_plate = if layer_index == 1 {
        let mut p = InitialLayerFlowParams::defaults_for(raw_mat, plate.plate_id);
        p.nozzle_diameter_mm = d_noz;
        p.initial_layer_line_width_mm = eff_w;
        p.initial_layer_height_mm = h_mm;
        p.nozzle_temp_c = Some(t_noz);
        p.initial_layer_temp_c = Some(t_noz);
        solve_initial_layer_flow(&p)?.k_final
    } else {
        1.0
    };
    let k1_eff = match initial_layer_flow_ratio {
        Some(v) => {
            let fv = require_finite("initial_layer_flow_ratio", v)?;
            if fv <= 0.0 {
                return Err(format!("initial_layer_flow_ratio={fv} 非法"));
            }
            fv
        }
        None => k_opt_plate,
    };

    let eval_at = |r: f64, v: f64| {
        eval_chord_pulling_sf(
            &mat,
            chord_row,
            &plate,
            layer_index,
            r,
            v,
            eff_w,
            h_mm,
            t_noz,
            t_bed,
            k1_eff,
            k_opt_plate,
            ov_deg,
            efc_mm,
            wall_sequence,
            precise_outer_wall,
            d_noz,
        )
    };
    let (f_in, f_res, f_bot, f_lat, b_con, sf) = eval_at(r_mm, v_mm_s);

    let safe_v = if b_con <= 1e-12 && f_lat <= 1e-12 {
        0.0
    } else {
        let sf_lo = eval_at(r_mm, 5.0).5;
        let sf_hi = eval_at(r_mm, 200.0).5;
        if sf_lo < t_sf {
            0.0
        } else if sf_hi >= t_sf {
            200.0
        } else {
            let (mut lo, mut hi) = (5.0, 200.0);
            for _ in 0..36 {
                let mid = 0.5 * (lo + hi);
                if eval_at(r_mm, mid).5 >= t_sf {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            lo
        }
    };

    let r_crit = if b_con <= 1e-12 && f_lat <= 1e-12 {
        50.0
    } else {
        let sf_rlo = eval_at(0.1, v_mm_s).5;
        let sf_rhi = eval_at(50.0, v_mm_s).5;
        if sf_rlo >= t_sf {
            0.1
        } else if sf_rhi < t_sf {
            50.0
        } else {
            let (mut lo, mut hi) = (0.1, 50.0);
            for _ in 0..36 {
                let mid = 0.5 * (lo + hi);
                if eval_at(mid, v_mm_s).5 >= t_sf {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            hi
        }
    };

    let status = if sf < 1.00 - 1e-9 {
        "CHORD_PULL_FAIL"
    } else if sf < 1.35 - 1e-9 {
        "MARGINAL_WARN"
    } else {
        "SAFE"
    };

    Ok(ChordPullingReport {
        material_id: raw_mat.to_string(),
        bed_type: plate.plate_id.to_string(),
        layer_index,
        radius_mm: round_n(r_mm, 4),
        speed_mm_s: round_n(v_mm_s, 3),
        line_width_mm: round_n(eff_w, 4),
        layer_height_mm: round_n(h_mm, 4),
        overhang_deg: round_n(ov_deg, 3),
        elephant_foot_mm: round_n(efc_mm, 4),
        wall_sequence: wall_sequence.to_string(),
        precise_outer_wall,
        inward_pull_index: round_n(f_in, 6),
        adhesion_capacity_index: round_n(f_res, 6),
        bottom_adhesion_index: round_n(f_bot, 6),
        lateral_anchor_index: round_n(f_lat, 6),
        contact_width_mm: round_n(b_con, 4),
        safety_factor: round_n(sf, 4),
        safe_max_speed_mm_s: round_n(safe_v, 2),
        critical_radius_mm: round_n(r_crit, 3),
        status: status.to_string(),
        nozzle_diameter_mm: round_n(d_noz, 3),
        calibration_provenance: "rheology_wetting_model_provisional_pending_s7".into(),
    })
}

// ---------------------------------------------------------------------------
// VLH Anti-Buildup Five Equations & Safe Speed (SPD)
// ---------------------------------------------------------------------------

pub fn calc_vlh_min_safe_layer_height_mm(
    material_id: &str,
    nozzle_diameter_mm: f64,
) -> Result<f64, String> {
    let dn = require_finite("nozzle_diameter_mm", nozzle_diameter_mm)?;
    if dn <= 0.0 {
        return Err(format!("nozzle_diameter_mm={dn} 必须 > 0"));
    }
    let mat = get_material_profile(material_id)?;
    let up = material_id.to_ascii_uppercase();
    let is_cf = mat.fiber_volume_fraction > 0.0 || up.contains("CF") || up.contains("GF");
    let ratio = if is_cf {
        VLH_CF_MIN_LAYER_H_NOZZLE_RATIO
    } else {
        VLH_NEAT_MIN_LAYER_H_NOZZLE_RATIO
    };
    Ok(round_n(ratio * dn, 4))
}

pub fn calc_continuous_squeeze_speed_cap(
    material_id: &str,
    layer_height_mm: f64,
    nozzle_diameter_mm: f64,
    feature: &str,
) -> Result<f64, String> {
    let h = require_finite("layer_height_mm", layer_height_mm)?;
    let dn = require_finite("nozzle_diameter_mm", nozzle_diameter_mm)?;
    if h <= 0.0 || dn <= 0.0 {
        return Err("layer_height_mm 与 nozzle_diameter_mm 必须 > 0".into());
    }
    let stick = classify_material_metal_stickiness(material_id);
    let gamma_max = match (stick, feature) {
        (MetalStickiness::High, "outer_wall") => 550.0,
        (MetalStickiness::High, "inner_wall") => 550.0,
        (MetalStickiness::High, "internal_solid") => 500.0,
        (MetalStickiness::High, "sparse_infill") => 625.0,
        (MetalStickiness::High, "gap_infill") => 550.0,
        (MetalStickiness::Medium, "outer_wall") => 750.0,
        (MetalStickiness::Medium, "inner_wall") => 850.0,
        (MetalStickiness::Medium, "internal_solid") => 750.0,
        (MetalStickiness::Medium, "sparse_infill") => 1000.0,
        (MetalStickiness::Medium, "gap_infill") => 850.0,
        (MetalStickiness::Low, "outer_wall") => 950.0,
        (MetalStickiness::Low, "inner_wall") => 1250.0,
        (MetalStickiness::Low, "internal_solid") => 1100.0,
        (MetalStickiness::Low, "sparse_infill") => 1400.0,
        (MetalStickiness::Low, "gap_infill") => 1200.0,
        _ => return Err(format!("不支持的 feature={feature:?}")),
    };
    let h_ref_thin = 0.30 * dn;
    let ultra_thin_factor = (h / h_ref_thin.max(1e-9)).min(1.0);
    let v_cap = gamma_max * h * (0.40 / dn) * ultra_thin_factor;
    Ok(round_n(v_cap.max(15.0), 2))
}

pub fn calc_vlh_squeeze_speed_cap(
    material_id: &str,
    layer_height_mm: f64,
    nozzle_diameter_mm: f64,
    feature: &str,
) -> Result<Option<f64>, String> {
    let h = require_finite("layer_height_mm", layer_height_mm)?;
    let dn = require_finite("nozzle_diameter_mm", nozzle_diameter_mm)?;
    if h <= 0.0 || dn <= 0.0 {
        return Err("layer_height_mm 与 nozzle_diameter_mm 必须 > 0".into());
    }
    // Continuously active for all heights strictly below base layer height (0.50 * D_n)
    // so 0.16 / 0.18 mm transition bands never overshoot 0.20 mm baseline speeds.
    if h >= 0.50 * dn - 1e-6 {
        return Ok(None);
    }
    calc_continuous_squeeze_speed_cap(material_id, h, dn, feature).map(Some)
}

pub fn calc_vlh_thin_layer_widths(
    material_id: &str,
    layer_height_mm: f64,
    nozzle_diameter_mm: f64,
    base_outer_width_mm: f64,
    base_inner_width_mm: f64,
    base_solid_width_mm: f64,
    base_sparse_width_mm: f64,
) -> Result<BTreeMap<&'static str, f64>, String> {
    let h = require_finite("layer_height_mm", layer_height_mm)?;
    let dn = require_finite("nozzle_diameter_mm", nozzle_diameter_mm)?;
    if h <= 0.0 || dn <= 0.0 {
        return Err("layer_height_mm 与 nozzle_diameter_mm 必须 > 0".into());
    }
    let stick = classify_material_metal_stickiness(material_id);
    let mut out = BTreeMap::new();
    let active_ratio = if stick == MetalStickiness::High {
        0.45
    } else {
        VLH_THIN_LAYER_MAX_H_NOZZLE_RATIO
    };
    if h > active_ratio * dn + 1e-6 {
        out.insert("outer_wall_line_width", round_n(base_outer_width_mm, 3));
        out.insert("inner_wall_line_width", round_n(base_inner_width_mm, 3));
        out.insert(
            "internal_solid_infill_line_width",
            round_n(base_solid_width_mm, 3),
        );
        out.insert("sparse_infill_line_width", round_n(base_sparse_width_mm, 3));
        return Ok(out);
    }
    let (ar_ow, ar_in) = match stick {
        MetalStickiness::High => (3.20, 3.05),
        MetalStickiness::Medium => (3.65, 3.55),
        MetalStickiness::Low => (3.85, 3.75),
    };
    let clamp_w = |base_w: f64, ar_cap: f64, min_ratio: f64| -> f64 {
        let floor_w = round_n(min_ratio * dn, 2);
        let q_step = if h <= 0.125 { 100.0 } else { 200.0 };
        let ceil_w = base_w.min(((ar_cap * h * q_step + 1e-9).floor()) / q_step);
        round_n(base_w.min(floor_w.max(ceil_w)), 3)
    };
    out.insert(
        "outer_wall_line_width",
        clamp_w(base_outer_width_mm, ar_ow, 0.95),
    );
    out.insert(
        "inner_wall_line_width",
        clamp_w(base_inner_width_mm, ar_in, 0.90),
    );
    out.insert(
        "internal_solid_infill_line_width",
        clamp_w(base_solid_width_mm, ar_in, 0.90),
    );
    out.insert(
        "sparse_infill_line_width",
        clamp_w(base_sparse_width_mm, ar_in, 0.90),
    );
    Ok(out)
}

pub fn calc_vlh_scarf_clearance_override(
    material_id: &str,
    layer_height_mm: f64,
    nozzle_diameter_mm: f64,
) -> Result<Option<(bool, String)>, String> {
    let h = require_finite("layer_height_mm", layer_height_mm)?;
    let dn = require_finite("nozzle_diameter_mm", nozzle_diameter_mm)?;
    if h <= 0.0 || dn <= 0.0 {
        return Err("layer_height_mm 与 nozzle_diameter_mm 必须 > 0".into());
    }
    let stick = classify_material_metal_stickiness(material_id);
    if stick != MetalStickiness::High {
        return Ok(None);
    }
    let mat = get_material_profile(material_id)?;
    let is_cf = mat.fiber_volume_fraction > 0.0 || material_id.to_ascii_uppercase().contains("CF");
    let h0_min_um = if is_cf || !mat.is_elastomer {
        VLH_SCARF_MIN_CLEARANCE_CF_UM
    } else {
        VLH_SCARF_MIN_CLEARANCE_NEAT_UM
    };
    let pct_req = ((h0_min_um / (h * 1000.0)) * 100.0 - 1e-9).ceil() as i32;
    let base_min_pct = if h <= VLH_THIN_LAYER_MAX_H_NOZZLE_RATIO * dn + 1e-6 {
        12
    } else if is_cf {
        15
    } else {
        8
    };
    let dyn_max_pct = (VLH_SCARF_THIN_MAX_PCT as i32).max(pct_req.min(40));
    let pct_clamped = pct_req.clamp(base_min_pct, dyn_max_pct);
    Ok(Some((false, format!("{pct_clamped}%"))))
}

pub fn calc_post_bridge_dwell_recovery_speed(
    material_id: &str,
    layer_height_mm: f64,
    nozzle_diameter_mm: f64,
    max_delta_t_over_h: f64,
) -> Result<f64, String> {
    let h = require_finite("layer_height_mm", layer_height_mm)?;
    let dn = require_finite("nozzle_diameter_mm", nozzle_diameter_mm)?;
    let dt_lim = require_finite("max_delta_t_over_h", max_delta_t_over_h)?;
    if h <= 0.0 || dn <= 0.0 {
        return Err("layer_height_mm 与 nozzle_diameter_mm 必须 > 0".into());
    }
    if !(0.10..=0.90).contains(&dt_lim) {
        return Err(format!("max_delta_t_over_h={dt_lim} 越出 [0.10, 0.90]"));
    }
    let mat = get_material_profile(material_id)?;
    // Transverse (Z-axis) thermal diffusivity matching solidware fdm_physics.py (SW-P0-04):
    // short-fiber composites have matrix-dominated through-thickness conductivity
    // alpha_z = 0.11 + 0.15 * fiber_volume_fraction (mm^2/s).
    let alpha_mm2_s = 0.11 + 0.15 * mat.fiber_volume_fraction;
    let d_flat = SCARF_NOZZLE_FLAT_WIDTH_04MM_MM * (dn / 0.40);
    let v_min = (alpha_mm2_s * d_flat) / (dt_lim * h).powi(2).max(1e-9);
    Ok(round_n(v_min.ceil().clamp(25.0, 40.0), 1))
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct SafeSpeedMaterialSpec {
    pub material_key: &'static str,
    pub mvs_mm3s: f64,
    pub v_outer_max_mm_s: f64,
    pub v_outer_recommended_mm_s: f64,
    pub v_outer_draft_max_mm_s: f64,
    pub v_top_max_mm_s: f64,
    pub v_init_eng_mm_s: f64,
    pub v_init_tex_mm_s: f64,
    pub v_init_infill_max_mm_s: f64,
    pub eta_inner: f64,
    pub eta_sparse: f64,
    pub eta_solid: f64,
    pub eta_gap: f64,
    pub kin_inner_mm_s: f64,
    pub kin_sparse_mm_s: f64,
    pub kin_solid_mm_s: f64,
    pub kin_gap_mm_s: f64,
    pub overhang_2_4_max_mm_s: f64,
    pub overhang_3_4_max_mm_s: f64,
    pub overhang_4_4_max_mm_s: f64,
    pub travel_speed_mm_s: f64,
    pub travel_accel_mm_s2: f64,
    pub outer_wall_accel_max_mm_s2: f64,
    pub top_surface_accel_max_mm_s2: f64,
    pub initial_layer_accel_max_mm_s2: f64,
    pub inner_wall_accel_cap_mm_s2: f64,
    pub default_accel_cap_corexy_mm_s2: f64,
    pub provisional_pending_s7: bool,
}

pub const SAFE_SPEED_SPECS: &[SafeSpeedMaterialSpec] = &[
    SafeSpeedMaterialSpec {
        material_key: "bambu_petg_cf",
        mvs_mm3s: 11.5,
        v_outer_max_mm_s: 60.0,
        v_outer_recommended_mm_s: 55.0,
        v_outer_draft_max_mm_s: 60.0,
        v_top_max_mm_s: 55.0,
        v_init_eng_mm_s: 45.0,
        v_init_tex_mm_s: 35.0,
        v_init_infill_max_mm_s: 60.0,
        eta_inner: 0.80,
        eta_sparse: 0.85,
        eta_solid: 0.76,
        eta_gap: 0.70,
        kin_inner_mm_s: 175.0,
        kin_sparse_mm_s: 195.0,
        kin_solid_mm_s: 155.0,
        kin_gap_mm_s: 140.0,
        overhang_2_4_max_mm_s: 25.0,
        overhang_3_4_max_mm_s: 15.0,
        overhang_4_4_max_mm_s: 10.0,
        travel_speed_mm_s: 1000.0,
        travel_accel_mm_s2: 10000.0,
        outer_wall_accel_max_mm_s2: 2000.0,
        top_surface_accel_max_mm_s2: 2000.0,
        initial_layer_accel_max_mm_s2: 1000.0,
        inner_wall_accel_cap_mm_s2: 5000.0,
        default_accel_cap_corexy_mm_s2: 8000.0,
        provisional_pending_s7: true,
    },
    SafeSpeedMaterialSpec {
        material_key: "PETG-CF",
        mvs_mm3s: 11.5,
        v_outer_max_mm_s: 60.0,
        v_outer_recommended_mm_s: 55.0,
        v_outer_draft_max_mm_s: 60.0,
        v_top_max_mm_s: 55.0,
        v_init_eng_mm_s: 40.0,
        v_init_tex_mm_s: 35.0,
        v_init_infill_max_mm_s: 60.0,
        eta_inner: 0.80,
        eta_sparse: 0.85,
        eta_solid: 0.76,
        eta_gap: 0.70,
        kin_inner_mm_s: 175.0,
        kin_sparse_mm_s: 195.0,
        kin_solid_mm_s: 155.0,
        kin_gap_mm_s: 140.0,
        overhang_2_4_max_mm_s: 25.0,
        overhang_3_4_max_mm_s: 15.0,
        overhang_4_4_max_mm_s: 10.0,
        travel_speed_mm_s: 1000.0,
        travel_accel_mm_s2: 10000.0,
        outer_wall_accel_max_mm_s2: 2000.0,
        top_surface_accel_max_mm_s2: 2000.0,
        initial_layer_accel_max_mm_s2: 1000.0,
        inner_wall_accel_cap_mm_s2: 5000.0,
        default_accel_cap_corexy_mm_s2: 8000.0,
        provisional_pending_s7: false,
    },
    SafeSpeedMaterialSpec {
        material_key: "polymaker_petg",
        mvs_mm3s: 15.0,
        v_outer_max_mm_s: 60.0,
        v_outer_recommended_mm_s: 55.0,
        v_outer_draft_max_mm_s: 60.0,
        v_top_max_mm_s: 55.0,
        v_init_eng_mm_s: 50.0,
        v_init_tex_mm_s: 45.0,
        v_init_infill_max_mm_s: 60.0,
        eta_inner: 0.80,
        eta_sparse: 0.85,
        eta_solid: 0.76,
        eta_gap: 0.70,
        kin_inner_mm_s: 190.0,
        kin_sparse_mm_s: 220.0,
        kin_solid_mm_s: 180.0,
        kin_gap_mm_s: 150.0,
        overhang_2_4_max_mm_s: 30.0,
        overhang_3_4_max_mm_s: 20.0,
        overhang_4_4_max_mm_s: 10.0,
        travel_speed_mm_s: 1000.0,
        travel_accel_mm_s2: 10000.0,
        outer_wall_accel_max_mm_s2: 2000.0,
        top_surface_accel_max_mm_s2: 2000.0,
        initial_layer_accel_max_mm_s2: 1000.0,
        inner_wall_accel_cap_mm_s2: 5000.0,
        default_accel_cap_corexy_mm_s2: 8000.0,
        provisional_pending_s7: false,
    },
    SafeSpeedMaterialSpec {
        material_key: "PETG",
        mvs_mm3s: 18.0,
        v_outer_max_mm_s: 60.0,
        v_outer_recommended_mm_s: 55.0,
        v_outer_draft_max_mm_s: 60.0,
        v_top_max_mm_s: 55.0,
        v_init_eng_mm_s: 50.0,
        v_init_tex_mm_s: 45.0,
        v_init_infill_max_mm_s: 60.0,
        eta_inner: 0.80,
        eta_sparse: 0.85,
        eta_solid: 0.76,
        eta_gap: 0.70,
        kin_inner_mm_s: 190.0,
        kin_sparse_mm_s: 220.0,
        kin_solid_mm_s: 185.0,
        kin_gap_mm_s: 150.0,
        overhang_2_4_max_mm_s: 30.0,
        overhang_3_4_max_mm_s: 20.0,
        overhang_4_4_max_mm_s: 10.0,
        travel_speed_mm_s: 1000.0,
        travel_accel_mm_s2: 10000.0,
        outer_wall_accel_max_mm_s2: 2000.0,
        top_surface_accel_max_mm_s2: 2000.0,
        initial_layer_accel_max_mm_s2: 1000.0,
        inner_wall_accel_cap_mm_s2: 5000.0,
        default_accel_cap_corexy_mm_s2: 8000.0,
        provisional_pending_s7: false,
    },
    SafeSpeedMaterialSpec {
        material_key: "PLA",
        mvs_mm3s: 22.0,
        v_outer_max_mm_s: 60.0,
        v_outer_recommended_mm_s: 55.0,
        v_outer_draft_max_mm_s: 120.0,
        v_top_max_mm_s: 55.0,
        v_init_eng_mm_s: 50.0,
        v_init_tex_mm_s: 50.0,
        v_init_infill_max_mm_s: 80.0,
        eta_inner: 0.85,
        eta_sparse: 0.90,
        eta_solid: 0.76,
        eta_gap: 0.75,
        kin_inner_mm_s: 240.0,
        kin_sparse_mm_s: 280.0,
        kin_solid_mm_s: 230.0,
        kin_gap_mm_s: 180.0,
        overhang_2_4_max_mm_s: 30.0,
        overhang_3_4_max_mm_s: 20.0,
        overhang_4_4_max_mm_s: 10.0,
        travel_speed_mm_s: 1000.0,
        travel_accel_mm_s2: 10000.0,
        outer_wall_accel_max_mm_s2: 2000.0,
        top_surface_accel_max_mm_s2: 2000.0,
        initial_layer_accel_max_mm_s2: 1000.0,
        inner_wall_accel_cap_mm_s2: 5000.0,
        default_accel_cap_corexy_mm_s2: 8000.0,
        provisional_pending_s7: false,
    },
    SafeSpeedMaterialSpec {
        material_key: "PLA-CF",
        mvs_mm3s: 16.0,
        v_outer_max_mm_s: 60.0,
        v_outer_recommended_mm_s: 55.0,
        v_outer_draft_max_mm_s: 60.0,
        v_top_max_mm_s: 55.0,
        v_init_eng_mm_s: 50.0,
        v_init_tex_mm_s: 45.0,
        v_init_infill_max_mm_s: 80.0,
        eta_inner: 0.82,
        eta_sparse: 0.88,
        eta_solid: 0.76,
        eta_gap: 0.72,
        kin_inner_mm_s: 200.0,
        kin_sparse_mm_s: 230.0,
        kin_solid_mm_s: 195.0,
        kin_gap_mm_s: 160.0,
        overhang_2_4_max_mm_s: 30.0,
        overhang_3_4_max_mm_s: 20.0,
        overhang_4_4_max_mm_s: 10.0,
        travel_speed_mm_s: 1000.0,
        travel_accel_mm_s2: 10000.0,
        outer_wall_accel_max_mm_s2: 2000.0,
        top_surface_accel_max_mm_s2: 2000.0,
        initial_layer_accel_max_mm_s2: 1000.0,
        inner_wall_accel_cap_mm_s2: 5000.0,
        default_accel_cap_corexy_mm_s2: 8000.0,
        provisional_pending_s7: false,
    },
    SafeSpeedMaterialSpec {
        material_key: "ABS",
        mvs_mm3s: 20.0,
        v_outer_max_mm_s: 60.0,
        v_outer_recommended_mm_s: 55.0,
        v_outer_draft_max_mm_s: 60.0,
        v_top_max_mm_s: 55.0,
        v_init_eng_mm_s: 50.0,
        v_init_tex_mm_s: 45.0,
        v_init_infill_max_mm_s: 60.0,
        eta_inner: 0.82,
        eta_sparse: 0.88,
        eta_solid: 0.76,
        eta_gap: 0.72,
        kin_inner_mm_s: 220.0,
        kin_sparse_mm_s: 250.0,
        kin_solid_mm_s: 210.0,
        kin_gap_mm_s: 170.0,
        overhang_2_4_max_mm_s: 25.0,
        overhang_3_4_max_mm_s: 15.0,
        overhang_4_4_max_mm_s: 10.0,
        travel_speed_mm_s: 1000.0,
        travel_accel_mm_s2: 10000.0,
        outer_wall_accel_max_mm_s2: 2000.0,
        top_surface_accel_max_mm_s2: 2000.0,
        initial_layer_accel_max_mm_s2: 1000.0,
        inner_wall_accel_cap_mm_s2: 5000.0,
        default_accel_cap_corexy_mm_s2: 8000.0,
        provisional_pending_s7: false,
    },
    SafeSpeedMaterialSpec {
        material_key: "ASA",
        mvs_mm3s: 12.0,
        v_outer_max_mm_s: 60.0,
        v_outer_recommended_mm_s: 55.0,
        v_outer_draft_max_mm_s: 60.0,
        v_top_max_mm_s: 55.0,
        v_init_eng_mm_s: 50.0,
        v_init_tex_mm_s: 45.0,
        v_init_infill_max_mm_s: 60.0,
        eta_inner: 0.80,
        eta_sparse: 0.85,
        eta_solid: 0.76,
        eta_gap: 0.70,
        kin_inner_mm_s: 180.0,
        kin_sparse_mm_s: 200.0,
        kin_solid_mm_s: 170.0,
        kin_gap_mm_s: 150.0,
        overhang_2_4_max_mm_s: 25.0,
        overhang_3_4_max_mm_s: 15.0,
        overhang_4_4_max_mm_s: 10.0,
        travel_speed_mm_s: 1000.0,
        travel_accel_mm_s2: 10000.0,
        outer_wall_accel_max_mm_s2: 2000.0,
        top_surface_accel_max_mm_s2: 2000.0,
        initial_layer_accel_max_mm_s2: 1000.0,
        inner_wall_accel_cap_mm_s2: 5000.0,
        default_accel_cap_corexy_mm_s2: 8000.0,
        provisional_pending_s7: false,
    },
    SafeSpeedMaterialSpec {
        material_key: "PA",
        mvs_mm3s: 14.0,
        v_outer_max_mm_s: 55.0,
        v_outer_recommended_mm_s: 50.0,
        v_outer_draft_max_mm_s: 55.0,
        v_top_max_mm_s: 50.0,
        v_init_eng_mm_s: 45.0,
        v_init_tex_mm_s: 40.0,
        v_init_infill_max_mm_s: 55.0,
        eta_inner: 0.78,
        eta_sparse: 0.85,
        eta_solid: 0.76,
        eta_gap: 0.68,
        kin_inner_mm_s: 170.0,
        kin_sparse_mm_s: 200.0,
        kin_solid_mm_s: 165.0,
        kin_gap_mm_s: 140.0,
        overhang_2_4_max_mm_s: 25.0,
        overhang_3_4_max_mm_s: 15.0,
        overhang_4_4_max_mm_s: 10.0,
        travel_speed_mm_s: 1000.0,
        travel_accel_mm_s2: 10000.0,
        outer_wall_accel_max_mm_s2: 2000.0,
        top_surface_accel_max_mm_s2: 2000.0,
        initial_layer_accel_max_mm_s2: 1000.0,
        inner_wall_accel_cap_mm_s2: 5000.0,
        default_accel_cap_corexy_mm_s2: 8000.0,
        provisional_pending_s7: false,
    },
    SafeSpeedMaterialSpec {
        material_key: "PA-CF",
        mvs_mm3s: 12.0,
        v_outer_max_mm_s: 55.0,
        v_outer_recommended_mm_s: 50.0,
        v_outer_draft_max_mm_s: 55.0,
        v_top_max_mm_s: 50.0,
        v_init_eng_mm_s: 35.0,
        v_init_tex_mm_s: 25.0,
        v_init_infill_max_mm_s: 55.0,
        eta_inner: 0.78,
        eta_sparse: 0.85,
        eta_solid: 0.76,
        eta_gap: 0.68,
        kin_inner_mm_s: 165.0,
        kin_sparse_mm_s: 190.0,
        kin_solid_mm_s: 155.0,
        kin_gap_mm_s: 135.0,
        overhang_2_4_max_mm_s: 25.0,
        overhang_3_4_max_mm_s: 15.0,
        overhang_4_4_max_mm_s: 10.0,
        travel_speed_mm_s: 1000.0,
        travel_accel_mm_s2: 10000.0,
        outer_wall_accel_max_mm_s2: 2000.0,
        top_surface_accel_max_mm_s2: 2000.0,
        initial_layer_accel_max_mm_s2: 1000.0,
        inner_wall_accel_cap_mm_s2: 5000.0,
        default_accel_cap_corexy_mm_s2: 8000.0,
        provisional_pending_s7: false,
    },
    SafeSpeedMaterialSpec {
        material_key: "TPU",
        mvs_mm3s: 10.0,
        v_outer_max_mm_s: 40.0,
        v_outer_recommended_mm_s: 35.0,
        v_outer_draft_max_mm_s: 40.0,
        v_top_max_mm_s: 40.0,
        v_init_eng_mm_s: 35.0,
        v_init_tex_mm_s: 30.0,
        v_init_infill_max_mm_s: 45.0,
        eta_inner: 0.65,
        eta_sparse: 0.70,
        eta_solid: 0.65,
        eta_gap: 0.55,
        kin_inner_mm_s: 60.0,
        kin_sparse_mm_s: 70.0,
        kin_solid_mm_s: 60.0,
        kin_gap_mm_s: 50.0,
        overhang_2_4_max_mm_s: 25.0,
        overhang_3_4_max_mm_s: 15.0,
        overhang_4_4_max_mm_s: 10.0,
        travel_speed_mm_s: 400.0,
        travel_accel_mm_s2: 4000.0,
        outer_wall_accel_max_mm_s2: 1500.0,
        top_surface_accel_max_mm_s2: 1500.0,
        initial_layer_accel_max_mm_s2: 500.0,
        inner_wall_accel_cap_mm_s2: 2500.0,
        default_accel_cap_corexy_mm_s2: 3000.0,
        provisional_pending_s7: false,
    },
];

pub fn get_safe_speed_material_spec(material_id: &str) -> Result<SafeSpeedMaterialSpec, String> {
    let raw = material_id.trim();
    if raw.is_empty() {
        return Err("material_id 不能为空".into());
    }
    if let Some(s) = SAFE_SPEED_SPECS.iter().find(|s| s.material_key == raw) {
        return Ok(*s);
    }
    let mat = get_material_profile(raw)?;
    if let Some(ref bk) = mat.brand_key
        && let Some(s) = SAFE_SPEED_SPECS
            .iter()
            .find(|s| s.material_key == bk.as_str())
    {
        return Ok(*s);
    }
    if let Some(s) = SAFE_SPEED_SPECS
        .iter()
        .find(|s| s.material_key == mat.material_id.as_str())
    {
        return Ok(*s);
    }
    Err(format!("未标定的安全提速材质: {material_id:?}"))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SafeSpeedBudget {
    pub material_id: String,
    pub material_key: String,
    pub bed_type: String,
    pub layer_height_mm: f64,
    pub mvs_mm3s: f64,
    pub machine_kinematics: String,
    pub ambient_scale_phi: f64,
    pub provisional_pending_s7: bool,
    pub bridge_speed_mm_s: f64,
    pub post_bridge_sealing_speed_mm_s: f64,
    pub overhang_1_4_speed_mm_s: f64,
    pub overhang_2_4_speed_mm_s: f64,
    pub overhang_3_4_speed_mm_s: f64,
    pub overhang_4_4_speed_mm_s: f64,
    pub outer_wall_speed_mm_s: f64,
    pub outer_wall_vlh_012_speed_mm_s: f64,
    pub outer_wall_accel_mm_s2: f64,
    pub top_surface_speed_mm_s: f64,
    pub top_surface_accel_mm_s2: f64,
    pub outer_wall_q_mm3s: f64,
    pub top_surface_q_mm3s: f64,
    pub initial_layer_speed_mm_s: f64,
    pub initial_layer_infill_speed_mm_s: f64,
    pub initial_layer_accel_mm_s2: f64,
    pub initial_layer_chord_cap_mm_s: Option<f64>,
    pub inner_wall_speed_mm_s: f64,
    pub sparse_infill_speed_mm_s: f64,
    pub internal_solid_infill_speed_mm_s: f64,
    pub gap_infill_speed_mm_s: f64,
    pub vlh_012_inner_wall_speed_mm_s: f64,
    pub vlh_012_sparse_infill_speed_mm_s: f64,
    pub vlh_012_internal_solid_infill_speed_mm_s: f64,
    pub vlh_012_gap_infill_speed_mm_s: f64,
    pub peak_internal_q_ratio: f64,
    pub travel_speed_mm_s: f64,
    pub travel_accel_mm_s2: f64,
    pub default_accel_mm_s2: f64,
    pub inner_wall_accel_mm_s2: f64,
    pub tip_accel_cap_mm_s2: Option<f64>,
    pub slenderness_accel_cap_mm_s2: Option<f64>,
    pub tip_accel_clamped: bool,
    pub effective_min_layer_time_s: f64,
    pub t_collapse_eff_s: f64,
    pub mlt_clamped: bool,
    pub limiting_factors: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SafeSpeedParams<'a> {
    pub material_id: &'a str,
    pub bed_type: &'a str,
    pub layer_height_mm: f64,
    pub nozzle_diameter_mm: f64,
    pub max_volumetric_speed_mm3s: Option<f64>,
    pub outer_wall_line_width_mm: f64,
    pub inner_wall_line_width_mm: Option<f64>,
    pub sparse_infill_line_width_mm: f64,
    pub internal_solid_infill_line_width_mm: f64,
    pub top_surface_line_width_mm: f64,
    pub gap_infill_line_width_mm: f64,
    pub initial_layer_line_width_mm: f64,
    pub min_hole_radius_l1_mm: Option<f64>,
    pub min_hole_radius_l2_mm: Option<f64>,
    pub max_outer_wall_q_ratio: f64,
    pub min_chord_sf: f64,
    pub part_height_mm: Option<f64>,
    pub bed_contact_area_mm2: Option<f64>,
    pub bed_min_width_mm: Option<f64>,
    pub part_volume_mm3: Option<f64>,
    pub centroid_z_mm: Option<f64>,
    pub centroid_overhang_margin_mm: f64,
    pub brim_type: &'a str,
    pub brim_width_mm: f64,
    pub brim_object_gap_mm: f64,
    pub min_tipping_sf: f64,
    pub machine_kinematics: &'a str,
    pub min_layer_path_mm: Option<f64>,
    pub ambient: Option<&'a AmbientEnvironment>,
    pub allow_draft_outer_speed: bool,
    pub max_internal_mvs_ratio: Option<f64>,
}

impl<'a> SafeSpeedParams<'a> {
    pub fn defaults_for(material_id: &'a str) -> Self {
        Self {
            material_id,
            bed_type: "Engineering Plate",
            layer_height_mm: 0.20,
            nozzle_diameter_mm: 0.40,
            max_volumetric_speed_mm3s: None,
            outer_wall_line_width_mm: 0.45,
            inner_wall_line_width_mm: None,
            sparse_infill_line_width_mm: 0.45,
            internal_solid_infill_line_width_mm: 0.45,
            top_surface_line_width_mm: 0.42,
            gap_infill_line_width_mm: 0.45,
            initial_layer_line_width_mm: 0.50,
            min_hole_radius_l1_mm: None,
            min_hole_radius_l2_mm: None,
            max_outer_wall_q_ratio: 2.15,
            min_chord_sf: 1.20,
            part_height_mm: None,
            bed_contact_area_mm2: None,
            bed_min_width_mm: None,
            part_volume_mm3: None,
            centroid_z_mm: None,
            centroid_overhang_margin_mm: 0.0,
            brim_type: "no_brim",
            brim_width_mm: 0.0,
            brim_object_gap_mm: 0.10,
            min_tipping_sf: 1.50,
            machine_kinematics: "corexy",
            min_layer_path_mm: None,
            ambient: None,
            allow_draft_outer_speed: false,
            max_internal_mvs_ratio: None,
        }
    }
}

pub fn solve_safe_speed_budget(p: &SafeSpeedParams<'_>) -> Result<SafeSpeedBudget, String> {
    let spec = get_safe_speed_material_spec(p.material_id)?;
    let wspec = get_warping_material_spec(p.material_id)?;
    let mat = get_material_profile(p.material_id)?;
    let plate = get_build_plate_profile(p.bed_type)?;
    let ast = solve_anti_stringing_budget(p.material_id)?;

    let h_mm = require_finite("layer_height_mm", p.layer_height_mm)?;
    let d_noz = require_finite("nozzle_diameter_mm", p.nozzle_diameter_mm)?;
    let w_ow = require_finite("outer_wall_line_width_mm", p.outer_wall_line_width_mm)?;
    let w_in = match p.inner_wall_line_width_mm {
        Some(v) => require_finite("inner_wall_line_width_mm", v)?,
        None => {
            if h_mm >= 0.16 {
                0.50
            } else {
                0.45
            }
        }
    };
    let w_sp = require_finite("sparse_infill_line_width_mm", p.sparse_infill_line_width_mm)?;
    let w_sol = require_finite(
        "internal_solid_infill_line_width_mm",
        p.internal_solid_infill_line_width_mm,
    )?;
    let w_top = require_finite("top_surface_line_width_mm", p.top_surface_line_width_mm)?;
    let w_gap = require_finite("gap_infill_line_width_mm", p.gap_infill_line_width_mm)?;
    let w_init = require_finite("initial_layer_line_width_mm", p.initial_layer_line_width_mm)?;
    let owq_max = require_finite("max_outer_wall_q_ratio", p.max_outer_wall_q_ratio)?;
    let chd_sf = require_finite("min_chord_sf", p.min_chord_sf)?;
    let tip_sf = require_finite("min_tipping_sf", p.min_tipping_sf)?;
    let e_cg = require_finite("centroid_overhang_margin_mm", p.centroid_overhang_margin_mm)?;
    let b_w = require_finite("brim_width_mm", p.brim_width_mm)?;
    let b_gap = require_finite("brim_object_gap_mm", p.brim_object_gap_mm)?;

    if d_noz <= 0.0 || h_mm < 0.06 - 1e-9 || h_mm > 0.75 * d_noz + 1e-9 {
        return Err(format!(
            "layer_height_mm={h_mm} 越出 [0.06, {:.3}] mm",
            0.75 * d_noz
        ));
    }
    for (nm, wv) in [
        ("outer_wall_line_width_mm", w_ow),
        ("inner_wall_line_width_mm", w_in),
        ("sparse_infill_line_width_mm", w_sp),
        ("internal_solid_infill_line_width_mm", w_sol),
        ("top_surface_line_width_mm", w_top),
        ("gap_infill_line_width_mm", w_gap),
        ("initial_layer_line_width_mm", w_init),
    ] {
        if wv <= h_mm {
            return Err(format!("{nm}={wv} 必须大于 layer_height_mm={h_mm}"));
        }
    }
    if h_mm <= 0.15 + 1e-9 {
        let w_thin_lim = (0.90 * d_noz).max(3.85 * h_mm);
        for (nm, wv) in [
            ("inner_wall", w_in),
            ("sparse_infill", w_sp),
            ("internal_solid", w_sol),
        ] {
            if wv > w_thin_lim + 1e-6 {
                return Err(format!(
                    "薄层 H={h_mm} mm 下 {nm}={wv} mm > 上限 {w_thin_lim:.3} mm"
                ));
            }
        }
    }
    if owq_max < 1.0 || chd_sf <= 0.0 || tip_sf <= 0.0 || e_cg < 0.0 || b_w < 0.0 || b_gap < 0.0 {
        return Err("max_outer_wall_q_ratio/min_chord_sf/min_tipping_sf/brim 参数非法".into());
    }
    let kin_norm = match p.machine_kinematics.trim().to_ascii_lowercase().as_str() {
        "corexy" => "corexy",
        "bed_slinger" | "bedslinger" => "bed_slinger",
        "delta" => "delta",
        _ => {
            return Err(format!(
                "不支持的 machine_kinematics={:?}",
                p.machine_kinematics
            ));
        }
    };
    let brim_norm = if p.brim_type.trim().is_empty() {
        "no_brim".to_string()
    } else {
        p.brim_type.trim().to_ascii_lowercase()
    };
    if !is_valid_brim_type_physics(&brim_norm) {
        return Err(format!("不支持的 brim_type={:?}", p.brim_type));
    }
    let eff_mvs_ratio_cap = match p.max_internal_mvs_ratio {
        Some(v) => {
            let fv = require_finite("max_internal_mvs_ratio", v)?;
            if !(0.20..=1.00).contains(&fv) {
                return Err(format!("max_internal_mvs_ratio={fv} 越出 [0.20, 1.00]"));
            }
            Some(fv)
        }
        None => None,
    };
    // Scale 0.4 mm baseline MVS by nozzle cross-section area ratio (d_noz / 0.40)^2
    // (exact 1.0x for 0.40 mm nozzles; enables 0.6/0.8 mm high-flow & 0.2 mm micro nozzles).
    let bore_area_scale = (d_noz / 0.40).powi(2);
    let max_allowed_mvs = spec.mvs_mm3s * bore_area_scale.max(1.0);
    let mvs = match p.max_volumetric_speed_mm3s {
        Some(v) => {
            let fv = require_finite("max_volumetric_speed_mm3s", v)?;
            if fv <= 0.0 || fv > max_allowed_mvs * 1.001 + 1e-9 {
                return Err(format!(
                    "max_volumetric_speed_mm3s={fv} 非法或超过材质单源 MVS 上限 {}",
                    round_n(max_allowed_mvs, 2)
                ));
            }
            fv
        }
        None => (spec.mvs_mm3s * bore_area_scale).max(1.0),
    };

    let adj = solve_ambient_process_adjustments(
        p.material_id,
        p.ambient,
        None,
        None,
        true,
        18.0,
        "unknown",
        wspec.t_bed_ref_c,
        wspec.t_collapse_min_s,
    )?;
    let phi_amb = 1.0_f64
        .min(adj.psi_freeze.max(0.25).sqrt())
        .min(adj.psi_cool.max(0.50));
    let mut limiting = Vec::new();
    if phi_amb < 0.999 {
        limiting.push(format!("ambient_summer_derate(phi={phi_amb:.3})"));
    }

    let v_out_cap = if p.allow_draft_outer_speed {
        spec.v_outer_draft_max_mm_s
    } else {
        spec.v_outer_max_mm_s
    };
    let mut v_out = v_out_cap.min(if p.allow_draft_outer_speed {
        v_out_cap
    } else {
        spec.v_outer_recommended_mm_s
    });
    if let Some(r_l2) = p.min_hole_radius_l2_mm {
        let r2 = require_finite("min_hole_radius_l2_mm", r_l2)?;
        if r2 <= 0.0 {
            return Err("min_hole_radius_l2_mm 必须 > 0".into());
        }
        let chd_l2 = solve_concave_chord_pulling_margin(
            p.material_id,
            plate.plate_id,
            2,
            r2,
            v_out,
            Some(w_ow),
            h_mm,
            None,
            None,
            None,
            0.0,
            0.0,
            "inner-outer-inner wall",
            false,
            d_noz,
            chd_sf,
        )?;
        if chd_l2.safe_max_speed_mm_s < v_out {
            v_out = chd_l2.safe_max_speed_mm_s.max(10.0);
            limiting.push(format!("v1_chord_l2(R={r2}mm)"));
        }
    }
    let s_ow_h = calc_rounded_rect_spacing(w_ow, h_mm)?;
    let v_out_q_cap = (0.65 * phi_amb * mvs) / (s_ow_h * h_mm).max(1e-9);
    if v_out > v_out_q_cap {
        v_out = v_out_q_cap.max(10.0);
        limiting.push("v1_outer_q_cap".into());
    }
    if let Some(v_sqz) = calc_vlh_squeeze_speed_cap(p.material_id, h_mm, d_noz, "outer_wall")?
        && v_out > v_sqz
    {
        v_out = v_sqz.max(10.0);
        limiting.push(format!("v1_vlh_squeeze_outer(H={h_mm}mm)"));
    }
    let w_012 = calc_vlh_thin_layer_widths(p.material_id, 0.12, d_noz, w_ow, w_in, w_sol, w_sp)?;
    let h_thin_ref = round_n(0.30 * d_noz, 3).max(0.06);
    let mut q_ow_h = s_ow_h * h_mm * v_out;
    if h_mm > h_thin_ref + 1e-6 {
        let w_thin = if (h_thin_ref - 0.12).abs() < 1e-6 {
            w_012.clone()
        } else {
            calc_vlh_thin_layer_widths(p.material_id, h_thin_ref, d_noz, w_ow, w_in, w_sol, w_sp)?
        };
        let w_ow_thin = w_thin["outer_wall_line_width"];
        let s_ow_thin = calc_rounded_rect_spacing(w_ow_thin, h_thin_ref)?;
        let v_out_thin_cap =
            match calc_vlh_squeeze_speed_cap(p.material_id, h_thin_ref, d_noz, "outer_wall")? {
                Some(v) => v.min(75.0),
                None => v_out_cap,
            };
        let v_out_thin_iso = v_out * (s_ow_h * h_mm) / (s_ow_thin * h_thin_ref).max(1e-9);
        let v_out_thin = v_out_thin_cap.min(v_out_thin_iso);
        let q_ow_thin = s_ow_thin * h_thin_ref * v_out_thin;
        if q_ow_thin > 1e-9 && (q_ow_h / q_ow_thin) > owq_max + 1e-6 {
            v_out = ((owq_max * q_ow_thin) / (s_ow_h * h_mm).max(1e-9)).max(10.0);
            q_ow_h = s_ow_h * h_mm * v_out;
            limiting.push(format!("v1_owq_vlh_lock({owq_max}x)"));
        }
    }
    let w_ow_012 = w_012["outer_wall_line_width"];
    let s_ow_012 = calc_rounded_rect_spacing(w_ow_012, 0.12)?;
    let v_out_012_cap = match calc_vlh_squeeze_speed_cap(p.material_id, 0.12, d_noz, "outer_wall")?
    {
        Some(v) => v.min(75.0),
        None => v_out_cap,
    };
    let v_out_012 = v_out_012_cap.min(v_out * (s_ow_h * h_mm) / (s_ow_012 * 0.12).max(1e-9));

    let s_top_h = calc_rounded_rect_spacing(w_top, h_mm)?;
    let v_top_q_cap = (0.65 * phi_amb * mvs) / (s_top_h * h_mm).max(1e-9);
    let mut v_top = spec.v_top_max_mm_s.min(v_top_q_cap);
    let mut q_top_h = s_top_h * h_mm * v_top;

    let is_textured = plate.plate_id == "Textured PEI";
    let mut v_init = 50.0_f64.min(if is_textured {
        spec.v_init_tex_mm_s
    } else {
        spec.v_init_eng_mm_s
    });
    let mut v_init_chd_cap = None;
    if let Some(r_l1) = p.min_hole_radius_l1_mm {
        let r1 = require_finite("min_hole_radius_l1_mm", r_l1)?;
        if r1 <= 0.0 {
            return Err("min_hole_radius_l1_mm 必须 > 0".into());
        }
        let chd_l1 = solve_concave_chord_pulling_margin(
            p.material_id,
            plate.plate_id,
            1,
            r1,
            v_init,
            Some(w_init),
            h_mm.max(0.20),
            None,
            None,
            None,
            0.0,
            0.0,
            "inner-outer-inner wall",
            false,
            d_noz,
            chd_sf,
        )?;
        v_init_chd_cap = Some(round_n(chd_l1.safe_max_speed_mm_s, 2));
        if chd_l1.safe_max_speed_mm_s < v_init {
            v_init = chd_l1.safe_max_speed_mm_s.max(10.0);
            limiting.push(format!("v2_chord_l1(R={r1}mm)"));
        }
    }
    let v_init_infill = spec.v_init_infill_max_mm_s;

    let eta_in = eff_mvs_ratio_cap.map_or(spec.eta_inner, |c| spec.eta_inner.min(c));
    let eta_sp = eff_mvs_ratio_cap.map_or(spec.eta_sparse, |c| spec.eta_sparse.min(c));
    let eta_sol = eff_mvs_ratio_cap.map_or(spec.eta_solid, |c| spec.eta_solid.min(c));
    let eta_gap = eff_mvs_ratio_cap.map_or(spec.eta_gap, |c| spec.eta_gap.min(c));

    let solve_v3_at = |lh: f64,
                       wi: f64,
                       wsp: f64,
                       wso: f64,
                       wg: f64|
     -> Result<(f64, f64, f64, f64, f64), String> {
        let s_in = calc_rounded_rect_spacing(wi, lh)?;
        let s_sp = calc_rounded_rect_spacing(wsp, lh)?;
        let s_sol = calc_rounded_rect_spacing(wso, lh)?;
        let s_gp = calc_rounded_rect_spacing(wg, lh)?;
        let mut vi = spec
            .kin_inner_mm_s
            .min((eta_in * phi_amb * mvs) / (s_in * lh).max(1e-9));
        let mut vs = spec
            .kin_sparse_mm_s
            .min((eta_sp * phi_amb * mvs) / (s_sp * lh).max(1e-9));
        let mut vo = spec
            .kin_solid_mm_s
            .min((eta_sol * phi_amb * mvs) / (s_sol * lh).max(1e-9));
        let mut vg = spec
            .kin_gap_mm_s
            .min((eta_gap * phi_amb * mvs) / (s_gp * lh).max(1e-9));
        let non_04_noz = (d_noz - 0.40).abs() > 0.05;
        let c_in = if non_04_noz && lh <= 0.50 * d_noz + 1e-6 {
            Some(calc_continuous_squeeze_speed_cap(
                p.material_id,
                lh,
                d_noz,
                "inner_wall",
            )?)
        } else {
            calc_vlh_squeeze_speed_cap(p.material_id, lh, d_noz, "inner_wall")?
        };
        let c_sp = if non_04_noz && lh <= 0.50 * d_noz + 1e-6 {
            Some(calc_continuous_squeeze_speed_cap(
                p.material_id,
                lh,
                d_noz,
                "sparse_infill",
            )?)
        } else {
            calc_vlh_squeeze_speed_cap(p.material_id, lh, d_noz, "sparse_infill")?
        };
        let c_sol = if non_04_noz && lh <= 0.50 * d_noz + 1e-6 {
            Some(calc_continuous_squeeze_speed_cap(
                p.material_id,
                lh,
                d_noz,
                "internal_solid",
            )?)
        } else {
            calc_vlh_squeeze_speed_cap(p.material_id, lh, d_noz, "internal_solid")?
        };
        let c_gap = if non_04_noz && lh <= 0.50 * d_noz + 1e-6 {
            Some(calc_continuous_squeeze_speed_cap(
                p.material_id,
                lh,
                d_noz,
                "gap_infill",
            )?)
        } else {
            calc_vlh_squeeze_speed_cap(p.material_id, lh, d_noz, "gap_infill")?
        };
        if let Some(c) = c_in {
            vi = vi.min(c);
        }
        if let Some(c) = c_sp {
            vs = vs.min(c);
        }
        if let Some(c) = c_sol {
            vo = vo.min(c);
        }
        if let Some(c) = c_gap {
            vg = vg.min(c);
        }
        let peak_q = (s_in * lh * vi)
            .max(s_sp * lh * vs)
            .max(s_sol * lh * vo)
            .max(s_gp * lh * vg)
            / mvs.max(1e-9);
        Ok((vi, vs, vo, vg, peak_q))
    };

    let (mut v_in, mut v_sp, mut v_sol, mut v_gap, mut peak_q_rat) =
        solve_v3_at(h_mm, w_in, w_sp, w_sol, w_gap)?;
    if h_mm <= VLH_THIN_LAYER_MAX_H_NOZZLE_RATIO * d_noz + 1e-6 {
        limiting.push(format!("v3_vlh_squeeze_cap(H={h_mm}mm)"));
    }
    let (v_in_012, v_sp_012, v_sol_012, v_gap_012, _) = solve_v3_at(
        0.12,
        w_012["inner_wall_line_width"],
        w_012["sparse_infill_line_width"],
        w_012["internal_solid_infill_line_width"],
        w_gap.min(w_012["inner_wall_line_width"]),
    )?;

    let v_travel = ast.min_travel_speed_mm_s.max(spec.travel_speed_mm_s);
    let a_travel = ast.min_travel_accel_mm_s2.max(spec.travel_accel_mm_s2);
    let a_kin_cap = if kin_norm == "corexy" || kin_norm == "delta" {
        spec.default_accel_cap_corexy_mm_s2
    } else {
        spec.default_accel_cap_corexy_mm_s2.min(3500.0)
    };
    let a_min_safe = 1500.0;
    let mut a_tip_cap = None;
    let mut a_slend_cap = None;
    let mut a_int_cap = a_kin_cap;
    let mut tip_clamped = false;

    if let Some(pv) = p.part_volume_mm3
        && require_finite("part_volume_mm3", pv)? <= 0.0
    {
        return Err("part_volume_mm3 必须 > 0".into());
    }
    if let Some(bw) = p.bed_min_width_mm
        && require_finite("bed_min_width_mm", bw)? <= 0.0
    {
        return Err("bed_min_width_mm 必须 > 0".into());
    }
    if let Some(cz) = p.centroid_z_mm
        && require_finite("centroid_z_mm", cz)? <= 0.0
    {
        return Err("centroid_z_mm 必须 > 0".into());
    }

    if p.part_height_mm.is_some() || p.bed_contact_area_mm2.is_some() {
        let (Some(ph_raw), Some(ab_raw)) = (p.part_height_mm, p.bed_contact_area_mm2) else {
            return Err("part_height_mm 与 bed_contact_area_mm2 必须成对提供".into());
        };
        let ph = require_finite("part_height_mm", ph_raw)?;
        let ab = require_finite("bed_contact_area_mm2", ab_raw)?;
        let tip_rep = solve_tipping_stability_margin(
            ph,
            ab,
            p.material_id,
            plate.plate_id,
            p.bed_min_width_mm,
            p.part_volume_mm3,
            p.centroid_z_mm,
            e_cg,
            0.40,
            v_in,
            a_kin_cap,
            0.40,
            kin_norm,
            &brim_norm,
            b_w,
            b_gap,
            tip_sf,
        )?;
        let vol_eff = p.part_volume_mm3.unwrap_or(ab * ph * 0.60);
        let z_cg_eff = p.centroid_z_mm.unwrap_or(0.5 * ph);
        let mass_kg = mat.solid_density_g_cm3 * vol_eff * 0.40 * 1e-6;
        let f_noz = wspec.nozzle_drag_force_n * (v_in / 60.0).powf(0.35);
        let m_budget_acc =
            (tip_rep.resist_moment_n_mm / tip_sf) - f_noz * ph - (mass_kg * 9.81) * e_cg;
        let alpha_kin = if kin_norm == "corexy" || kin_norm == "delta" {
            0.08
        } else {
            1.0
        };
        let a_tip_raw = if m_budget_acc > 0.0 {
            (1000.0 * m_budget_acc) / (mass_kg * alpha_kin * z_cg_eff).max(1e-9)
        } else {
            a_min_safe
        };
        let tip_c = round_n(a_tip_raw.clamp(a_min_safe, a_kin_cap), 1);
        let slend = tip_rep.slenderness_h_over_d_eq;
        let a_slend_raw = if slend <= 2.5 {
            a_kin_cap
        } else {
            a_min_safe + (a_kin_cap - a_min_safe) * (-0.45 * (slend - 2.5)).exp()
        };
        let slend_c = round_n(a_slend_raw.clamp(a_min_safe, a_kin_cap), 1);
        a_tip_cap = Some(tip_c);
        a_slend_cap = Some(slend_c);
        a_int_cap = a_kin_cap.min(tip_c).min(slend_c).max(a_min_safe);
        if a_int_cap < a_kin_cap - 1e-3 {
            tip_clamped = true;
            limiting.push(format!(
                "v4_tip_slend_accel(H/D={slend:.2},a={a_int_cap:.0})"
            ));
        }
    }

    let a_inner_wall = spec.inner_wall_accel_cap_mm_s2.min(a_int_cap);
    let t_collapse_eff = wspec.t_collapse_min_s / adj.psi_freeze.clamp(0.50, 1.0);
    let eff_mlt = t_collapse_eff.max(adj.effective_min_layer_time_s);
    let mut mlt_clamped = false;
    let v_max_feat = v_out.max(v_top).max(v_in).max(v_sp).max(v_sol).max(v_gap);
    if let Some(l_path_raw) = p.min_layer_path_mm {
        let l_path = require_finite("min_layer_path_mm", l_path_raw)?;
        if l_path <= 0.0 {
            return Err("min_layer_path_mm 必须 > 0".into());
        }
        if (l_path / v_max_feat.max(1e-6)) < t_collapse_eff {
            let v_mlt_cap = (l_path / t_collapse_eff).max(10.0);
            v_out = v_out.min(v_mlt_cap);
            v_top = v_top.min(v_mlt_cap);
            v_in = v_in.min(v_mlt_cap);
            v_sp = v_sp.min(v_mlt_cap);
            v_sol = v_sol.min(v_mlt_cap);
            v_gap = v_gap.min(v_mlt_cap);
            q_ow_h = s_ow_h * h_mm * v_out;
            q_top_h = s_top_h * h_mm * v_top;
            let s_in_h = calc_rounded_rect_spacing(w_in, h_mm)?;
            let s_sp_h = calc_rounded_rect_spacing(w_sp, h_mm)?;
            let s_gp_h = calc_rounded_rect_spacing(w_gap, h_mm)?;
            peak_q_rat = (s_in_h * h_mm * v_in)
                .max(s_sp_h * h_mm * v_sp)
                .max(w_sol * h_mm * v_sol)
                .max(s_gp_h * h_mm * v_gap)
                / mvs.max(1e-9);
            mlt_clamped = true;
            limiting.push(format!(
                "v5_mlt_clamp(L={l_path}mm,t>={t_collapse_eff:.2}s)"
            ));
        }
    }

    Ok(SafeSpeedBudget {
        material_id: p.material_id.to_string(),
        material_key: spec.material_key.to_string(),
        bed_type: plate.plate_id.to_string(),
        layer_height_mm: round_n(h_mm, 4),
        mvs_mm3s: round_n(mvs, 3),
        machine_kinematics: kin_norm.to_string(),
        ambient_scale_phi: round_n(phi_amb, 4),
        provisional_pending_s7: spec.provisional_pending_s7,
        bridge_speed_mm_s: 10.0,
        post_bridge_sealing_speed_mm_s: 10.0,
        overhang_1_4_speed_mm_s: 0.0,
        overhang_2_4_speed_mm_s: spec.overhang_2_4_max_mm_s,
        overhang_3_4_speed_mm_s: spec.overhang_3_4_max_mm_s,
        overhang_4_4_speed_mm_s: spec.overhang_4_4_max_mm_s,
        outer_wall_speed_mm_s: round_n(v_out, 2),
        outer_wall_vlh_012_speed_mm_s: round_n(v_out_012, 2),
        outer_wall_accel_mm_s2: round_n(spec.outer_wall_accel_max_mm_s2.min(a_int_cap), 1),
        top_surface_speed_mm_s: round_n(v_top, 2),
        top_surface_accel_mm_s2: round_n(spec.top_surface_accel_max_mm_s2.min(a_int_cap), 1),
        outer_wall_q_mm3s: round_n(q_ow_h, 3),
        top_surface_q_mm3s: round_n(q_top_h, 3),
        initial_layer_speed_mm_s: round_n(v_init, 2),
        initial_layer_infill_speed_mm_s: round_n(v_init_infill, 2),
        initial_layer_accel_mm_s2: round_n(spec.initial_layer_accel_max_mm_s2, 1),
        initial_layer_chord_cap_mm_s: v_init_chd_cap,
        inner_wall_speed_mm_s: round_n(v_in, 2),
        sparse_infill_speed_mm_s: round_n(v_sp, 2),
        internal_solid_infill_speed_mm_s: round_n(v_sol, 2),
        gap_infill_speed_mm_s: round_n(v_gap, 2),
        vlh_012_inner_wall_speed_mm_s: round_n(v_in_012, 2),
        vlh_012_sparse_infill_speed_mm_s: round_n(v_sp_012, 2),
        vlh_012_internal_solid_infill_speed_mm_s: round_n(v_sol_012, 2),
        vlh_012_gap_infill_speed_mm_s: round_n(v_gap_012, 2),
        peak_internal_q_ratio: round_n(peak_q_rat, 4),
        travel_speed_mm_s: round_n(v_travel, 1),
        travel_accel_mm_s2: round_n(a_travel, 1),
        default_accel_mm_s2: round_n(a_int_cap, 1),
        inner_wall_accel_mm_s2: round_n(a_inner_wall, 1),
        tip_accel_cap_mm_s2: a_tip_cap,
        slenderness_accel_cap_mm_s2: a_slend_cap,
        tip_accel_clamped: tip_clamped,
        effective_min_layer_time_s: round_n(eff_mlt, 2),
        t_collapse_eff_s: round_n(t_collapse_eff, 2),
        mlt_clamped,
        limiting_factors: limiting,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MultiVlhBandSpec {
    pub layer_height_mm: f64,
    pub outer_wall_line_width_mm: f64,
    pub inner_wall_line_width_mm: f64,
    pub internal_solid_infill_line_width_mm: f64,
    pub sparse_infill_line_width_mm: f64,
    pub outer_wall_speed_mm_s: f64,
    pub inner_wall_speed_mm_s: f64,
    pub internal_solid_infill_speed_mm_s: f64,
    pub sparse_infill_speed_mm_s: f64,
    pub gap_infill_speed_mm_s: f64,
    pub outer_wall_q_mm3s: f64,
    pub gap_shear_inner_s_inv: f64,
    pub relative_squeeze_pressure: f64,
    pub weld_neck_ratio_inner: f64,
    pub seam_slope_inner_walls: Option<bool>,
    pub seam_slope_start_height: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MultiVlhStackPlan {
    pub material_id: String,
    pub metal_stickiness: String,
    pub is_cf: bool,
    pub nozzle_diameter_mm: f64,
    pub min_safe_layer_height_mm: f64,
    pub requested_heights_mm: Vec<f64>,
    pub recommended_transition_order_mm: Vec<f64>,
    pub bands: Vec<MultiVlhBandSpec>,
    pub outer_wall_q_ratio: f64,
    pub max_adjacent_step_ratio: f64,
    pub first_layer_buffer_min_z_mm: f64,
    pub feasible: bool,
    pub violations: Vec<String>,
}

#[allow(clippy::too_many_arguments)]
pub fn solve_multi_vlh_stack_plan(
    material_id: &str,
    layer_heights_mm: &[f64],
    nozzle_diameter_mm: f64,
    bed_type: &str,
    max_volumetric_speed_mm3s: Option<f64>,
    base_outer_width_mm: f64,
    base_inner_width_mm: f64,
    base_solid_width_mm: f64,
    base_sparse_width_mm: f64,
    target_owq_ratio: f64,
    max_owq_ratio: f64,
    initial_layer_height_mm: f64,
    ambient: Option<&AmbientEnvironment>,
) -> Result<MultiVlhStackPlan, String> {
    let dn = require_finite("nozzle_diameter_mm", nozzle_diameter_mm)?;
    if dn <= 0.0 {
        return Err(format!("nozzle_diameter_mm={dn} 必须 > 0"));
    }
    if layer_heights_mm.is_empty() {
        return Err("layer_heights_mm 不能为空".into());
    }
    let mut hs_raw = Vec::with_capacity(layer_heights_mm.len());
    for &h in layer_heights_mm {
        hs_raw.push(round_n(require_finite("layer_height_mm", h)?, 4));
    }
    let mut hs_sorted_desc = hs_raw.clone();
    hs_sorted_desc.sort_by(|a, b| b.total_cmp(a));
    hs_sorted_desc.dedup();

    let mat = get_material_profile(material_id)?;
    let stick = classify_material_metal_stickiness(material_id);
    let up = material_id.to_ascii_uppercase();
    let is_cf = mat.fiber_volume_fraction > 0.0 || up.contains("CF") || up.contains("GF");
    let h_min_safe = calc_vlh_min_safe_layer_height_mm(material_id, dn)?;
    let mut violations = Vec::new();

    for &h in &hs_sorted_desc {
        if h < h_min_safe - 1e-6 {
            violations.push(format!(
                "VLH-CF-MIN-01: 层高 H={h} mm < {material_id} 在 D_n={dn} mm 喷嘴下的最低安全层高 {h_min_safe} mm"
            ));
        }
        if h > 0.75 * dn + 1e-6 {
            violations.push(format!(
                "层高 H={h} mm > 0.75*D_n ({} mm) 易导致层间结合失效",
                0.75 * dn
            ));
        }
    }

    let mut max_step_ratio = 1.0_f64;
    for pair in hs_sorted_desc.windows(2) {
        let (h_hi, h_lo) = (pair[0], pair[1]);
        let rat = h_hi / h_lo.max(1e-9);
        if rat > max_step_ratio {
            max_step_ratio = rat;
        }
        if rat > VLH_MAX_ADJACENT_STEP_RATIO + 1e-6 {
            let mid_rec = round_n((h_hi * h_lo).sqrt(), 2);
            violations.push(format!(
                "VLH-STEP-01: 相邻层高跳变 {h_hi}->{h_lo} mm 比值 {rat:.2}x > {VLH_MAX_ADJACENT_STEP_RATIO}x (请插入中间过渡层高约 {mid_rec} mm)"
            ));
        }
    }

    struct PrelimBand {
        h: f64,
        wmap: BTreeMap<&'static str, f64>,
        spd: SafeSpeedBudget,
        v_ow_ceil: f64,
        s_ow: f64,
        q_ow_ceil: f64,
    }

    let mut prelim = Vec::new();
    for &h in &hs_sorted_desc {
        let wmap = calc_vlh_thin_layer_widths(
            material_id,
            h,
            dn,
            base_outer_width_mm,
            base_inner_width_mm,
            base_solid_width_mm,
            base_sparse_width_mm,
        )?;
        let h_eval = h.clamp(0.06, 0.75 * dn);
        let clamp_eval = |w: f64| {
            if h_eval <= 0.15 {
                w.min(3.84 * h_eval)
            } else {
                w
            }
        };
        let mut sp = SafeSpeedParams::defaults_for(material_id);
        sp.bed_type = bed_type;
        sp.layer_height_mm = h_eval;
        sp.nozzle_diameter_mm = dn;
        sp.max_volumetric_speed_mm3s = max_volumetric_speed_mm3s;
        sp.outer_wall_line_width_mm = wmap["outer_wall_line_width"];
        sp.inner_wall_line_width_mm =
            Some(clamp_eval(wmap["inner_wall_line_width"]).max(h_eval + 0.02));
        sp.sparse_infill_line_width_mm =
            clamp_eval(wmap["sparse_infill_line_width"]).max(h_eval + 0.02);
        sp.internal_solid_infill_line_width_mm =
            clamp_eval(wmap["internal_solid_infill_line_width"]).max(h_eval + 0.02);
        sp.ambient = ambient;
        let spd = solve_safe_speed_budget(&sp)?;
        let v_ow_ceil = match calc_vlh_squeeze_speed_cap(material_id, h, dn, "outer_wall")? {
            Some(v) => v.min(75.0),
            None => spd.outer_wall_speed_mm_s,
        };
        let s_ow = calc_rounded_rect_spacing(wmap["outer_wall_line_width"], h)?;
        let q_ow_ceil = s_ow * h * v_ow_ceil;
        prelim.push(PrelimBand {
            h,
            wmap,
            spd,
            v_ow_ceil,
            s_ow,
            q_ow_ceil,
        });
    }

    let q_bottleneck = prelim
        .iter()
        .map(|p| p.q_ow_ceil)
        .fold(f64::INFINITY, f64::min);
    let d_flat = SCARF_NOZZLE_FLAT_WIDTH_04MM_MM * (dn / 0.40);
    let n_pl = mat.power_law_n;
    let p_sq_base = (100.0_f64 / 0.20).powf(n_pl) * (d_flat / 0.20).powi(2);

    let mut bands = Vec::new();
    let mut q_ows = Vec::new();
    for p in prelim {
        let v_ow_bal = round_n(
            p.v_ow_ceil
                .min(((target_owq_ratio * q_bottleneck) / (p.s_ow * p.h).max(1e-9)).max(15.0)),
            1,
        );
        let q_ow_act = p.s_ow * p.h * v_ow_bal;
        q_ows.push(q_ow_act);

        let mut v_in = p.spd.inner_wall_speed_mm_s.floor();
        let mut v_sol = p.spd.internal_solid_infill_speed_mm_s.floor();
        let mut v_sp = p.spd.sparse_infill_speed_mm_s.floor();
        let mut v_gap = p.spd.gap_infill_speed_mm_s.floor();
        if let Some(c) = calc_vlh_squeeze_speed_cap(material_id, p.h, dn, "inner_wall")? {
            v_in = v_in.min(c.floor());
        }
        if let Some(c) = calc_vlh_squeeze_speed_cap(material_id, p.h, dn, "internal_solid")? {
            v_sol = v_sol.min(c.floor());
        }
        if let Some(c) = calc_vlh_squeeze_speed_cap(material_id, p.h, dn, "sparse_infill")? {
            v_sp = v_sp.min(c.floor());
        }
        if let Some(c) = calc_vlh_squeeze_speed_cap(material_id, p.h, dn, "gap_infill")? {
            v_gap = v_gap.min(c.floor());
        }

        let gamma_in = v_in / p.h.max(1e-9);
        let p_sq_rel = (gamma_in.powf(n_pl) * (d_flat / p.h).powi(2)) / p_sq_base.max(1e-9);
        let weld_in = calc_bead_weld_metrics(p.wmap["inner_wall_line_width"], p.h, dn, 3.85, 1.45)?
            .weld_neck_ratio;
        let sc_ov = calc_vlh_scarf_clearance_override(material_id, p.h, dn)?;

        bands.push(MultiVlhBandSpec {
            layer_height_mm: p.h,
            outer_wall_line_width_mm: p.wmap["outer_wall_line_width"],
            inner_wall_line_width_mm: p.wmap["inner_wall_line_width"],
            internal_solid_infill_line_width_mm: p.wmap["internal_solid_infill_line_width"],
            sparse_infill_line_width_mm: p.wmap["sparse_infill_line_width"],
            outer_wall_speed_mm_s: v_ow_bal,
            inner_wall_speed_mm_s: v_in,
            internal_solid_infill_speed_mm_s: v_sol,
            sparse_infill_speed_mm_s: v_sp,
            gap_infill_speed_mm_s: v_gap,
            outer_wall_q_mm3s: round_n(q_ow_act, 3),
            gap_shear_inner_s_inv: round_n(gamma_in, 1),
            relative_squeeze_pressure: round_n(p_sq_rel, 2),
            weld_neck_ratio_inner: round_n(weld_in, 4),
            seam_slope_inner_walls: sc_ov.as_ref().map(|x| x.0),
            seam_slope_start_height: sc_ov.map(|x| x.1),
        });
    }

    let owq_ratio = if q_ows.is_empty() {
        1.0
    } else {
        let q_max = q_ows.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let q_min = q_ows.iter().copied().fold(f64::INFINITY, f64::min);
        round_n(q_max / q_min.max(1e-9), 3)
    };
    if owq_ratio > max_owq_ratio + 1e-6 {
        violations.push(format!(
            "VLH-OWQ-01: 多变层高组合外墙体积流比 owQ={owq_ratio:.2}x > 上限 {max_owq_ratio}x"
        ));
    }

    let h_nom_max = hs_sorted_desc[0];
    let buf_min_z = round_n(initial_layer_height_mm + 2.0 * h_nom_max.min(0.20), 2);
    Ok(MultiVlhStackPlan {
        material_id: material_id.to_string(),
        metal_stickiness: stick.as_str().to_string(),
        is_cf,
        nozzle_diameter_mm: dn,
        min_safe_layer_height_mm: h_min_safe,
        requested_heights_mm: hs_raw,
        recommended_transition_order_mm: hs_sorted_desc,
        bands,
        outer_wall_q_ratio: owq_ratio,
        max_adjacent_step_ratio: round_n(max_step_ratio, 3),
        first_layer_buffer_min_z_mm: buf_min_z,
        feasible: violations.is_empty(),
        violations,
    })
}
